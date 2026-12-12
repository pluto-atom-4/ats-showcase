#!/usr/bin/env bash
# Usage: chk-git-diff-files.sh [base-ref]
set -euo pipefail

base="${1:-origin/main}"
cd "$(git rev-parse --show-toplevel)"
if ! git rev-parse --verify --quiet "$base^{commit}" >/dev/null; then
  echo "bad base ref: $base" >&2
  exit 2
fi

git diff --name-only --no-renames "$base"...HEAD | while IFS= read -r f; do
  case "$f" in
    ats-tui/*) echo "ats-tui" ;;
    mcp-server/*) echo "mcp-server" ;;
    src/*/*) rest="${f#src/}"; echo "src/${rest%%/*}" ;;
    src/__init__.py) ;;
    src/*.py) rest="${f#src/}"; echo "src/${rest%.py}" ;;
    *) ;;
  esac
done | sort -u
