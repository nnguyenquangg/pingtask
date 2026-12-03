//! What the desktop app shows and changes: the board, the app choice, collect and analyze.
//! The desktop shell (and the dev bridge used to walk the UI) are thin wrappers over these
//! functions; each call opens its own store connection.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow};
use serde::Serialize;

use crate::analyzer::{self, Provider};
use crate::source::{Source, app_name, default_choice, display_name};
use crate::store::{AppStats, Message, Store, Task};

/// Done tasks shown on the board (most recently created first).
pub const DONE_ON_BOARD: usize = 50;
/// Ignored tasks the board can list (most recently created first).
pub const IGNORED_ON_BOARD: usize = 50;

#[derive(Debug, Serialize)]
pub struct Board {
    pub tasks: Vec<BoardTask>,
    /// The most recently created ignored tasks, listed on request so one can be restored.
    pub ignored: Vec<BoardTask>,
    /// False until the user chose which apps to read (the app then opens on "Connect apps").
    pub chosen: bool,
}

#[derive(Debug, Serialize)]
pub struct BoardTask {
    #[serde(flatten)]
    pub task: Task,
    /// Source messages, oldest first.
    pub messages: Vec<Message>,
}

pub fn board(db: &Path) -> Result<Board> {
    let store = Store::open(db)?;
    let with_messages = |tasks: Vec<Task>| {
        tasks
            .into_iter()
            .map(|task| {
                let messages = store
                    .messages_by_ids(&task.source_message_ids)?
                    .into_iter()
                    .map(clean_message)
                    .collect();
                Ok(BoardTask { task, messages })
            })
            .collect::<Result<Vec<_>>>()
    };
    Ok(Board {
        tasks: with_messages(store.board_tasks(DONE_ON_BOARD)?)?,
        ignored: with_messages(store.ignored_tasks(IGNORED_ON_BOARD)?)?,
        chosen: store.chosen_apps()?.is_some(),
    })
}

/// Message text is other people's; invisible and control characters are dropped before it is
/// shown (the page itself only ever inserts it as text).
fn clean_message(m: Message) -> Message {
    Message {
        app_name: crate::sanitize(&m.app_name),
        title: crate::sanitize(&m.title),
        subtitle: crate::sanitize(&m.subtitle),
        body: crate::sanitize(&m.body),
        ..m
    }
}

pub fn set_status(db: &Path, id: i64, status: &str) -> Result<()> {
    if !Store::open(db)?.set_task_status(id, status)? {
        return Err(anyhow!("no task {id}"));
    }
    Ok(())
}

#[derive(Debug, Serialize, PartialEq)]
pub struct ConnectApp {
    pub app_id: String,
    pub name: String,
    pub notifications: i64,
    /// A known chat app (listed first, on by default).
    pub chat: bool,
    pub on: bool,
}

#[derive(Debug, Serialize)]
pub struct Connect {
    /// Set when the notification store cannot be read (e.g. no Full Disk Access).
    pub error: Option<String>,
    pub chosen: bool,
    pub apps: Vec<ConnectApp>,
    pub names: Vec<String>,
}

/// The "Connect your apps" dialog: apps in the notification store (chat apps first), which are
/// read, and the user's names. Chosen apps that never notified are listed too.
pub fn connect(db: &Path, source: &dyn Source) -> Result<Connect> {
    let store = Store::open(db)?;
    let saved = store.chosen_apps()?;
    let names = store.user_names()?;
    let detected = match source.apps() {
        Ok(d) => d,
        Err(e) => {
            return Ok(Connect {
                error: Some(analyzer::safe_error(&e)),
                chosen: saved.is_some(),
                apps: vec![],
                names,
            });
        }
    };
    let chosen = saved.clone().unwrap_or_else(|| default_choice(&detected));
    let mut apps: Vec<ConnectApp> = detected
        .iter()
        .map(|a| ConnectApp {
            app_id: a.app_id.clone(),
            name: display_name(&a.app_id),
            notifications: a.notifications,
            chat: app_name(&a.app_id).is_some(),
            on: chosen.contains(&a.app_id),
        })
        .collect();
    for id in &chosen {
        if !detected.iter().any(|a| &a.app_id == id) {
            apps.push(ConnectApp {
                app_id: id.clone(),
                name: display_name(id),
                notifications: 0,
                chat: app_name(id).is_some(),
                on: true,
            });
        }
    }
    apps.sort_by_key(|a| !a.chat);
    Ok(Connect {
        error: None,
        chosen: saved.is_some(),
        apps,
        names,
    })
}

/// Saves the dialog: the apps to read (each detected, or a known chat app) and the names.
pub fn save_connect(
    db: &Path,
    source: &dyn Source,
    apps: &[String],
    names: &[String],
) -> Result<()> {
    let detected = source.apps();
    let mut chosen: Vec<String> = Vec::new();
    for id in apps {
        let known = app_name(id).is_some()
            || detected
                .as_ref()
                .is_ok_and(|d| d.iter().any(|a| &a.app_id == id));
        if !known {
            return Err(match &detected {
                Ok(_) => anyhow!("unknown app"),
                Err(e) => anyhow!("cannot check the apps: {}", analyzer::safe_error(e)),
            });
        }
        if !chosen.contains(id) {
            chosen.push(id.clone());
        }
    }
    if chosen.is_empty() {
        return Err(anyhow!("turn on at least one app"));
    }
    let mut store = Store::open(db)?;
    store.set_chosen_apps(&chosen)?;
    store.set_user_names(names)?;
    Ok(())
}

