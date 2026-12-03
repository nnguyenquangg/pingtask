# Contributing to Pingtask

Thanks for helping. Bug reports, ideas and pull requests are all welcome.

## The one rule

**Never commit real messages.** Notification text is other people's private data. Tests, fixtures,
screenshots and issue reports use made-up names and text only. If you paste a log into an issue,
remove message bodies first.

## Layout

| Path | What lives there |
|---|---|
| `src/source/` | Notification sources (macOS `usernoted` today; other OSes go behind the same trait) |
| `src/store.rs` | The local SQLite store: messages, tasks, settings |
| `src/analyzer/` | AI providers (`claude`, `codex`) behind one trait, the prompt and the JSON schema |
| `src/board.rs` | What the desktop app shows and changes |
| `src/main.rs` | The `pingtask` CLI |
| `desktop/` | The Tauri shell and the UI (`desktop/ui`: plain HTML/CSS/JS, no bundler) |
| `examples/ui_bridge.rs` | Dev-only HTTP bridge to test the UI in a browser |

## Before you open a pull request

Run what CI runs:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- Add a test for a bug fix (it should fail without the fix) or for new behaviour.
- Tests use fixture notification databases and a fake AI provider; they never call a real AI or
  read your notifications.
- Keep a pull request to one change. Describe what a user will notice.
- UI changes: include a screenshot made with fixture data
  (`TT_DB=<temp store> TT_NOTIF_DB=<fixture db>`).

## Security-sensitive areas

Message text reaches an AI CLI and the UI, so treat it as hostile input:

- the AI CLI keeps every tool disabled and runs in an empty temporary directory;
- the model's answer is validated against the schema and treated as data;
- the UI inserts text with `textContent`, never as HTML.

Changes to these paths get extra review. To report a vulnerability, see [SECURITY.md](SECURITY.md).

## License

By contributing you agree that your contributions are licensed under the [MIT License](LICENSE).
