# ADR 0001: History plugin seam

Status: Accepted (Gate 1 approved). Tracking issue #1486; related #1465, #1485.

## Context

ats-tui keeps one `PromptHistory` ([history.rs](../../ats-tui/src/history.rs)). `main.rs` hardcodes `root.join("ats-tui.history")` via `PromptHistory::load`. There is no seam for alternative stores, so tests and future backends must touch the concrete type.

## Decision

Planned for #1486 implementation (#1487/#1488); not yet in code.

- Add `trait HistoryStore: Send` with `latest`, `newest`, `recent`, `add`.
- Rename `PromptHistory` to `JsonlHistory`. `MemoryHistory` is the in-memory store.
- `build_history(&HistoryConfig, &Path) -> (Box<dyn HistoryStore>, Option<String>)` is the single factory. The second element is the optional load warning.
- No runtime loader. The factory `match` is the later extension point.
- JSON Lines format and default `ats-tui.history` path are unchanged. No migration.
- Planned `history.path` key is relative to the project root. Absolute paths are accepted. Empty paths and `..` components are rejected at config load.
- The picker uses a plain case-insensitive substring match, not the matcher.
- The app field stays `prompt_history`, distinct from the word list `App.history`.

## Consequences

- Callers depend on the trait, so a new backend is one new type plus one `match` arm.
- Planned: the rename touches `history.rs` and its call sites in `main.rs` and `app.rs`.
- Existing `ats-tui.history` files load without change.
- Planned: path validation moves into config load, so bad paths fail before the TUI starts.

## Non-goals

- Runtime plugin loader (dynamic libraries, manifests, discovery).
- `history.plugin` config key.
- Scoring or highlight changes in the picker.
- Workspace split of the crate.

## Links

- #1465 and #1485: related history work.
- Source: [history.rs](../../ats-tui/src/history.rs), `main.rs` (`PromptHistory::load`).