#[derive(Debug, Serialize, PartialEq)]
pub struct CollectReport {
    pub added: usize,
    pub duplicates: usize,
    pub seen: usize,
}

/// Copies new notifications of the chosen apps (the known chat apps until the user chose).
pub fn collect(db: &Path, source: &dyn Source) -> Result<CollectReport> {
    let mut store = Store::open(db)?;
    let apps = match store.chosen_apps()? {
        Some(apps) => apps,
        None => default_choice(&source.apps()?),
    };
    let items = source.read(&apps)?;
    let c = store.collect(&items)?;
    Ok(CollectReport {
        added: c.added,
        duplicates: c.duplicates,
        seen: items.len(),
    })
}

#[derive(Debug, Serialize, PartialEq)]
pub struct AnalyzeReport {
    pub calls: usize,
    pub added: usize,
    pub updated: usize,
    pub failed: usize,
    /// Set when the provider was unavailable and the run stopped.
    pub stopped: Option<String>,
}

/// Lets one analysis run at a time: it calls the AI for minutes.
#[derive(Default)]
pub struct Jobs {
    analyzing: AtomicBool,
}

impl Jobs {
    pub fn analyze(
        &self,
        db: &Path,
        provider: &dyn Provider,
        today: &str,
    ) -> Result<AnalyzeReport> {
        if self.analyzing.swap(true, Ordering::SeqCst) {
            return Err(anyhow!("an analysis is already running"));
        }
        // Cleared on drop, so a panic in the provider or store does not block every later run.
        let _running = Running(&self.analyzing);
        let mut store = Store::open(db)?;
        let r = analyzer::analyze(&mut store, provider, today)?;
        Ok(AnalyzeReport {
            calls: r.calls,
            added: r.tasks_added,
            updated: r.tasks_updated,
            failed: r.failed,
            stopped: r.stopped.map(|s| crate::sanitize(&s)),
        })
    }

    #[cfg(test)]
    fn analyzing(&self) -> bool {
        self.analyzing.load(Ordering::SeqCst)
    }
}

struct Running<'a>(&'a AtomicBool);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[derive(Debug, Serialize)]
pub struct Sources {
    /// Set when the notification store cannot be read.
    pub error: Option<String>,
    pub stored: i64,
    pub apps: Vec<SourceApp>,
}

#[derive(Debug, Serialize)]
pub struct SourceApp {
    #[serde(flatten)]
    pub stats: AppStats,
    pub read: bool,
}

