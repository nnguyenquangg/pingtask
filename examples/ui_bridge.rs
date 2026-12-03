//! DEV ONLY: serves `desktop/ui` on 127.0.0.1 with the desktop commands over HTTP, so the UI can
//! be walked with Playwright (WKWebView has no WebDriver). It calls the same `board` functions as
//! the Tauri shell. Never part of a shipped binary; it serves private messages without auth, so
//! it binds to loopback only and refuses any other Host header.
//!
//! `TT_DB=<temp store> TT_NOTIF_DB=<fixture db> cargo run --example ui_bridge -- 8765`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use task_tracker::analyzer::{provider_by_name, safe_error};
use task_tracker::board::{self, Jobs};
use task_tracker::source::macos::MacosSource;
use tiny_http::{Header, Method, Response, Server};

const API_JS: &str = "// bridge transport (dev only)\nwindow.api = async (cmd, args = {}) => {\n  const r = await fetch('/invoke/' + cmd, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(args) });\n  const v = await r.json();\n  if (!r.ok) throw v;\n  return v;\n};\n";

fn call(db: &Path, jobs: &Jobs, cmd: &str, args: &Value) -> anyhow::Result<Value> {
    let src = || MacosSource::from_env();
    let strings = |k: &str| -> Vec<String> {
        args[k]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    Ok(match cmd {
        "load_board" => serde_json::to_value(board::board(db)?)?,
        "set_status" => {
            let id = args["id"].as_i64().ok_or_else(|| anyhow::anyhow!("id"))?;
            let status = args["status"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("status"))?;
            board::set_status(db, id, status)?;
            Value::Null
        }
        "load_connect" => serde_json::to_value(board::connect(db, &src()?)?)?,
        "save_connect" => {
            board::save_connect(db, &src()?, &strings("apps"), &strings("names"))?;
            Value::Null
        }
        "collect" => serde_json::to_value(board::collect(db, &src()?)?)?,
        "analyze" => {
            let name = std::env::var("TT_BRIDGE_PROVIDER").unwrap_or_else(|_| "claude".into());
            let p = provider_by_name(&name)?;
            serde_json::to_value(jobs.analyze(db, p.as_ref(), &task_tracker::local_today())?)?
        }
        "load_sources" => serde_json::to_value(board::sources(db, &src()?)?)?,
        other => anyhow::bail!("unknown command {other}"),
    })
}

fn main() -> anyhow::Result<()> {
    let port: u16 = std::env::args()
        .nth(1)
        .map(|p| p.parse())
        .transpose()?
        .unwrap_or(8765);
    let db = task_tracker::store::default_path()?;
    let ui = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("desktop/ui");
    let jobs = Arc::new(Jobs::default());
    let server = Server::http(("127.0.0.1", port)).map_err(|e| anyhow::anyhow!("{e}"))?;
    let host = format!("127.0.0.1:{port}");
    eprintln!("ui bridge on http://{host}/ (store {})", db.display());
    // One thread per request, like the Tauri shell runs commands concurrently, so the walk
    // exercises the one-analysis-at-a-time guard.
    for req in server.incoming_requests() {
        let (db, ui, jobs, host) = (db.clone(), ui.clone(), jobs.clone(), host.clone());
        std::thread::spawn(move || serve(req, &db, &ui, &jobs, &host));
    }
    Ok(())
}

fn serve(mut req: tiny_http::Request, db: &Path, ui: &Path, jobs: &Jobs, host: &str) {
    let host_ok = req
        .headers()
        .iter()
        .any(|h| h.field.equiv("Host") && h.value.as_str() == host);
    if !host_ok {
        let _ = req.respond(Response::from_string("forbidden").with_status_code(403));
        return;
    }
    let url = req.url().split('?').next().unwrap_or("/").to_string();
    let ctype = |v: &str| Header::from_bytes("Content-Type", v).unwrap();
    if let Some(cmd) = url.strip_prefix("/invoke/") {
        // A page on another site can POST here without reading the reply; a JSON content type
        // forces a CORS preflight (never answered) and a foreign Origin is refused.
        let header = |name: &str| {
            req.headers()
                .iter()
                .find(|h| h.field.as_str().as_str().eq_ignore_ascii_case(name))
                .map(|h| h.value.as_str().to_string())
        };
        let same_origin = header("Origin").is_none_or(|o| o == format!("http://{host}"));
        let json = header("Content-Type").is_some_and(|c| c.starts_with("application/json"));
        if *req.method() != Method::Post || !same_origin || !json {
            let _ = req
                .respond(Response::from_string("same-origin JSON POST only").with_status_code(403));
            return;
        }
        let mut body = String::new();
        let _ = req.as_reader().read_to_string(&mut body);
        let args: Value = serde_json::from_str(&body).unwrap_or(json!({}));
        let (code, out) = match call(db, jobs, cmd, &args) {
            Ok(v) => (200, v),
            Err(e) => (400, Value::String(safe_error(&e))),
        };
        let _ = req.respond(
            Response::from_string(out.to_string())
                .with_status_code(code)
                .with_header(ctype("application/json")),
        );
        return;
    }
    if url == "/api.js" {
        let _ = req.respond(Response::from_string(API_JS).with_header(ctype("text/javascript")));
        return;
    }
    let rel = if url == "/" {
        "index.html"
    } else {
        url.trim_start_matches('/')
    };
    if rel.split('/').any(|p| p == ".." || p.is_empty()) {
        let _ = req.respond(Response::from_string("not found").with_status_code(404));
        return;
    }
    let kind = match Path::new(rel).extension().and_then(|e| e.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css",
        Some("js") => "text/javascript",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    match std::fs::read(ui.join(rel)) {
        Ok(bytes) => {
            let _ = req.respond(Response::from_data(bytes).with_header(ctype(kind)));
        }
        Err(_) => {
            let _ = req.respond(Response::from_string("not found").with_status_code(404));
        }
    }
}
