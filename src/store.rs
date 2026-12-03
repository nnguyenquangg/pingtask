//! Local SQLite store: collected messages and the tasks extracted from them.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde::Serialize;

use crate::source::{Notification, app_name};

pub struct Store {
    conn: Connection,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Message {
    pub id: i64,
    pub app_name: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub delivered_at: i64,
}

/// Unanalyzed messages of one conversation thread.
#[derive(Debug, Clone)]
pub struct Group {
    pub key: String,
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Task {
    pub id: i64,
    pub group_key: String,
    pub app_name: String,
    /// Channel or conversation label (subtitle, else title, of the first source message).
    pub channel: String,
    pub title: String,
    pub detail: String,
    pub priority: String,
    pub due: Option<String>,
    pub status: String,
    pub source_message_ids: Vec<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewTask {
    pub title: String,
    pub detail: String,
    pub priority: String,
    pub due: Option<String>,
    pub source_message_ids: Vec<i64>,
}

pub fn default_path() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("TT_DB") {
        return Ok(PathBuf::from(p));
    }
    Ok(dirs::data_dir()
        .ok_or_else(|| anyhow!("no data directory"))?
        .join("task-tracker/store.db"))
}

use crate::now_unix as now;

/// A thread that failed this many times is no longer sent to the provider.
pub const MAX_ATTEMPTS: i64 = 3;

/// Thread identity: the app's own thread key when it gives one, else the conversation label.
/// Parts are joined with U+001F (unit separator), which `sanitize` strips from every field,
/// so two different threads cannot produce the same key.
pub fn group_key(n: &Notification) -> String {
    key_of(&n.app_id, &n.thread_key, &n.title, &n.subtitle)
}

fn key_of(app_id: &str, thread_key: &str, title: &str, subtitle: &str) -> String {
    if thread_key.is_empty() {
        format!("{app_id}\u{1f}label\u{1f}{title}\u{1f}{subtitle}")
    } else {
        format!("{app_id}\u{1f}thread\u{1f}{thread_key}")
    }
}

/// Owner-only permissions: the store holds other people's private messages.
#[cfg(unix)]
fn restrict(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if path.exists()
        && let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
    {
        eprintln!(
            "warning: could not restrict {} to owner-only: {e}",
            path.display()
        );
    }
}
#[cfg(not(unix))]
fn restrict(_path: &Path, _mode: u32) {}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty())
            && !dir.exists()
        {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
            restrict(dir, 0o700);
        }
        let conn = Connection::open(path).with_context(|| format!("opening {}", path.display()))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS messages (
               id INTEGER PRIMARY KEY,
               uid TEXT NOT NULL UNIQUE,
               app_id TEXT NOT NULL,
               app_name TEXT NOT NULL,
               title TEXT NOT NULL,
               subtitle TEXT NOT NULL,
               body TEXT NOT NULL,
               thread_key TEXT NOT NULL,
               group_key TEXT NOT NULL,
               delivered_at INTEGER NOT NULL,
               collected_at INTEGER NOT NULL,
               analyzed_at INTEGER,
               attempts INTEGER NOT NULL DEFAULT 0,
               stalls INTEGER NOT NULL DEFAULT 0
             );
             CREATE INDEX IF NOT EXISTS messages_pending ON messages (analyzed_at, group_key);
             CREATE TABLE IF NOT EXISTS tasks (
               id INTEGER PRIMARY KEY,
               group_key TEXT NOT NULL,
               app_name TEXT NOT NULL,
               channel TEXT NOT NULL,
               title TEXT NOT NULL,
               detail TEXT NOT NULL,
               priority TEXT NOT NULL,
               due TEXT,
               status TEXT NOT NULL DEFAULT 'todo',
               source_message_ids TEXT NOT NULL,
               created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS tasks_group ON tasks (group_key, status);",
        )?;
        for suffix in ["", "-wal", "-shm"] {
            let mut p = path.as_os_str().to_owned();
            p.push(suffix);
            restrict(Path::new(&p), 0o600);
        }
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    /// Brings a store created by an earlier version up to date.
    fn migrate(&mut self) -> Result<()> {
        self.migrate_v0()?;
        // v1 → v2: `stalls` (times a thread stopped a run as "provider unavailable").
        if !has_column(&self.conn, "stalls")? {
            let tx = self
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            if !has_column(&tx, "stalls")? {
                tx.execute_batch(
                    "ALTER TABLE messages ADD COLUMN stalls INTEGER NOT NULL DEFAULT 0;",
                )?;
            }
            tx.commit()?;
        }
        Ok(())
    }

