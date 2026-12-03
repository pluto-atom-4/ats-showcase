#!/usr/bin/env bash
# Poll CI checks of one PR until they settle. Read-only: only `gh pr view` and `gh pr checks`.
# Exit: 0 GREEN, 1 RED, 2 PENDING at timeout, 3 error or stale SHA.
set -u

usage() {
  echo "usage: ci-watch.sh <PR> [--repo OWNER/REPO] [--sha SHA] [--max-wait SECS]" >&2
  exit 3
}

PR=""
REPO=""
SHA=""
MAX_WAIT=900

while [ $# -gt 0 ]; do
  case "$1" in
    --repo) REPO="${2:-}"; shift 2 ;;
    --sha) SHA="${2:-}"; shift 2 ;;
    --max-wait) MAX_WAIT="${2:-}"; shift 2 ;;
    -h|--help) usage ;;
    -*) usage ;;
    *) PR="$1"; shift ;;
  esac
done

case "$PR" in ''|*[!0-9]*) usage ;; esac
case "$MAX_WAIT" in ''|*[!0-9]*) usage ;; esac

if [ -z "$REPO" ]; then
  REPO=$(timeout 60 gh repo view --json nameWithOwner -q .nameWithOwner </dev/null) || {
    echo "VERDICT: ERROR (cannot resolve repo)"
    exit 3
  }
fi

# Seconds slept before poll 2, 3, ...; poll 1 runs at once. Then every 60s.
# Total of the first seven: 30, 90, 210, 330, 360, 390, 420 since the first poll.
DELAYS=(30 60 120 120 30 30 30)
STEP_AFTER=60

elapsed=0
poll=0
errors=0

while :; do
  head=$(timeout 60 gh pr view "$PR" --repo "$REPO" --json headRefOid -q .headRefOid </dev/null 2>/dev/null)
  checks=$(timeout 60 gh pr checks "$PR" --repo "$REPO" --json name,bucket -q '.[] | .name + ": " + .bucket' </dev/null 2>/dev/null)

  if [ -z "$head" ]; then
    errors=$((errors + 1))
    if [ "$errors" -ge 3 ]; then
      echo "VERDICT: ERROR (gh pr view failed 3 times)"
      exit 3
    fi
  else
    errors=0
    if [ -n "$SHA" ] && [ "$head" != "$SHA" ]; then
      echo "head: $head"
      echo "VERDICT: STALE (head is not expected $SHA)"
      exit 3
    fi

    red=0
    pending=0
    if [ -z "$checks" ]; then
      pending=1
    else
      printf '%s\n' "$checks" | grep -Eq ': (fail|cancel)$' && red=1
      printf '%s\n' "$checks" | grep -Eq ': pending$' && pending=1
    fi

    if [ "$red" -eq 1 ] || [ "$pending" -eq 0 ]; then
      echo "head: $head"
      printf '%s\n' "$checks"
      if [ "$red" -eq 1 ]; then
        echo "VERDICT: RED"
        exit 1
      fi
      echo "VERDICT: GREEN"
      exit 0
    fi
  fi

  if [ "$elapsed" -ge "$MAX_WAIT" ]; then
    echo "head: ${head:-unknown}"
    printf '%s\n' "$checks"
    echo "VERDICT: PENDING (gave up after ${elapsed}s)"
    exit 2
  fi

  if [ "$poll" -lt "${#DELAYS[@]}" ]; then
    delay=${DELAYS[$poll]}
  else
    delay=$STEP_AFTER
  fi
  echo "[ci-watch] poll $((poll + 1)) pending at ${elapsed}s, next in ${delay}s" >&2
  sleep "$delay"
  elapsed=$((elapsed + delay))
  poll=$((poll + 1))
done
