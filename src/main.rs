use std::io::IsTerminal;
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};

use task_tracker::analyzer::{self, provider_by_name};
use task_tracker::choice;
use task_tracker::source::{DetectedApp, Notification, Source, default_choice, macos::MacosSource};
use task_tracker::store::{self, Store};
use task_tracker::{local_today, sanitize};

#[derive(Parser)]
#[command(
    name = "pingtask",
    version,
    about = "Pingtask: turn chat notifications into tasks with AI"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Copy new notifications of the chosen apps from the OS into the local store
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
    /// Start over from a day: delete every task and the messages before that day, analyze the
    /// rest again, and never collect older notifications
    Reset {
        /// `today` or YYYY-MM-DD (local midnight)
        #[arg(long)]
        since: String,
    },
    /// List open tasks, newest first
    Tasks {
        #[arg(long)]
        json: bool,
    },
    /// Choose which apps to read and tell the AI your names (asks in the terminal)
    Setup,
    /// List apps that have notifications and whether they are read; change the choice
    Apps {
        /// Start reading this app (bundle id or name as listed)
        #[arg(long, value_name = "APP")]
        on: Vec<String>,
        /// Stop reading this app
        #[arg(long, value_name = "APP")]
        off: Vec<String>,
    },
}

/// Local midnight of `today` or a YYYY-MM-DD day, in unix seconds.
fn start_of_day(day: &str) -> Result<i64> {
    let date = if day == "today" {
        chrono::Local::now().date_naive()
    } else {
        chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .map_err(|_| anyhow::anyhow!("--since takes today or YYYY-MM-DD, not {day:?}"))?
    };
    if date > chrono::Local::now().date_naive() {
        anyhow::bail!("--since {day} is in the future: it would delete everything");
    }
    date.and_hms_opt(0, 0, 0)
        .and_then(|t| t.and_local_timezone(chrono::Local).earliest())
        .map(|t| t.timestamp())
        .ok_or_else(|| anyhow::anyhow!("{day} has no local midnight"))
}

fn open_store() -> Result<Store> {
    Store::open(&store::default_path()?)
}

/// The apps to read. Before the user has chosen, `setup` runs when there is a terminal to ask
/// in; otherwise the known chat apps are read and a hint is printed.
fn apps_to_read(store: &mut Store, detected: &[DetectedApp]) -> Result<Vec<String>> {
    if let Some(apps) = store.chosen_apps()? {
        return Ok(apps);
    }
    if std::io::stdin().is_terminal() && !detected.is_empty() {
        choice::setup(
            store,
            detected,
            &mut std::io::stdin().lock(),
            &mut std::io::stdout(),
        )?;
        if let Some(apps) = store.chosen_apps()? {
            return Ok(apps);
        }
    }
    eprintln!("note: no apps chosen yet; reading known chat apps. Run `pingtask setup` to choose.");
    Ok(default_choice(detected))
}

fn save(store: &mut Store, items: &[Notification]) -> Result<()> {
    let c = store.collect(items)?;
    println!(
        "collected: {} new of {} notifications, {} duplicates kept once ({} stored)",
        c.added,
        items.len(),
        c.duplicates,
        store.message_count()?
    );
    Ok(())
}

fn names_hint(store: &Store) -> Result<()> {
    if store.user_names()?.is_empty() {
        eprintln!(
            "note: your names are not set, so only direct messages and @you count as yours. Run `pingtask setup`."
        );
    }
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
    if r.tasks_updated > 0 {
        println!(
            "updated: {} existing tasks got follow-up messages",
            r.tasks_updated
        );
    }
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
            sanitize(&t.app_name),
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
    // Commands that read the OS list its apps before opening the store, so a missing
    // permission fails without creating or touching the store.
    match cli.command {
        Command::Collect => {
            let src = MacosSource::from_env()?;
            let detected = src.apps()?;
            let mut store = open_store()?;
            let apps = apps_to_read(&mut store, &detected)?;
            save(&mut store, &src.read(&apps)?)
        }
        Command::Analyze {
            provider,
            retry_failed,
        } => {
            let mut store = open_store()?;
            if retry_failed {
                println!("retrying {} messages", store.reset_failures()?);
            }
            names_hint(&store)?;
            finish(analyze(&mut store, &provider)?)
        }
        Command::Run { provider } => {
            let src = MacosSource::from_env()?;
            let detected = src.apps()?;
            let mut store = open_store()?;
            let apps = apps_to_read(&mut store, &detected)?;
            save(&mut store, &src.read(&apps)?)?;
            names_hint(&store)?;
            finish(analyze(&mut store, &provider)?)
        }
        Command::Watch { provider, interval } => {
            let src = MacosSource::from_env()?;
            let mut store = open_store()?;
            // An unreadable OS store at start (permission not granted yet) does not end the
            // watch: each cycle retries, and collected messages are still analyzed.
            match src.apps() {
                Ok(detected) => {
                    apps_to_read(&mut store, &detected)?;
                }
                Err(e) => eprintln!("collect failed: {e:#}"),
            }
            names_hint(&store)?;
            loop {
                // A failed collect (permission revoked, OS DB busy) still lets already
                // collected messages be analyzed; a failed cycle never ends the watch.
                // The choice is re-read each cycle, so `apps --on/--off` applies without a
                // restart.
                let apps = match store.chosen_apps() {
                    Ok(Some(apps)) => Ok(apps),
                    Ok(None) => src.apps().map(|d| default_choice(&d)),
                    Err(e) => Err(e),
                };
                if let Err(e) = apps
                    .and_then(|apps| src.read(&apps))
                    .and_then(|items| save(&mut store, &items))
                {
                    eprintln!("collect failed: {e:#}");
                }
                if let Err(e) = analyze(&mut store, &provider) {
                    eprintln!("analyze failed: {e:#}");
                }
                std::thread::sleep(Duration::from_secs(interval));
            }
        }
        Command::Reset { since } => {
            let cut = start_of_day(&since)?;
            let r = open_store()?.reset_since(cut)?;
            println!(
                "reset to {since}: {} tasks and {} older messages deleted, {} messages to analyze",
                r.tasks_deleted, r.messages_deleted, r.to_analyze
            );
            Ok(())
        }
        Command::Tasks { json } => print_tasks(&open_store()?, json),
        Command::Setup => {
            let detected = MacosSource::from_env()?.apps()?;
            choice::setup(
                &mut open_store()?,
                &detected,
                &mut std::io::stdin().lock(),
                &mut std::io::stdout(),
            )
        }
        Command::Apps { on, off } => {
            let detected = MacosSource::from_env()?.apps()?;
            choice::apps(
                &mut open_store()?,
                &detected,
                &on,
                &off,
                &mut std::io::stdout(),
            )
        }
    }
}
