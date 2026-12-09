#!/usr/bin/env bash
# Print unique changed areas (ats-tui, mcp-server, src/poc, src) for commits vs a base ref.
set -u
base="${1:-origin/main}"

git diff --name-only "$base"...HEAD 2>/dev/null | while IFS= read -r f; do
  case "$f" in
    ats-tui/*) echo "ats-tui" ;;
    mcp-server/*) echo "mcp-server" ;;
    src/poc/*) echo "src/poc" ;;
    *) printf '%s\n' "$f" | grep -qP '^(src/(?!poc(?:/|$))[^/]+(?:/[^/]+)+)/' && echo "src" ;;
  esac
done | sort -u
exit 0
