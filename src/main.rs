use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};

use task_tracker::analyzer::{self, provider_by_name};
use task_tracker::source::{Notification, Source, macos::MacosSource};
use task_tracker::store::{self, Store};
use task_tracker::{local_today, sanitize};

#[derive(Parser)]
#[command(
    version,
    about = "Turn chat notifications from the OS into tasks with AI"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Copy new chat notifications from the OS into the local store
    Collect,
    /// Extract tasks from collected, not yet analyzed threads
    Analyze {
        #[arg(long, default_value = "claude", value_parser = ["claude", "codex"])]
        provider: String,
        /// Also retry messages given up on after repeated unusable replies
        #[arg(long)]
        retry_failed: bool,
    },
    /// Collect, then analyze, once
    Run {
        #[arg(long, default_value = "claude", value_parser = ["claude", "codex"])]
        provider: String,
    },
    /// Collect and analyze every N seconds until stopped
    Watch {
        #[arg(long, default_value = "claude", value_parser = ["claude", "codex"])]
        provider: String,
        #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u64).range(10..))]
        interval: u64,
    },
    /// List open tasks, newest first
    Tasks {
        #[arg(long)]
        json: bool,
    },
}

fn open_store() -> Result<Store> {
    Store::open(&store::default_path()?)
}

fn read_os() -> Result<Vec<Notification>> {
    MacosSource::from_env()?.read()
}

fn save(store: &mut Store, items: &[Notification]) -> Result<()> {
    let added = store.insert_notifications(items)?;
    println!(
        "collected: {added} new of {} chat notifications ({} stored)",
        items.len(),
        store.message_count()?
    );
    Ok(())
}

/// Returns false when the provider was unavailable and the run stopped early.
fn analyze(store: &mut Store, provider: &str) -> Result<bool> {
    let p = provider_by_name(provider)?;
    let r = analyzer::analyze(store, p.as_ref(), &local_today())?;
    println!(
        "analyzed: {} calls with {provider}, {} new tasks, {} unusable replies",
        r.calls, r.tasks_added, r.failed
    );
    if let Some(why) = &r.stopped {
        println!("stopped: {provider} is unavailable, nothing counted, next run retries: {why}");
    }
    let given_up = store.given_up_count()?;
    if given_up > 0 {
        println!(
            "note: {given_up} messages skipped after {} unusable replies (retry with `analyze --retry-failed`)",
            store::MAX_ATTEMPTS
        );
    }
    Ok(r.stopped.is_none())
}

/// One-shot commands exit non-zero when the provider was unavailable, so scripts notice.
fn finish(completed: bool) -> Result<()> {
    if completed {
        Ok(())
    } else {
        std::process::exit(2)
    }
}

fn print_tasks(store: &Store, json: bool) -> Result<()> {
    let tasks = store.open_tasks()?;
    if json {
        println!("{}", serde_json::to_string_pretty(&tasks)?);
        return Ok(());
    }
    if tasks.is_empty() {
        println!("no open tasks");
    }
    for t in tasks {
        let due = t.due.map(|d| format!(" due {d}")).unwrap_or_default();
        // Fields come from other people's messages via the model: strip terminal escapes.
        println!(
            "#{:<4} [{:<6}] {} · {} — {}{due}",
            t.id,
            t.priority,
            t.app_name,
            sanitize(&t.channel),
            sanitize(&t.title)
        );
        if !t.detail.is_empty() {
            println!("       {}", sanitize(&t.detail).replace('\n', "\n       "));
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        // The OS is read before the store is opened, so a missing permission fails without
        // creating or touching the store.
        Command::Collect => {
            let items = read_os()?;
            save(&mut open_store()?, &items)
        }
        Command::Analyze {
            provider,
            retry_failed,
        } => {
            let mut store = open_store()?;
            if retry_failed {
                println!("retrying {} messages", store.reset_failures()?);
            }
            finish(analyze(&mut store, &provider)?)
        }
        Command::Run { provider } => {
            let items = read_os()?;
            let mut store = open_store()?;
            save(&mut store, &items)?;
            finish(analyze(&mut store, &provider)?)
        }
        Command::Watch { provider, interval } => {
            let mut store = open_store()?;
            loop {
                // A failed collect (permission revoked, OS DB busy) still lets already
                // collected messages be analyzed; a failed cycle never ends the watch.
                if let Err(e) = read_os().and_then(|items| save(&mut store, &items)) {
                    eprintln!("collect failed: {e:#}");
                }
                if let Err(e) = analyze(&mut store, &provider) {
                    eprintln!("analyze failed: {e:#}");
                }
                std::thread::sleep(Duration::from_secs(interval));
            }
        }
        Command::Tasks { json } => print_tasks(&open_store()?, json),
    }
}