/// The Sources page: per stored app, messages/threads/open tasks and whether it is read.
pub fn sources(db: &Path, source: &dyn Source) -> Result<Sources> {
    let store = Store::open(db)?;
    let (error, detected) = match source.apps() {
        Ok(d) => (None, d),
        Err(e) => (Some(analyzer::safe_error(&e)), vec![]),
    };
    let chosen = store
        .chosen_apps()?
        .unwrap_or_else(|| default_choice(&detected));
    let apps = store
        .app_stats()?
        .into_iter()
        .map(|stats| SourceApp {
            read: chosen.contains(&stats.app_id),
            stats: AppStats {
                app_name: crate::sanitize(&stats.app_name),
                ..stats
            },
        })
        .collect();
    Ok(Sources {
        error,
        stored: store.message_count()?,
        apps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{DetectedApp, Notification};

    struct Fake {
        apps: Vec<DetectedApp>,
        items: Vec<Notification>,
        broken: bool,
    }

    impl Source for Fake {
        fn read(&self, apps: &[String]) -> Result<Vec<Notification>> {
            if self.broken {
                return Err(anyhow!("cannot read; grant Full Disk Access"));
            }
            Ok(self
                .items
                .iter()
                .filter(|n| apps.contains(&n.app_id))
                .cloned()
                .collect())
        }
        fn apps(&self) -> Result<Vec<DetectedApp>> {
            if self.broken {
                return Err(anyhow!("cannot read; grant Full Disk Access"));
            }
            Ok(self.apps.clone())
        }
    }

    fn n(uid: &str, app: &str, body: &str, at: i64) -> Notification {
        Notification {
            uid: uid.into(),
            app_id: app.into(),
            title: "Minh".into(),
            subtitle: "#release".into(),
            body: body.into(),
            thread_key: "t".into(),
            delivered_at: at,
        }
    }

    const SLACK: &str = "com.tinyspeck.slackmacgap";
    const PW: &str = "com.apple.passwords";

    fn fake() -> Fake {
        Fake {
            apps: vec![
                DetectedApp {
                    app_id: PW.into(),
                    notifications: 9,
                },
                DetectedApp {
                    app_id: SLACK.into(),
                    notifications: 2,
                },
            ],
            items: vec![
                n(
                    "a",
                    SLACK,
                    "can you review PR 412 <img src=x onerror=alert(1)>",
                    10,
                ),
                n("b", PW, "password changed", 11),
            ],
            broken: false,
        }
    }

    #[test]
    fn connect_lists_chat_apps_first_and_saves_like_setup() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("s.db");
        let c = connect(&db, &fake()).unwrap();
        assert!(!c.chosen);
        assert_eq!(
            c.apps
                .iter()
                .map(|a| (a.name.as_str(), a.on))
                .collect::<Vec<_>>(),
            vec![("Slack", true), ("passwords", false)]
        );
        assert!(save_connect(&db, &fake(), &[], &[]).is_err());
        assert!(save_connect(&db, &fake(), &["evil.app".into()], &[]).is_err());
        save_connect(
            &db,
            &fake(),
            &[PW.into(), PW.into(), "com.vng.zalo".into()],
            &["Quang".into(), " ".into()],
        )
        .unwrap();
        let store = Store::open(&db).unwrap();
        assert_eq!(
            store.chosen_apps().unwrap(),
            Some(vec![PW.to_string(), "com.vng.zalo".to_string()])
        );
        assert_eq!(store.user_names().unwrap(), vec!["Quang".to_string()]);
        let c = connect(&db, &fake()).unwrap();
        assert!(c.chosen);
        let zalo = c.apps.iter().find(|a| a.app_id == "com.vng.zalo").unwrap();
        assert!(zalo.on && zalo.chat && zalo.notifications == 0);
    }

    #[test]
    fn unreadable_source_is_reported_not_empty() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("s.db");
        let broken = Fake {
            broken: true,
            ..fake()
        };
        let c = connect(&db, &broken).unwrap();
        assert!(c.error.unwrap().contains("Full Disk Access"));
        assert!(collect(&db, &broken).is_err());
        assert!(sources(&db, &broken).unwrap().error.is_some());
    }

    #[test]
    fn collect_then_board_shows_tasks_with_their_messages() {
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("s.db");
        let r = collect(&db, &fake()).unwrap();
        assert_eq!(
            r,
            CollectReport {
                added: 1,
                duplicates: 0,
                seen: 1
            }
        );
        struct OneTask;
        impl Provider for OneTask {
            fn name(&self) -> &'static str {
                "fake"
            }
            fn complete(
                &self,
                _prompt: &str,
                _schema: &serde_json::Value,
            ) -> Result<serde_json::Value> {
                Ok(
                    serde_json::json!({"tasks":[{"title":"Review PR 412","detail":"","priority":"high","due":null,"source_message_ids":[],"existing_task_id":null}]}),
                )
            }
        }
        let jobs = Jobs::default();
        let a = jobs.analyze(&db, &OneTask, "2026-12-03").unwrap();
        assert_eq!((a.calls, a.added), (1, 1));
        assert!(!jobs.analyzing());
        let b = board(&db).unwrap();
        assert_eq!(b.tasks.len(), 1);
        let t = &b.tasks[0];
        assert_eq!(t.task.status, "new");
        assert_eq!(t.messages.len(), 1);
        assert!(t.messages[0].body.contains("<img src=x"));
        set_status(&db, t.task.id, "doing").unwrap();
        assert!(set_status(&db, t.task.id, "archived").is_err());
        assert!(set_status(&db, 4242, "todo").is_err());
        assert_eq!(board(&db).unwrap().tasks[0].task.status, "doing");
        let s = sources(&db, &fake()).unwrap();
        assert_eq!(s.stored, 1);
        assert_eq!(s.apps.len(), 1);
        assert!(s.apps[0].read);
        assert_eq!(s.apps[0].stats.open_tasks, 1);
    }

    #[test]
    fn a_second_analysis_while_one_runs_is_refused() {
        let jobs = Jobs::default();
        jobs.analyzing.store(true, Ordering::SeqCst);
        struct Never;
        impl Provider for Never {
            fn name(&self) -> &'static str {
                "never"
            }
            fn complete(&self, _p: &str, _s: &serde_json::Value) -> Result<serde_json::Value> {
                unreachable!()
            }
        }
        let d = tempfile::tempdir().unwrap();
        let err = jobs
            .analyze(&d.path().join("s.db"), &Never, "2026-12-03")
            .unwrap_err();
        assert!(err.to_string().contains("already running"));
        assert!(jobs.analyzing());
    }

    #[test]
    fn a_panicking_analysis_does_not_block_the_next_one() {
        struct Boom;
        impl Provider for Boom {
            fn name(&self) -> &'static str {
                "boom"
            }
            fn complete(&self, _p: &str, _s: &serde_json::Value) -> Result<serde_json::Value> {
                panic!("odd reply")
            }
        }
        let d = tempfile::tempdir().unwrap();
        let db = d.path().join("s.db");
        collect(&db, &fake()).unwrap();
        let jobs = Jobs::default();
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            jobs.analyze(&db, &Boom, "2026-12-03")
        }));
        assert!(r.is_err());
        assert!(!jobs.analyzing());
    }
}
