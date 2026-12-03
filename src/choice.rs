//! Which apps are read, and who the user is: `setup` and `apps`.

use std::io::{BufRead, Write};

use anyhow::{Result, anyhow, bail};

use crate::sanitize;
use crate::source::{CHAT_APPS, DetectedApp, app_name, default_choice, display_name};
use crate::store::Store;

/// The saved choice, or the known chat apps among `detected` when none is saved.
pub fn current(store: &Store, detected: &[DetectedApp]) -> Result<Vec<String>> {
    Ok(store
        .chosen_apps()?
        .unwrap_or_else(|| default_choice(detected)))
}

/// Detected apps, known chat apps first, each with whether it is read now.
pub fn app_rows(detected: &[DetectedApp], chosen: &[String]) -> Vec<(DetectedApp, bool)> {
    let mut rows: Vec<(DetectedApp, bool)> = detected
        .iter()
        .map(|a| (a.clone(), chosen.contains(&a.app_id)))
        .collect();
    rows.sort_by_key(|(a, _)| (app_name(&a.app_id).is_none(), -a.notifications));
    rows
}

pub fn print_apps(out: &mut dyn Write, rows: &[(DetectedApp, bool)]) -> Result<()> {
    for (i, (a, on)) in rows.iter().enumerate() {
        writeln!(
            out,
            "{:>3}. [{}] {:<22} {:<40} {:>6} notifications",
            i + 1,
            if *on { "x" } else { " " },
            display_name(&a.app_id),
            sanitize(&a.app_id),
            a.notifications
        )?;
    }
    Ok(())
}

/// Parses "1 3 5" / "1,3,5" into row indexes; None on anything else or on no numbers.
pub fn parse_picks(input: &str, len: usize) -> Option<Vec<usize>> {
    let picks: Option<Vec<usize>> = input
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<usize>()
                .ok()
                .filter(|n| (1..=len).contains(n))
                .map(|n| n - 1)
        })
        .collect();
    picks.filter(|p| !p.is_empty()).map(|mut p| {
        let mut seen = Vec::new();
        p.retain(|i| {
            let new = !seen.contains(i);
            seen.push(*i);
            new
        });
        p
    })
}

/// Every app id `arg` names: a bundle id, or a name as listed ("Teams" names both Teams apps).
/// Known chat apps can be named before they ever notified.
pub fn resolve(arg: &str, detected: &[DetectedApp], chosen: &[String]) -> Result<Vec<String>> {
    let mut ids: Vec<String> = Vec::new();
    let candidates = detected
        .iter()
        .map(|a| a.app_id.as_str())
        .chain(chosen.iter().map(String::as_str))
        .chain(CHAT_APPS.iter().map(|(id, _)| *id));
    for id in candidates {
        let hit = id == arg || display_name(id).eq_ignore_ascii_case(arg.trim());
        if hit && !ids.iter().any(|x| x == id) {
            ids.push(id.to_string());
        }
    }
    if ids.is_empty() {
        bail!("no app {arg:?}: use a name or bundle id from `task-tracker apps`");
    }
    Ok(ids)
}

/// The choice after turning `on` on and `off` off. Refuses to leave nothing to read.
pub fn apply(mut chosen: Vec<String>, on: &[String], off: &[String]) -> Result<Vec<String>> {
    chosen.retain(|id| !off.contains(id));
    for id in on {
        if !chosen.contains(id) {
            chosen.push(id.clone());
        }
    }
    if chosen.is_empty() {
        bail!("that would leave no app to read; keep at least one on");
    }
    Ok(chosen)
}

/// Apps outside the known chat apps may show private non-chat text (passwords, mail); the
/// user picks them on purpose, so they are named once.
fn warn_non_chat(out: &mut dyn Write, ids: &[String]) -> Result<()> {
    let others: Vec<String> = ids
        .iter()
        .filter(|id| app_name(id).is_none())
        .map(|id| display_name(id))
        .collect();
    if !others.is_empty() {
        writeln!(
            out,
            "note: {} {} not a chat app; its notifications will be sent to the AI too.",
            others.join(", "),
            if others.len() == 1 { "is" } else { "are" }
        )?;
    }
    Ok(())
}

/// Reads one answer. End of input (Ctrl-D, closed pipe) cancels: nothing half-chosen is saved.
fn ask(input: &mut dyn BufRead, out: &mut dyn Write, prompt: &str) -> Result<String> {
    write!(out, "{prompt}")?;
    out.flush()?;
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        writeln!(out)?;
        return Err(anyhow!("setup cancelled; nothing was changed"));
    }
    Ok(line.trim().to_string())
}

