# Changelog

All notable changes to Pingtask. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and the project uses [Semantic Versioning](https://semver.org/).

## [0.1.0] - 2026-12-03

First public release.

### Upgrading from the private "Task Tracker" builds
- The CLI is now `pingtask` (was `task-tracker`); update scripts or launchd jobs that call it.
- The app is now `Pingtask.app` with a new bundle id: grant it Full Disk Access again and remove the
  old "Task Tracker" app and its entry. Your tasks are kept (same store).

### Added
- Read chat notifications from the macOS notification store (read-only), for the apps you choose.
- AI task extraction with the Claude Code CLI (default) or the Codex CLI: relevance judged from the
  whole conversation, one task per job with its steps, due dates and priority, follow-ups attached
  to the task they belong to.
- Desktop app (Tauri): kanban board with drag and drop, source messages next to every task, app
  filters, Ignore with Undo and an Ignored list, Sources page, first-open app picker.
- CLI: `setup`, `apps`, `collect`, `analyze`, `run`, `watch`, `tasks [--json]`, `reset --since`.
- Duplicate notifications (same message from the app and the browser) kept once.

[0.1.0]: https://github.com/nnguyenquangg/pingtask/releases/tag/v0.1.0
