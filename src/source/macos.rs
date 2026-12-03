//! macOS: the `usernoted` notification database (read-only).

use std::path::PathBuf;

use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OpenFlags};

use super::{DetectedApp, Notification, Source};

/// Seconds between 1970-01-01 and 2001-01-01 (Core Data reference date).
const CORE_DATA_EPOCH: i64 = 978_307_200;

/// (app identifier, uuid, plist data, delivered date) of one `record` row.
type RawRecord = (String, Vec<u8>, Vec<u8>, f64);

pub struct MacosSource {
    pub db_path: PathBuf,
}

impl MacosSource {
    fn connect(&self) -> rusqlite::Result<Connection> {
        Connection::open_with_flags(
            &self.db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
    }

    fn unreadable(&self) -> String {
        format!(
            "cannot read the macOS notification database at {}. Grant Full Disk Access to \
             the app running task-tracker (System Settings → Privacy & Security → Full Disk Access)",
            self.db_path.display()
        )
    }

    /// `TT_NOTIF_DB` overrides the default location (used by tests).
    pub fn from_env() -> Result<Self> {
        let db_path = match std::env::var_os("TT_NOTIF_DB") {
            Some(p) => PathBuf::from(p),
            None => dirs::home_dir()
                .ok_or_else(|| anyhow!("no home directory"))?
                .join("Library/Group Containers/group.com.apple.usernoted/db2/db"),
        };
        Ok(Self { db_path })
    }
}

impl Source for MacosSource {
    fn apps(&self) -> Result<Vec<DetectedApp>> {
        let query = || -> rusqlite::Result<Vec<DetectedApp>> {
            let conn = self.connect()?;
            let mut stmt = conn.prepare(
                "SELECT a.identifier, COUNT(r.rec_id) AS n
                 FROM app a JOIN record r ON r.app_id = a.app_id
                 WHERE a.identifier IS NOT NULL
                 GROUP BY a.identifier ORDER BY n DESC, a.identifier",
            )?;
            stmt.query_map([], |row| {
                Ok(DetectedApp {
                    app_id: row.get(0)?,
                    notifications: row.get(1)?,
                })
            })?
            .collect()
        };
        query().with_context(|| self.unreadable())
    }

    fn read(&self, apps: &[String]) -> Result<Vec<Notification>> {
        let open = || -> rusqlite::Result<Vec<RawRecord>> {
            let conn = self.connect()?;
            let mut stmt = conn.prepare(
                "SELECT a.identifier, r.uuid, r.data, COALESCE(r.delivered_date, r.request_date, 0)
                 FROM record r JOIN app a ON a.app_id = r.app_id
                 WHERE r.data IS NOT NULL AND r.uuid IS NOT NULL",
            )?;
            stmt.query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })?
            .collect()
        };
        let rows = open().with_context(|| self.unreadable())?;

        let mut out = Vec::new();
        for (app_id, uuid, data, delivered) in rows {
            if !apps.contains(&app_id) {
                continue;
            }
            // A record whose plist does not parse is skipped, not fatal: one bad row must not
            // stop collection of the others.
            let Some(n) = parse_record(&app_id, &uuid, &data, delivered) else {
                continue;
            };
            out.push(n);
        }
        Ok(out)
    }
}

fn parse_record(app_id: &str, uuid: &[u8], data: &[u8], delivered: f64) -> Option<Notification> {
    let value: plist::Value = plist::from_bytes(data).ok()?;
    let req = value.as_dictionary()?.get("req")?.as_dictionary()?;
    let s = |k: &str| {
        req.get(k)
            .and_then(|v| v.as_string())
            .map(crate::sanitize)
            .unwrap_or_default()
    };
    let (title, subtitle, body) = (s("titl"), s("subt"), s("body"));
    if title.is_empty() && body.is_empty() {
        return None;
    }
    Some(Notification {
        uid: uuid.iter().map(|b| format!("{b:02x}")).collect(),
        app_id: app_id.to_string(),
        title,
        subtitle,
        body,
        thread_key: s("thre"),
        // A record without any date is dated when collected rather than 2001-01-01.
        delivered_at: if delivered > 0.0 {
            delivered as i64 + CORE_DATA_EPOCH
        } else {
            crate::now_unix()
        },
    })
}

#[cfg(test)]
pub mod fixture {
    //! Builds a notification DB with the same shape as macOS's, for tests.
    use rusqlite::{Connection, params};
    use std::path::Path;

    pub fn create(path: &Path) -> Connection {
        let c = Connection::open(path).unwrap();
        c.execute_batch(
            "CREATE TABLE app (app_id INTEGER PRIMARY KEY, identifier VARCHAR, badge INTEGER NULL);
             CREATE TABLE record (rec_id INTEGER PRIMARY KEY, app_id INTEGER, uuid BLOB, data BLOB,
               request_date REAL, request_last_date REAL, delivered_date REAL, presented Bool,
               style INTEGER, snooze_fire_date REAL);",
        )
        .unwrap();
        c
    }