/// Asks which apps to read and the user's names, then saves both.
pub fn setup(
    store: &mut Store,
    detected: &[DetectedApp],
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<()> {
    if detected.is_empty() {
        bail!("no app has shown a notification on this Mac yet; run setup again once one has");
    }
    let now = current(store, detected)?;
    let rows = app_rows(detected, &now);
    writeln!(out, "Apps with notifications on this Mac ([x] = read):")?;
    print_apps(out, &rows)?;
    // Enter keeps the whole current choice, including chat apps turned on before they
    // ever notified (not in the list).
    let kept = now;
    let chosen: Vec<String> = loop {
        let answer = ask(
            input,
            out,
            "Numbers of the apps to read, e.g. 1 3 (Enter keeps the [x] ones): ",
        )?;
        if answer.is_empty() && !kept.is_empty() {
            break kept;
        }
        match parse_picks(&answer, rows.len()) {
            Some(picks) => {
                break picks
                    .into_iter()
                    .map(|i| rows[i].0.app_id.clone())
                    .collect();
            }
            None => writeln!(out, "Pick at least one number from the list.")?,
        }
    };

    let names = store.user_names()?;
    let now = if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    };
    let answer = ask(
        input,
        out,
        &format!(
            "Your names and handles as people write them, comma-separated \
             (now: {now}; Enter keeps, - clears): "
        ),
    )?;

    store.set_chosen_apps(&chosen)?;
    writeln!(out, "reading {} apps", chosen.len())?;
    warn_non_chat(out, &chosen)?;
    match answer.as_str() {
        "" => {}
        "-" => store.set_user_names(&[])?,
        list => {
            let names: Vec<String> = list.split(',').map(str::to_string).collect();
            store.set_user_names(&names)?;
        }
    }
    Ok(())
}

