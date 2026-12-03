use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use anyhow::Result;
use clap::{Parser, Subcommand};

use task_tracker::analyzer::{self, provider_by_name};
use task_tracker::source::{
    DetectedApp, Notification, Source, app_name, default_choice, display_name, macos::MacosSource,
};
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

fn open_store() -> Result<Store> {
    Store::open(&store::default_path()?)
}

fn source() -> Result<MacosSource> {
    MacosSource::from_env()
}

/// The apps to read. Before the user has chosen, `setup` runs when there is a terminal to ask
/// in; otherwise the known chat apps are read and a hint is printed.
fn chosen_apps(store: &mut Store, src: &MacosSource) -> Result<Vec<String>> {
    if let Some(apps) = store.chosen_apps()? {
        return Ok(apps);
    }
    if std::io::stdin().is_terminal() {
        setup(store, src)?;
        if let Some(apps) = store.chosen_apps()? {
            return Ok(apps);
        }
    }
    eprintln!(
        "note: no apps chosen yet; reading known chat apps. Run `task-tracker setup` to choose."
    );
    Ok(default_choice(&src.apps()?))
}

fn read_os(src: &MacosSource, apps: &[String]) -> Result<Vec<Notification>> {
    src.read(apps)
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

fn ask(prompt: &str) -> Result<String> {
    print!("{prompt}");
    std::io::stdout().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

/// Detected apps, known chat apps first, each with whether it is read now.
fn app_rows(detected: &[DetectedApp], chosen: &[String]) -> Vec<(DetectedApp, bool)> {
    let mut rows: Vec<(DetectedApp, bool)> = detected
        .iter()
        .map(|a| (a.clone(), chosen.contains(&a.app_id)))
        .collect();
    rows.sort_by_key(|(a, _)| (app_name(&a.app_id).is_none(), -a.notifications));
    rows
}

fn print_apps(rows: &[(DetectedApp, bool)]) {
    for (i, (a, on)) in rows.iter().enumerate() {
        println!(
            "{:>3}. [{}] {:<22} {:<40} {:>6} notifications",
            i + 1,
            if *on { "x" } else { " " },
            sanitize(&display_name(&a.app_id)),
            sanitize(&a.app_id),
            a.notifications
        );
    }
}

/// Parses "1 3 5" / "1,3,5" into row indexes; None on anything else.
fn parse_picks(input: &str, len: usize) -> Option<Vec<usize>> {
    input
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<usize>()
                .ok()
                .filter(|n| (1..=len).contains(n))
                .map(|n| n - 1)
        })
        .collect()
}

fn setup(store: &mut Store, src: &MacosSource) -> Result<()> {
    let detected = src.apps()?;
    let current = match store.chosen_apps()? {
        Some(c) => c,
        None => default_choice(&detected),
    };
    let rows = app_rows(&detected, &current);
    println!("Apps with notifications on this Mac ([x] = read):");
    print_apps(&rows);
    let chosen: Vec<String> = loop {
        let input = ask("Numbers of the apps to read (Enter keeps the [x] ones): ")?;
        if input.is_empty() {
            break rows
                .iter()
                .filter(|(_, on)| *on)
                .map(|(a, _)| a.app_id.clone())
                .collect();
        }
        match parse_picks(&input, rows.len()) {
            Some(picks) => {
                break picks
                    .into_iter()
                    .map(|i| rows[i].0.app_id.clone())
                    .collect();
            }
            None => println!("Type numbers from the list, separated by spaces or commas."),
        }
    };
    store.set_chosen_apps(&chosen)?;
    println!("reading {} apps", chosen.len());

    let names = store.user_names()?;
    let shown = if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    };
    let input = ask(&format!(
        "Your names and handles as people write them, comma-separated (now: {shown}; Enter keeps): "
    ))?;
    if !input.is_empty() {
        let names: Vec<String> = input.split(',').map(|n| n.trim().to_string()).collect();
        store.set_user_names(&names)?;
    }
    Ok(())
}

fn apps_cmd(store: &mut Store, src: &MacosSource, on: &[String], off: &[String]) -> Result<()> {
    let detected = src.apps()?;
    let mut chosen = match store.chosen_apps()? {
        Some(c) => c,
        None => default_choice(&detected),
    };
    let resolve = |arg: &str| -> Result<String> {
        detected
            .iter()
            .map(|a| a.app_id.clone())
            .chain(chosen.iter().cloned())
            .find(|id| id == arg || display_name(id).eq_ignore_ascii_case(arg))
            .ok_or_else(|| anyhow::anyhow!("no app {arg:?} in the list (use the bundle id)"))
    };
    let (on_ids, off_ids): (Vec<String>, Vec<String>) = (
        on.iter().map(|a| resolve(a)).collect::<Result<_>>()?,
        off.iter().map(|a| resolve(a)).collect::<Result<_>>()?,
    );
    if !on_ids.is_empty() || !off_ids.is_empty() {
        chosen.retain(|id| !off_ids.contains(id));
        for id in on_ids {
            if !chosen.contains(&id) {
                chosen.push(id);
            }
        }
        store.set_chosen_apps(&chosen)?;
    } else if store.chosen_apps()?.is_none() {
        println!("(not chosen yet: [x] marks the known chat apps read by default)");
    }
    print_apps(&app_rows(&detected, &chosen));
    Ok(())
}

/// Returns false when the provider was unavailable and the run stopped early.
fn analyze(store: &mut Store, provider: &str) -> Result<bool> {
    let p = provider_by_name(provider)?;
    if store.user_names()?.is_empty() {
        eprintln!(
            "note: your names are not set, so only direct messages and @you count as yours. Run `task-tracker setup`."
        );
    }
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
        // The OS is read (`src.apps()`) before the store is opened, so a missing permission
        // fails without creating or touching the store.
        Command::Collect => {
            let src = source()?;
            src.apps()?;
            let mut store = open_store()?;
            let apps = chosen_apps(&mut store, &src)?;
            let items = read_os(&src, &apps)?;
            save(&mut store, &items)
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
            let src = source()?;
            src.apps()?;
            let mut store = open_store()?;
            let apps = chosen_apps(&mut store, &src)?;
            let items = read_os(&src, &apps)?;
            save(&mut store, &items)?;
            finish(analyze(&mut store, &provider)?)
        }
        Command::Watch { provider, interval } => {
            let src = source()?;
            src.apps()?;
            let mut store = open_store()?;
            chosen_apps(&mut store, &src)?;
            loop {
                // A failed collect (permission revoked, OS DB busy) still lets already
                // collected messages be analyzed; a failed cycle never ends the watch.
                // The choice is re-read each cycle, so `apps --on/--off` applies without a
                // restart.
                let cycle = || -> Result<Vec<Notification>> {
                    let apps = store.chosen_apps()?.unwrap_or_else(|| {
                        src.apps().map(|d| default_choice(&d)).unwrap_or_default()
                    });
                    read_os(&src, &apps)
                };
                if let Err(e) = cycle().and_then(|items| save(&mut store, &items)) {
                    eprintln!("collect failed: {e:#}");
                }
                if let Err(e) = analyze(&mut store, &provider) {
                    eprintln!("analyze failed: {e:#}");
                }
                std::thread::sleep(Duration::from_secs(interval));
            }
        }
        Command::Tasks { json } => print_tasks(&open_store()?, json),
        Command::Setup => {
            let src = source()?;
            src.apps()?;
            setup(&mut open_store()?, &src)
        }
        Command::Apps { on, off } => {
            let src = source()?;
            src.apps()?;
            apps_cmd(&mut open_store()?, &src, &on, &off)
        }
    }
}