    pub fn add(
        c: &Connection,
        app: &str,
        uuid: u8,
        fields: &[(&str, &str)],
        delivered_core_data: f64,
    ) {
        c.execute(
            "INSERT OR IGNORE INTO app (identifier) SELECT ?1 WHERE NOT EXISTS (SELECT 1 FROM app WHERE identifier = ?1)",
            params![app],
        )
        .unwrap();
        let app_id: i64 = c
            .query_row(
                "SELECT app_id FROM app WHERE identifier = ?1",
                params![app],
                |r| r.get(0),
            )
            .unwrap();
        let mut req = plist::Dictionary::new();
        for (k, v) in fields {
            req.insert((*k).into(), plist::Value::String((*v).into()));
        }
        let mut root = plist::Dictionary::new();
        root.insert("req".into(), plist::Value::Dictionary(req));
        root.insert("app".into(), plist::Value::String(app.into()));
        let mut data = Vec::new();
        plist::to_writer_binary(&mut data, &plist::Value::Dictionary(root)).unwrap();
        c.execute(
            "INSERT INTO record (app_id, uuid, data, delivered_date) VALUES (?1, ?2, ?3, ?4)",
            params![app_id, vec![uuid; 16], data, delivered_core_data],
        )
        .unwrap();
    }

    pub fn remove(c: &Connection, uuid: u8) {
        c.execute(
            "DELETE FROM record WHERE uuid = ?1",
            params![vec![uuid; 16]],
        )
        .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_chosen_apps_and_skips_others() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let c = fixture::create(&path);
        fixture::add(
            &c,
            "com.tinyspeck.slackmacgap",
            1,
            &[
                ("titl", "Acme"),
                ("subt", "#dev"),
                ("body", "Can you review PR 12 by Friday?"),
                ("thre", "T1|msg|C1"),
            ],
            817_733_907.2,
        );
        fixture::add(
            &c,
            "com.hnc.discord",
            2,
            &[
                ("titl", "\u{2068}Trang\u{2069} (\u{2068}Group\u{2069})"),
                ("body", "deploy ok?"),
                ("thre", "123"),
            ],
            817_733_900.0,
        );
        fixture::add(
            &c,
            "com.apple.passwords",
            3,
            &[("titl", "Password"), ("body", "x")],
            1.0,
        );

        let src = MacosSource { db_path: path };
        let detected = src.apps().unwrap();
        assert_eq!(detected.len(), 3);
        let chosen = crate::source::default_choice(&detected);
        assert_eq!(chosen.len(), 2, "passwords is not a chat app");
        let got = src.read(&chosen).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(src.read(&["com.apple.passwords".into()]).unwrap().len(), 1);
        let slack = got
            .iter()
            .find(|n| n.app_id == "com.tinyspeck.slackmacgap")
            .unwrap();
        assert_eq!(slack.subtitle, "#dev");
        assert_eq!(slack.thread_key, "T1|msg|C1");
        assert_eq!(slack.body, "Can you review PR 12 by Friday?");
        assert_eq!(slack.uid, "01".repeat(16));
        // 817733907 s after 2001-01-01 = 2026-11-30T12:18:27Z (date -u -r 1796041107)
        assert_eq!(slack.delivered_at, 1_796_041_107);
        let discord = got.iter().find(|n| n.app_id == "com.hnc.discord").unwrap();
        assert_eq!(discord.title, "Trang (Group)");
    }

    #[test]
    fn dismissed_record_stays_in_the_store() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let c = fixture::create(&path);
        fixture::add(
            &c,
            "com.hnc.discord",
            7,
            &[("titl", "Bob"), ("body", "ship it?"), ("thre", "9")],
            817_733_900.0,
        );
        let src = MacosSource { db_path: path };
        let apps = vec!["com.hnc.discord".to_string()];
        let mut store = crate::store::Store::open(&dir.path().join("store.db")).unwrap();
        assert_eq!(
            store
                .insert_notifications(&src.read(&apps).unwrap())
                .unwrap(),
            1
        );
        fixture::remove(&c, 7);
        assert!(src.read(&apps).unwrap().is_empty());
        assert_eq!(
            store
                .insert_notifications(&src.read(&apps).unwrap())
                .unwrap(),
            0
        );
        assert_eq!(store.message_count().unwrap(), 1);
    }

    #[test]
    fn unreadable_db_names_full_disk_access() {
        let err = MacosSource {
            db_path: "/nonexistent/dir/db".into(),
        }
        .read(&[])
        .unwrap_err();
        assert!(format!("{err:#}").contains("Full Disk Access"));
    }
}
