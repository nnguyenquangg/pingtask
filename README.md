<div align="center">

<img src="docs/images/icon.png" width="112" alt="Pingtask icon">

# Pingtask

**Every ping becomes a task.**

Pingtask reads the chat notifications on your Mac (Slack, Teams, Discord, Google Chat and more),
asks the AI CLI you already use which ones need *you*, and keeps them on a clean task board.

[![CI](https://github.com/nnguyenquangg/pingtask/actions/workflows/ci.yml/badge.svg)](https://github.com/nnguyenquangg/pingtask/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-orange.svg)](LICENSE)
![macOS 13+](https://img.shields.io/badge/macOS-13%2B-black?logo=apple)
![Rust](https://img.shields.io/badge/built%20with-Rust%20%2B%20Tauri-b7410e?logo=rust)

[Download](https://github.com/nnguyenquangg/pingtask/releases/latest) ·
[Quick start](#quick-start) ·
[How it works](#how-it-works) ·
[Privacy](#privacy-and-security)

<img src="docs/images/board.png" alt="Pingtask board: tasks extracted from Slack, Teams and Discord notifications, with the source messages next to each task">

</div>

## Why

You follow a dozen channels in five apps. Someone asks you for a review in a thread, a manager
wants a deck by Friday in a DM, an alert pings you in `#incidents`, and by the afternoon one of
them is gone under a hundred other messages.

Pingtask does not need a bot, an API token or an admin to install anything. Every chat app
already shows a notification on your Mac, and macOS keeps them. Pingtask reads that store, groups
messages by conversation, and lets an AI decide what is actually a task for you.

## Features

- **Works with every chat app that notifies.** Slack, Microsoft Teams, Discord, Google Chat,
  WhatsApp, Telegram, Zalo… If it shows a macOS notification, Pingtask can read it. You pick the apps.
- **Only what concerns you.** A message becomes a task when it is a DM to you, names you or
  @-mentions you. Group chatter, and requests to someone else, are skipped. Relevance is judged
  against the whole conversation, not one message at a time.
- **One job, one task.** "Review PR #214" followed by "also add a test for the 429 case" is one
  task with two steps, not two tasks. Follow-ups join the task they belong to.
- **Due dates and priority**, read from the messages ("by Friday", "today", "prod alert").
- **Every task keeps its sources.** The original messages sit next to the task, so you can check
  what the AI read.
- **A real desktop app.** Kanban board (drag cards between columns), app filters, Ignore with
  Undo, and a Sources page. Native and small (Tauri, ~13 MB).
- **A scriptable CLI.** `pingtask watch` runs in the background; `pingtask tasks --json` feeds
  your own tools.
- **Bring your own AI.** Uses the [Claude Code](https://docs.anthropic.com/en/docs/claude-code)
  CLI (`claude`) by default, or the [Codex](https://github.com/openai/codex) CLI. No API keys in
  Pingtask: it uses the account your CLI is already logged in to.

<div align="center">
<img src="docs/images/connect.png" width="720" alt="First open: choose which apps Pingtask reads and tell it your names">
<br><sub>On first open you choose which apps to read and the names people use for you.</sub>
</div>

## Quick start

### Requirements

- macOS 13 Ventura or later (the release build is for Apple Silicon; build from source for Intel).
- [Claude Code](https://docs.anthropic.com/en/docs/claude-code) installed and logged in
  (`claude` on your `PATH`), or the [Codex CLI](https://github.com/openai/codex).

### Install the app

1. Download `Pingtask_<version>_aarch64.dmg` from the
   [latest release](https://github.com/nnguyenquangg/pingtask/releases/latest) and drag
   **Pingtask** into **Applications**.
2. The build is ad-hoc signed, not notarized. The first time, right-click **Pingtask** → **Open**,
   or run:
   ```sh
   xattr -dr com.apple.quarantine /Applications/Pingtask.app
   ```
3. Give it **Full Disk Access** so it can read the notification store: *System Settings → Privacy &
   Security → Full Disk Access → +* → `/Applications/Pingtask.app`. Pingtask only ever opens that
   database read-only. Builds are ad-hoc signed, so after an update macOS may ask for this again.
4. Open Pingtask, turn on the chat apps you use, type your names and handles, then press
   **Collect now** and **Analyze**.

### Or use the CLI

```sh
git clone https://github.com/nnguyenquangg/pingtask && cd pingtask
cargo install --path .        # installs the `pingtask` binary

pingtask setup                # choose apps, tell the AI your names
pingtask run                  # collect notifications, then extract tasks
pingtask tasks                # list open tasks
pingtask watch --interval 300 # keep going every 5 minutes
```

The terminal you run it from needs Full Disk Access too.

## How it works

```mermaid
flowchart LR
  A["Chat apps<br/>Slack · Teams · Discord …"] -- notifications --> B[("macOS notification store<br/>read-only")]
  B -- collect --> C[("Pingtask store<br/>SQLite, on your Mac")]
  C -- "new messages + the conversation so far" --> D["claude -p / codex exec<br/>no tools · JSON schema"]
  D -- tasks --> C
  C --> E["Board app"]
  C --> F["CLI · JSON"]
```

1. **Collect.** New notifications from the apps you chose are copied into a local SQLite store.
   The same message arriving from the app and the browser is kept once.
2. **Group.** Messages are grouped by conversation (the app's thread id, or sender and channel).
3. **Analyze.** For each conversation with new messages, Pingtask sends the new messages, the
   earlier ones as context, and your open tasks to the AI CLI with a strict JSON schema. The model
   answers with tasks (title, steps, due date, priority, source messages) or attaches the messages
   to a task that already exists.
4. **Show.** The board and the CLI read the store. Statuses are yours to change.

## Privacy and security

Pingtask was written to read other people's messages safely. In short:

- **What it reads:** only notifications of the apps you turned on, from
  `~/Library/Group Containers/group.com.apple.usernoted/db2/db`, opened read-only. A conversation
  you muted shows no notification, so Pingtask does not see it either.
- **Where data goes:** your store stays on your Mac
  (`~/Library/Application Support/task-tracker/store.db`). The text of the messages being
  analyzed is sent to the AI CLI you chose, and by it to that provider (Anthropic or OpenAI), under
  your own account and its data policy. Nothing else leaves your machine. Pingtask has no server,
  no telemetry and never replies or sends anything to the chat apps.
- **Prompt injection:** message text is untrusted input. Claude Code runs with every tool disabled
  and Codex in a read-only sandbox with shell and web off, both in an empty temporary directory,
  and the model must answer in a fixed JSON schema. Its output is treated as
  data, validated, and shown as plain text (never as HTML).
- **Apps that are not chat apps** (password managers, mail, banking) are off by default, and
  Pingtask warns before you turn one on.

Found a security issue? Please see [SECURITY.md](SECURITY.md).

## CLI reference

| Command | What it does |
|---|---|
| `pingtask setup` | Choose the apps to read and the names the AI should treat as you |
| `pingtask apps [--on APP] [--off APP]` | List apps with notifications; turn reading on or off |
| `pingtask collect` | Copy new notifications into the store |
| `pingtask analyze [--provider claude\|codex] [--retry-failed]` | Turn new messages into tasks |
| `pingtask run [--provider …]` | `collect`, then `analyze` |
| `pingtask watch [--interval SECS]` | `run` every N seconds (default 300) |
| `pingtask tasks [--json]` | List open tasks, newest first |
| `pingtask reset --since today\|YYYY-MM-DD` | Start over from a day: delete tasks and older messages, analyze the rest again, never collect older notifications |

### Environment

| Variable | Default | Purpose |
|---|---|---|
| `TT_CLAUDE_MODEL` / `TT_CODEX_MODEL` | CLI default | Model to ask, e.g. `haiku` or `sonnet` |
| `TT_CLAUDE_BIN` / `TT_CODEX_BIN` | `claude` / `codex` | Path to the AI CLI |
| `TT_DB` | `~/Library/Application Support/task-tracker/store.db` | Pingtask's store |
| `TT_NOTIF_DB` | the macOS notification database | Read another notification DB (tests, demos) |

## Build from source

```sh
cargo test --workspace                 # unit and integration tests (fixture data only)
cargo build --release                  # CLI: target/release/pingtask

cargo install tauri-cli --version "^2"
cd desktop && cargo tauri build        # app + dmg in target/release/bundle/
```

The desktop UI is plain HTML, CSS and JavaScript in [`desktop/ui`](desktop/ui) (no bundler).
`TT_DB=/tmp/demo.db cargo run --example ui_bridge -- 8765` serves it with the real backend on
`127.0.0.1:8765` for browser testing (dev only; point `TT_DB` at a test store).

## Roadmap

- Windows and Linux notification sources (the source is already a trait)
- Signed and notarized builds, Homebrew cask
- Menu-bar mode with a badge for new tasks
- Codex as a provider in the desktop app (CLI only today)

Ideas and bug reports are welcome in [issues](https://github.com/nnguyenquangg/pingtask/issues).

## Contributing

Pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first: it explains the
layout, the checks CI runs, and the one rule that matters most here, never commit real messages.

## License

[MIT](LICENSE) © nnguyenquangg. The bundled Geist fonts are under the
[SIL Open Font License](desktop/ui/fonts/OFL-Geist.txt).
