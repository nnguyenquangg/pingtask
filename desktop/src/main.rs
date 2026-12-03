//! Desktop shell: a Tauri window over `task_tracker::board`. Every command is a thin wrapper;
//! the logic and its tests live in the library.

use std::path::PathBuf;
use std::sync::Arc;

use task_tracker::analyzer::{provider_by_name, safe_error};
use task_tracker::board::{self, AnalyzeReport, Board, CollectReport, Connect, Jobs, Sources};
use task_tracker::source::macos::MacosSource;
use task_tracker::store;

struct App {
    db: PathBuf,
    jobs: Arc<Jobs>,
}

type Reply<T> = Result<T, String>;

fn err(e: anyhow::Error) -> String {
    safe_error(&e)
}

fn source() -> Reply<MacosSource> {
    MacosSource::from_env().map_err(err)
}

#[tauri::command]
fn load_board(app: tauri::State<App>) -> Reply<Board> {
    board::board(&app.db).map_err(err)
}

#[tauri::command]
fn set_status(app: tauri::State<App>, id: i64, status: String) -> Reply<()> {
    board::set_status(&app.db, id, &status).map_err(err)
}

#[tauri::command]
fn load_connect(app: tauri::State<App>) -> Reply<Connect> {
    board::connect(&app.db, &source()?).map_err(err)
}

#[tauri::command]
fn save_connect(app: tauri::State<App>, apps: Vec<String>, names: Vec<String>) -> Reply<()> {
    board::save_connect(&app.db, &source()?, &apps, &names).map_err(err)
}

#[tauri::command]
async fn collect(app: tauri::State<'_, App>) -> Reply<CollectReport> {
    let db = app.db.clone();
    tauri::async_runtime::spawn_blocking(move || board::collect(&db, &source()?).map_err(err))
        .await
        .map_err(|e| e.to_string())?
}

/// Runs `claude` for every waiting thread, off the UI thread; one run at a time.
#[tauri::command]
async fn analyze(app: tauri::State<'_, App>) -> Reply<AnalyzeReport> {
    let (db, jobs) = (app.db.clone(), app.jobs.clone());
    tauri::async_runtime::spawn_blocking(move || {
        let provider = provider_by_name("claude").map_err(err)?;
        jobs.analyze(&db, provider.as_ref(), &task_tracker::local_today())
            .map_err(err)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn load_sources(app: tauri::State<App>) -> Reply<Sources> {
    board::sources(&app.db, &source()?).map_err(err)
}

/// An app opened from Finder gets a minimal PATH; the AI CLIs are usually installed in the
/// user's own bin folders, so those are added (after whatever PATH already has).
fn extend_path() {
    let mut parts: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let extra = [
        home.as_ref().map(|h| h.join(".local/bin")),
        home.as_ref().map(|h| h.join(".claude/local")),
        Some(PathBuf::from("/opt/homebrew/bin")),
        Some(PathBuf::from("/usr/local/bin")),
    ];
    for dir in extra.into_iter().flatten() {
        if !parts.contains(&dir) {
            parts.push(dir);
        }
    }
    if let Ok(joined) = std::env::join_paths(parts) {
        // SAFETY: called once at start, before any other thread exists.
        unsafe { std::env::set_var("PATH", joined) };
    }
}

fn main() {
    extend_path();
    let db = store::default_path().expect("no data directory for the task store");
    tauri::Builder::default()
        .manage(App {
            db,
            jobs: Arc::new(Jobs::default()),
        })
        .invoke_handler(tauri::generate_handler![
            load_board,
            set_status,
            load_connect,
            save_connect,
            collect,
            analyze,
            load_sources
        ])
        .run(tauri::generate_context!())
        .expect("error while running the desktop app");
}
