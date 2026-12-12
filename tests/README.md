# Test Layout

Tests mirror `src/` at depth 1: `src/<pkg>/` is covered by `tests/<pkg>/`.
Mapping is manual; no automated check enforces it.

| Test dir | Code covered | Notes |
|---|---|---|
| `tests/assessment` | `src/assessment/` | |
| `tests/browser` | `src/browser/` | |
| `tests/cli` | `src/cli.py` | Single module, not a package |
| `tests/config` | `src/config/` | |
| `tests/formatter` | `src/formatters/` | Planned rename to `tests/formatters` (#1329) |
| `tests/id_generation` | `src/id_generation/` | |
| `tests/integrity` | `src/integrity/` | |
| `tests/llm` | `src/llm/` | |
| `tests/models` | `src/models/` | |
| `tests/parsers` | `src/parsers/` | |
| `tests/poc` | `src/poc/` | |
| `tests/preprocessing` | `src/preprocessing/` | |
| `tests/scripts` | `scripts/` | Operational tooling outside `src/` |
| `tests/storage` | `src/storage/` | |
| `tests/tokenization` | `src/tokenization/` | |
| `tests/tui` | `src/tui/` | |
| `tests/verification` | `src/verification/` | |
| (none) | `src/nlp/`, `src/setup/` | No dedicated test dir yet |

Top-level `tests/` files (`conftest.py`, `perf_utils.py`, `test_env_loading.py`,
`test_pre_commit_no_main_hook.py`) are shared fixtures and cross-cutting tests.