    fn migrate_v0(&mut self) -> Result<()> {
        if has_column(&self.conn, "attempts")? {
            return Ok(());
        }
        // v0 stores used '|'-joined group keys: add `attempts` and rewrite the keys. The write
        // lock comes first and the check is repeated, so two processes upgrading at once do
        // not both migrate.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if has_column(&tx, "attempts")? {
            return Ok(());
        }
        tx.execute_batch("ALTER TABLE messages ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;")?;
        let rows: Vec<(String, String, String, String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT DISTINCT group_key, app_id, thread_key, title, subtitle FROM messages",
            )?;
            stmt.query_map([], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<rusqlite::Result<_>>()?
        };
        for (old, app, thread, title, subtitle) in rows {
            let new = key_of(&app, &thread, &title, &subtitle);
            tx.execute(
                "UPDATE messages SET group_key = ?1 WHERE group_key = ?2 AND app_id = ?3 AND thread_key = ?4 AND title = ?5 AND subtitle = ?6",
                params![new, old, app, thread, title, subtitle],
            )?;
            tx.execute(
                "UPDATE tasks SET group_key = ?1 WHERE group_key = ?2",
                params![new, old],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Inserts notifications not seen before; returns how many were new.
    pub fn insert_notifications(&mut self, items: &[Notification]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut added = 0;
        {
            let mut stmt = tx.prepare(
                "INSERT OR IGNORE INTO messages
                 (uid, app_id, app_name, title, subtitle, body, thread_key, group_key, delivered_at, collected_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?;
            let t = now();
            for n in items {
                added += stmt.execute(params![
                    n.uid,
                    n.app_id,
                    app_name(&n.app_id).unwrap_or("Other"),
                    n.title,
                    n.subtitle,
                    n.body,
                    n.thread_key,
                    group_key(n),
                    n.delivered_at,
                    t
                ])?;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    pub fn message_count(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?)
    }

    /// Unanalyzed messages grouped by thread, oldest message first within a group. Messages
    /// of threads that already failed `MAX_ATTEMPTS` times are left out. Threads that stalled
    /// a run before come last, so one bad thread cannot keep the others waiting.
    pub fn pending_groups(&self) -> Result<Vec<Group>> {
        let mut stmt = self.conn.prepare(
            "SELECT m.group_key, m.id, m.app_name, m.title, m.subtitle, m.body, m.delivered_at
             FROM messages m
             JOIN (SELECT group_key, MAX(stalls) AS s FROM messages
                   WHERE analyzed_at IS NULL AND attempts < ?1 GROUP BY group_key) g
               ON g.group_key = m.group_key
             WHERE m.analyzed_at IS NULL AND m.attempts < ?1
             ORDER BY g.s, m.group_key, m.delivered_at, m.id",
        )?;
        let mut groups: Vec<Group> = Vec::new();
        let rows = stmt.query_map(params![MAX_ATTEMPTS], |r| {
            Ok((
                r.get::<_, String>(0)?,
                Message {
                    id: r.get(1)?,
                    app_name: r.get(2)?,
                    title: r.get(3)?,
                    subtitle: r.get(4)?,
                    body: r.get(5)?,
                    delivered_at: r.get(6)?,
                },
            ))
        })?;
        for row in rows {
            let (key, m) = row?;
            match groups.last_mut() {
                Some(g) if g.key == key => g.messages.push(m),
                _ => groups.push(Group {
                    key,
                    messages: vec![m],
                }),
            }
        }
        Ok(groups)
    }

    /// Titles of open tasks already extracted from this thread.
    pub fn open_task_titles(&self, group_key: &str) -> Result<Vec<String>> {
        titles_in(&self.conn, group_key)
    }

    /// Counts one failed provider call against these messages.
    pub fn record_failure(&mut self, group: &Group) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE messages SET attempts = attempts + 1 WHERE id = ?1 AND analyzed_at IS NULL",
            )?;
            for m in &group.messages {
                stmt.execute(params![m.id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Counts one run this group stopped as "provider unavailable"; it then sorts last.
    pub fn record_stall(&mut self, group: &Group) -> Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE messages SET stalls = stalls + 1 WHERE id = ?1 AND analyzed_at IS NULL",
            )?;
            for m in &group.messages {
                stmt.execute(params![m.id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Makes messages given up on eligible again; returns how many.
    pub fn reset_failures(&mut self) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE messages SET attempts = 0 WHERE analyzed_at IS NULL AND attempts >= ?1",
            params![MAX_ATTEMPTS],
        )?)
    }

    /// Messages given up on after `MAX_ATTEMPTS` failures.
    pub fn given_up_count(&self) -> Result<i64> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM messages WHERE analyzed_at IS NULL AND attempts >= ?1",
            params![MAX_ATTEMPTS],
            |r| r.get(0),
        )?)
    }

    /// Stores the tasks of one group and marks all its messages analyzed, atomically.
    /// Tasks whose title equals an open task of the same thread (case-insensitive) are skipped.
    /// If another process already analyzed any of these messages meanwhile, nothing is saved.
    /// Returns how many tasks were added.
    pub fn save_group_result(&mut self, group: &Group, tasks: &[NewTask]) -> Result<usize> {
        let first = group
            .messages
            .first()
            .ok_or_else(|| anyhow!("empty group {}", group.key))?;
        let channel = if first.subtitle.is_empty() {
            first.title.clone()
        } else {
            first.subtitle.clone()
        };
        let group_ids: Vec<i64> = group.messages.iter().map(|m| m.id).collect();
        // IMMEDIATE takes the write lock first, so the check below and the writes see the
        // same state even with `watch` and a manual `run` going at once.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            let mut still_pending =
                tx.prepare("SELECT analyzed_at IS NULL FROM messages WHERE id = ?1")?;
            for id in &group_ids {
                let pending: bool = still_pending
                    .query_row(params![id], |r| r.get(0))
                    .optional()?
                    .unwrap_or(false);
                if !pending {
                    return Ok(0);
                }
            }
        }
        let existing: Vec<String> = titles_in(&tx, &group.key)?
            .into_iter()
            .map(|t| t.to_lowercase())
            .collect();
        let t = now();
        let mut added = 0;
        let mut seen = existing;
        for task in tasks {
            let title = crate::sanitize(&task.title);
            let title = title.as_str();
            if title.is_empty() || seen.contains(&title.to_lowercase()) {
                continue;
            }
            seen.push(title.to_lowercase());
            // Keep only ids that belong to this group: the model may echo ids it was not given.
            let ids: Vec<i64> = task
                .source_message_ids
                .iter()
                .copied()
                .filter(|id| group_ids.contains(id))
                .collect();
            let ids = if ids.is_empty() {
                group_ids.clone()
            } else {
                ids
            };
            tx.execute(
                "INSERT INTO tasks (group_key, app_name, channel, title, detail, priority, due, status, source_message_ids, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'todo', ?8, ?9)",
                params![
                    group.key,
                    first.app_name,
                    channel,
                    title,
                    crate::sanitize(&task.detail),
                    normalize_priority(&task.priority),
                    task.due.as_deref().map(str::trim).filter(|d| is_iso_date(d)),
                    serde_json::to_string(&ids)?,
                    t
                ],
            )?;
            added += 1;
        }
        {
            let mut stmt = tx.prepare("UPDATE messages SET analyzed_at = ?1 WHERE id = ?2")?;
            for id in &group_ids {
                stmt.execute(params![t, id])?;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    /// Open tasks (not done), newest first.
    pub fn open_tasks(&self) -> Result<Vec<Task>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, group_key, app_name, channel, title, detail, priority, due, status, source_message_ids, created_at
             FROM tasks WHERE status != 'done' ORDER BY created_at DESC, id DESC",
        )?;
        let tasks = stmt
            .query_map([], |r| {
                let ids: String = r.get(9)?;
                Ok(Task {
                    id: r.get(0)?,
                    group_key: r.get(1)?,
                    app_name: r.get(2)?,
                    channel: r.get(3)?,
                    title: r.get(4)?,
                    detail: r.get(5)?,
                    priority: r.get(6)?,
                    due: r.get(7)?,
                    status: r.get(8)?,
                    source_message_ids: serde_json::from_str(&ids).unwrap_or_default(),
                    created_at: r.get(10)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tasks)
    }
}

fn has_column(conn: &Connection, column: &str) -> Result<bool> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('messages') WHERE name = ?1",
        params![column],
        |r| r.get::<_, i64>(0).map(|n| n > 0),
    )?)
}

fn titles_in(conn: &Connection, group_key: &str) -> Result<Vec<String>> {
    let mut stmt = conn
        .prepare("SELECT title FROM tasks WHERE group_key = ?1 AND status != 'done' ORDER BY id")?;
    let titles = stmt
        .query_map(params![group_key], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(titles)
}

/// `YYYY-MM-DD` with a plausible month and day; anything else from the model is dropped.
fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    let num = |r: std::ops::Range<usize>| s[r].parse::<u32>().ok();
    matches!(
        (num(0..4), num(5..7), num(8..10)),
        (Some(_), Some(1..=12), Some(1..=31))
    )
}

fn normalize_priority(p: &str) -> &'static str {
    match p.trim().to_lowercase().as_str() {
        "high" => "high",
        "low" => "low",
        _ => "medium",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(uid: &str, thread: &str, body: &str, at: i64) -> Notification {
        Notification {
            uid: uid.into(),
            app_id: "com.tinyspeck.slackmacgap".into(),
            title: "Acme".into(),
            subtitle: "#dev".into(),
            body: body.into(),
            thread_key: thread.into(),
            delivered_at: at,
        }
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("sub/store.db")).unwrap();
        (dir, s)
    }

    #[test]
    fn insert_is_idempotent_by_uid() {
        let (_d, mut s) = store();
        let items = vec![note("a", "T1", "x", 1), note("b", "T1", "y", 2)];
        assert_eq!(s.insert_notifications(&items).unwrap(), 2);
        assert_eq!(s.insert_notifications(&items).unwrap(), 0);
        assert_eq!(s.message_count().unwrap(), 2);
    }

    #[test]
    fn groups_by_thread_key_with_label_fallback() {
        let (_d, mut s) = store();
        let mut no_thread = note("c", "", "z", 3);
        no_thread.subtitle = "Alice".into();
        s.insert_notifications(&[
            note("a", "T1", "x", 1),
            note("b", "T2", "y", 2),
            note("d", "T1", "w", 4),
            no_thread,
        ])
        .unwrap();
        let groups = s.pending_groups().unwrap();
        let keys: Vec<_> = groups.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(
            keys,
            vec![
                "com.tinyspeck.slackmacgap\u{1f}label\u{1f}Acme\u{1f}Alice",
                "com.tinyspeck.slackmacgap\u{1f}thread\u{1f}T1",
                "com.tinyspeck.slackmacgap\u{1f}thread\u{1f}T2",
            ]
        );
        let bodies: Vec<_> = groups[1].messages.iter().map(|m| m.body.as_str()).collect();
        assert_eq!(bodies, vec!["x", "w"]);
    }

    #[test]
    fn save_marks_group_analyzed_and_skips_duplicate_titles() {
        let (_d, mut s) = store();
        s.insert_notifications(&[note("a", "T1", "review PR 12", 1)])
            .unwrap();
        let g = s.pending_groups().unwrap().remove(0);
        let t = |title: &str| NewTask {
            title: title.into(),
            detail: "d".into(),
            priority: "HIGH".into(),
            due: Some("2026-12-05".into()),
            source_message_ids: vec![g.messages[0].id, 999],
        };
        assert_eq!(s.save_group_result(&g, &[t("Review PR 12")]).unwrap(), 1);
        assert!(s.pending_groups().unwrap().is_empty());

        s.insert_notifications(&[note("b", "T1", "and PR 13", 2)])
            .unwrap();
        let g2 = s.pending_groups().unwrap().remove(0);
        assert_eq!(
            s.save_group_result(&g2, &[t("review pr 12"), t("Review PR 13")])
                .unwrap(),
            1
        );
        let tasks = s.open_tasks().unwrap();
        assert_eq!(tasks.len(), 2);
        let first = tasks.iter().find(|t| t.title == "Review PR 12").unwrap();
        assert_eq!(first.priority, "high");
        assert_eq!(first.channel, "#dev");
        assert_eq!(first.app_name, "Slack");
        assert_eq!(first.status, "todo");
        // id 999 was not in the group, so it is dropped
        assert_eq!(first.source_message_ids, vec![g.messages[0].id]);
    }

    #[test]
    fn zero_tasks_still_marks_analyzed() {
        let (_d, mut s) = store();
        s.insert_notifications(&[note("a", "T1", "lol", 1)])
            .unwrap();
        let g = s.pending_groups().unwrap().remove(0);
        assert_eq!(s.save_group_result(&g, &[]).unwrap(), 0);
        assert!(s.pending_groups().unwrap().is_empty());
        assert!(s.open_tasks().unwrap().is_empty());
    }

    fn task(title: &str, due: Option<&str>) -> NewTask {
        NewTask {
            title: title.into(),
            detail: String::new(),
            priority: "medium".into(),
            due: due.map(Into::into),
            source_message_ids: vec![],
        }
    }

    #[test]
    fn second_save_of_the_same_group_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.db");
        let mut a = Store::open(&path).unwrap();
        let mut b = Store::open(&path).unwrap();
        a.insert_notifications(&[note("a", "T1", "x", 1)]).unwrap();
        // both processes picked up the same pending group
        let ga = a.pending_groups().unwrap().remove(0);
        let gb = b.pending_groups().unwrap().remove(0);
        assert_eq!(a.save_group_result(&ga, &[task("Do X", None)]).unwrap(), 1);
        assert_eq!(
            b.save_group_result(&gb, &[task("Do X again", None)])
                .unwrap(),
            0
        );
        assert_eq!(a.open_tasks().unwrap().len(), 1);
    }

    #[test]
    fn failing_thread_is_dropped_after_max_attempts() {
        let (_d, mut s) = store();
        s.insert_notifications(&[note("a", "T1", "x", 1)]).unwrap();
        for _ in 0..MAX_ATTEMPTS {
            let g = s.pending_groups().unwrap().remove(0);
            s.record_failure(&g).unwrap();
        }
        assert!(s.pending_groups().unwrap().is_empty());
        assert_eq!(s.given_up_count().unwrap(), 1);
        assert_eq!(s.reset_failures().unwrap(), 1);
        assert_eq!(s.pending_groups().unwrap().len(), 1);
    }

    #[test]
    fn concurrent_open_of_a_v0_store_migrates_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE messages (id INTEGER PRIMARY KEY, uid TEXT NOT NULL UNIQUE, app_id TEXT NOT NULL,
                   app_name TEXT NOT NULL, title TEXT NOT NULL, subtitle TEXT NOT NULL, body TEXT NOT NULL,
                   thread_key TEXT NOT NULL, group_key TEXT NOT NULL, delivered_at INTEGER NOT NULL,
                   collected_at INTEGER NOT NULL, analyzed_at INTEGER);",
            )
            .unwrap();
        }
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let p = path.clone();
                std::thread::spawn(move || Store::open(&p).map(|_| ()))
            })
            .collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
    }

    #[test]
    fn due_must_be_an_iso_date() {
        let (_d, mut s) = store();
        s.insert_notifications(&[note("a", "T1", "x", 1)]).unwrap();
        let g = s.pending_groups().unwrap().remove(0);
        s.save_group_result(
            &g,
            &[
                task("A", Some("next Fri")),
                task("B", Some("2026-13-01")),
                task("C", Some("2026-12-05")),
            ],
        )
        .unwrap();
        let mut dues: Vec<_> = s
            .open_tasks()
            .unwrap()
            .into_iter()
            .map(|t| (t.title, t.due))
            .collect();
        dues.sort();
        assert_eq!(
            dues,
            vec![
                ("A".into(), None),
                ("B".into(), None),
                ("C".into(), Some("2026-12-05".into()))
            ]
        );
    }

    #[test]
    fn labels_containing_separators_do_not_collide() {
        let mut a = note("a", "Acme|#dev", "x", 1);
        a.title = "Other".into();
        let mut b = note("b", "", "y", 2);
        b.title = "Acme".into();
        b.subtitle = "#dev".into();
        assert_ne!(group_key(&a), group_key(&b));
    }

    #[test]
    fn migrates_v0_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.db");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(
                "CREATE TABLE messages (id INTEGER PRIMARY KEY, uid TEXT NOT NULL UNIQUE, app_id TEXT NOT NULL,
                   app_name TEXT NOT NULL, title TEXT NOT NULL, subtitle TEXT NOT NULL, body TEXT NOT NULL,
                   thread_key TEXT NOT NULL, group_key TEXT NOT NULL, delivered_at INTEGER NOT NULL,
                   collected_at INTEGER NOT NULL, analyzed_at INTEGER);
                 CREATE TABLE tasks (id INTEGER PRIMARY KEY, group_key TEXT NOT NULL, app_name TEXT NOT NULL,
                   channel TEXT NOT NULL, title TEXT NOT NULL, detail TEXT NOT NULL, priority TEXT NOT NULL,
                   due TEXT, status TEXT NOT NULL DEFAULT 'todo', source_message_ids TEXT NOT NULL,
                   created_at INTEGER NOT NULL);
                 INSERT INTO messages VALUES (1,'u','com.hnc.discord','Discord','Bob','','hi','9','com.hnc.discord|9',1,1,1);
                 INSERT INTO tasks VALUES (1,'com.hnc.discord|9','Discord','Bob','Reply Bob','','medium',NULL,'todo','[1]',1);",
            )
            .unwrap();
        }
        let mut s = Store::open(&path).unwrap();
        let key = "com.hnc.discord\u{1f}thread\u{1f}9";
        assert_eq!(s.open_tasks().unwrap()[0].group_key, key);
        assert_eq!(s.open_task_titles(key).unwrap(), vec!["Reply Bob"]);
        // a new message of the same thread lands in the same group and sees the old task
        s.insert_notifications(&[Notification {
            uid: "v".into(),
            app_id: "com.hnc.discord".into(),
            title: "Bob".into(),
            subtitle: String::new(),
            body: "and?".into(),
            thread_key: "9".into(),
            delivered_at: 2,
        }])
        .unwrap();
        assert_eq!(s.pending_groups().unwrap()[0].key, key);
    }

    #[cfg(unix)]
    #[test]
    fn store_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let (d, _s) = store();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&d.path().join("sub")), 0o700);
        assert_eq!(mode(&d.path().join("sub/store.db")), 0o600);
    }
}
