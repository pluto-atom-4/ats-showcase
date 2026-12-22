# ADR 0001: History plugin seam

Status: Accepted (Gate 1 approved). Tracking issue #1486; related #1465, #1485.

## Context

ats-tui keeps one `PromptHistory` ([history.rs](../../ats-tui/src/history.rs)). Its path is hardcoded at `ats-tui/src/main.rs:166` as `root.join("ats-tui.history")`. There is no seam for alternative stores, so tests and future backends must touch the concrete type.

## Decision

- Add `trait HistoryStore: Send` with `latest`, `newest`, `recent`, `add`.
- Rename `PromptHistory` to `JsonlHistory`. `MemoryHistory` is the in-memory store.
- `build_history(&HistoryConfig, &Path) -> (Box<dyn HistoryStore>, Option<String>)` is the single factory. The second element is the optional load warning.
- No `history.plugin` config key and no runtime loader. The factory `match` is the later extension point.
- JSON Lines format and default `ats-tui.history` path are unchanged. No migration.
- `history.path` is relative to the project root. Absolute paths are accepted. Empty paths and `..` components are rejected at config load.
- The picker uses a plain case-insensitive substring match, not the matcher.
- The app field stays `prompt_history`, distinct from the word list `App.history`.

## Consequences

- Callers depend on the trait, so a new backend is one new type plus one `match` arm.
- The rename touches `history.rs` and its call sites in `main.rs` and `app.rs`.
- Existing `ats-tui.history` files load without change.
- Path validation moves into config load, so bad paths fail before the TUI starts.

## Non-goals

- Runtime plugin loader (dynamic libraries, manifests, discovery).
- Scoring or highlight changes in the picker.
- Workspace split of the crate.

## Links

- Issue #1486: this ADR.
- #1465 and #1485: related history work.
- Source: [history.rs](../../ats-tui/src/history.rs), `ats-tui/src/main.rs:166`.
