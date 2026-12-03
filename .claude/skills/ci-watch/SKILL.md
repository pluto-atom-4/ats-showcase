---
name: ci-watch
description: Poll the GitHub Actions checks of a pull request on a fixed schedule until they settle, then report GREEN, PENDING or RED for the PR head SHA
dependencies:
  - "gh (authenticated)"
  - "bash >= 4.0"
phases:
  - meta
cost_estimate: "$0.00 (gh calls only, no LLM tokens while waiting)"
execution: streaming
triggers:
  - "watch ci"
  - "wait for ci"
  - "monitor ci checks"
  - "is ci green"
allowed_tools:
  - Read
  - Bash(bash .claude/scripts/ci-watch.sh *)
  - Bash(gh pr checks *)
  - Bash(gh pr view *)
  - Bash(gh run view *)
---

# ci-watch

Wait for the CI checks of one PR to finish and report a verdict. Read-only: it never fixes, pushes or re-runs anything.

## Overview

`.claude/scripts/ci-watch.sh` polls `gh pr checks` and prints a final verdict. Pending is never reported as pass, and a result is judged only on the PR head SHA. Used by `gate-enforcer` in the build-review loop (Gate 2) and usable by hand.

Schedule: poll at once, then at 30, 90, 210, 330, 360, 390 and 420s, then every 60s, give up after 900s (15 min). Quality Assurance takes about 6 min, fast checks about 10s.

## Prerequisites

- `gh auth status` is logged in.
- The PR exists and its branch is pushed.

## Step-by-Step

1. Run the script. Foreground when the call may block for the full wait; background when the caller has other work, then read the output file when the completion notice arrives (the launcher notice fires at launch, not at completion).

   ```bash
   bash .claude/scripts/ci-watch.sh <PR> [--repo OWNER/REPO] [--sha <expected head SHA>] [--max-wait SECS]
   ```

   Pass `--sha` with the SHA the builder just pushed. If the PR head differs, the script stops with `VERDICT: STALE`.
2. Read the last stdout line:

   | Verdict | Exit | Meaning |
   |---------|------|---------|
   | `GREEN` | 0 | every check passes or is skipped on the head SHA |
   | `RED` | 1 | at least one check failed or was cancelled; returned at once, even if others still run |
   | `PENDING` | 2 | still running or no checks registered after `--max-wait` |
   | `ERROR` or `STALE` | 3 | `gh` failed 3 times in a row, or the head is not the expected SHA |

3. On `RED`, once the failed run has completed:

   ```bash
   gh run view <run-id> --log-failed | grep -v 'UNKNOWN STEP'
   ```

   Quote the failing step name and the `##[error]` lines, with files and lines. The run id is in the link of `gh pr checks <PR> --json name,bucket,link`.
4. On `PENDING`, report pending. Run the script again for another window; do not call it green.

## Verification

```bash
bash .claude/scripts/ci-watch.sh <merged PR> --max-wait 0   # one poll, expect GREEN and exit 0
bash .claude/scripts/ci-watch.sh <PR> --sha 0000000 --max-wait 0   # expect STALE, exit 3
```

## Troubleshooting

- Hint about `gh event listen` in `gh` output: ignore, the script polls on purpose.
- Local clock is about 3.5 min ahead of GitHub: convert before comparing times.
- Do not wait with `until ! pgrep -f ...` loops: they match themselves and never exit.
- No output file yet: the background run is still waiting.

## Related

- `.claude/agents/gate-enforcer.md` (CI Confirmation, Gate 2)
- `.claude/scripts/ci-watch.sh`
- Issue #1159