/// `apps`: shows the choice; with `on` / `off` changes it first.
pub fn apps(
    store: &mut Store,
    detected: &[DetectedApp],
    on: &[String],
    off: &[String],
    out: &mut dyn Write,
) -> Result<()> {
    let saved = store.chosen_apps()?;
    let mut chosen = saved.clone().unwrap_or_else(|| default_choice(detected));
    if !on.is_empty() || !off.is_empty() {
        let mut on_ids = Vec::new();
        for a in on {
            on_ids.extend(resolve(a, detected, &chosen)?);
        }
        let mut off_ids = Vec::new();
        for a in off {
            off_ids.extend(resolve(a, detected, &chosen)?);
        }
        chosen = apply(chosen, &on_ids, &off_ids)?;
        store.set_chosen_apps(&chosen)?;
        for id in &on_ids {
            writeln!(out, "on:  {}", sanitize(id))?;
        }
        for id in &off_ids {
            writeln!(out, "off: {}", sanitize(id))?;
        }
        warn_non_chat(out, &on_ids)?;
    } else if saved.is_none() {
        writeln!(
            out,
            "(not chosen yet: [x] marks the known chat apps read by default; `task-tracker setup` to choose)"
        )?;
    }
    print_apps(out, &app_rows(detected, &chosen))?;
    let missing: Vec<&String> = chosen
        .iter()
        .filter(|id| !detected.iter().any(|a| &a.app_id == *id))
        .collect();
    for id in missing {
        writeln!(
            out,
            "      [x] {} {} (no notifications yet)",
            display_name(id),
            sanitize(id)
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str, n: i64) -> DetectedApp {
        DetectedApp {
            app_id: id.into(),
            notifications: n,
        }
    }

    fn detected() -> Vec<DetectedApp> {
        vec![
            app("com.apple.passwords", 50),
            app("com.tinyspeck.slackmacgap", 39),
            app("com.microsoft.teams2", 14),
            app("com.microsoft.teams", 2),
        ]
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let s = Store::open(&dir.path().join("s.db")).unwrap();
        (dir, s)
    }

    fn run_setup(s: &mut Store, answers: &str) -> (Result<()>, String) {
        let mut out = Vec::new();
        let r = setup(s, &detected(), &mut answers.as_bytes(), &mut out);
        (r, String::from_utf8(out).unwrap())
    }

    #[test]
    fn chat_apps_are_listed_first_and_on_by_default() {
        let d = detected();
        let rows = app_rows(&d, &default_choice(&d));
        let ids: Vec<(&str, bool)> = rows
            .iter()
            .map(|(a, on)| (a.app_id.as_str(), *on))
            .collect();
        assert_eq!(
            ids,
            vec![
                ("com.tinyspeck.slackmacgap", true),
                ("com.microsoft.teams2", true),
                ("com.microsoft.teams", true),
                ("com.apple.passwords", false),
            ]
        );
    }

    #[test]
    fn picks_are_numbers_from_the_list() {
        assert_eq!(parse_picks("1 3", 4), Some(vec![0, 2]));
        assert_eq!(parse_picks("2,4", 4), Some(vec![1, 3]));
        assert_eq!(parse_picks("5", 4), None);
        assert_eq!(parse_picks("0", 4), None);
        assert_eq!(parse_picks("slack", 4), None);
        assert_eq!(parse_picks(" , ", 4), None);
        assert_eq!(parse_picks("1 1 2", 4), Some(vec![0, 1]));
    }

    #[test]
    fn setup_saves_picked_apps_and_names() {
        let (_d, mut s) = store();
        let (r, out) = run_setup(&mut s, "1 4\nQuang, @quangn\n");
        r.unwrap();
        assert_eq!(
            s.chosen_apps().unwrap(),
            Some(vec![
                "com.tinyspeck.slackmacgap".to_string(),
                "com.apple.passwords".to_string()
            ])
        );
        assert_eq!(s.user_names().unwrap(), vec!["Quang", "@quangn"]);
        assert!(out.contains("passwords is not a chat app"), "{out}");
    }

    #[test]
    fn setup_enter_keeps_and_dash_clears() {
        let (_d, mut s) = store();
        run_setup(&mut s, "\nQuang\n").0.unwrap();
        assert_eq!(s.chosen_apps().unwrap().unwrap().len(), 3);
        run_setup(&mut s, "\n-\n").0.unwrap();
        assert!(s.user_names().unwrap().is_empty());
    }

    #[test]
    fn setup_asks_again_until_something_is_picked() {
        let (_d, mut s) = store();
        let (r, out) = run_setup(&mut s, ",\n9\n2\n\n");
        r.unwrap();
        assert_eq!(out.matches("Pick at least one number").count(), 2);
        assert_eq!(
            s.chosen_apps().unwrap(),
            Some(vec!["com.microsoft.teams2".to_string()])
        );
    }

    #[test]
    fn setup_enter_keeps_apps_that_never_notified() {
        let (_d, mut s) = store();
        s.set_chosen_apps(&["com.vng.zalo".into()]).unwrap();
        run_setup(&mut s, "\n\n").0.unwrap();
        assert_eq!(
            s.chosen_apps().unwrap(),
            Some(vec!["com.vng.zalo".to_string()])
        );
    }

    #[test]
    fn setup_cancelled_by_end_of_input_saves_nothing() {
        let (_d, mut s) = store();
        let (r, _) = run_setup(&mut s, "1\n");
        assert!(format!("{:#}", r.unwrap_err()).contains("cancelled"));
        assert_eq!(s.chosen_apps().unwrap(), None);
    }

    #[test]
    fn setup_with_no_detected_app_saves_nothing() {
        let (_d, mut s) = store();
        let mut out = Vec::new();
        let r = setup(&mut s, &[], &mut "\n\n".as_bytes(), &mut out);
        assert!(r.is_err());
        assert_eq!(s.chosen_apps().unwrap(), None);
    }

    #[test]
    fn names_resolve_to_every_matching_app() {
        let d = detected();
        assert_eq!(
            resolve("teams", &d, &[]).unwrap(),
            vec!["com.microsoft.teams2", "com.microsoft.teams"]
        );
        // a known chat app that never notified can still be named
        assert_eq!(resolve("Zalo", &d, &[]).unwrap(), vec!["com.vng.zalo"]);
        assert!(resolve("Mail", &d, &[]).is_err());
    }

    #[test]
    fn apps_on_off_changes_the_choice_but_never_to_nothing() {
        let (_d, mut s) = store();
        let mut out = Vec::new();
        apps(&mut s, &detected(), &[], &["Teams".into()], &mut out).unwrap();
        assert_eq!(
            s.chosen_apps().unwrap(),
            Some(vec!["com.tinyspeck.slackmacgap".to_string()])
        );
        let err = apps(&mut s, &detected(), &[], &["slack".into()], &mut out).unwrap_err();
        assert!(err.to_string().contains("at least one"));
        apps(&mut s, &detected(), &["passwords".into()], &[], &mut out).unwrap();
        assert_eq!(s.chosen_apps().unwrap().unwrap().len(), 2);
        assert!(String::from_utf8(out).unwrap().contains("not a chat app"));
    }
}
