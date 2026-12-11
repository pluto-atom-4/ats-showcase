#!/usr/bin/env bash
# Usage: run-changed-tests.sh [base-ref] [pytest args...]
set -euo pipefail

base="${1:-origin/main}"
[ $# -gt 0 ] && shift
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

areas_out="$(bash "$here/chk-git-diff-files.sh" "$base")" || exit $?
[ -z "$areas_out" ] && { echo "no changed areas vs $base"; exit 0; }
mapfile -t areas <<< "$areas_out"
printf 'changed: %s\n' "${areas[@]}"

cd "$(git rev-parse --show-toplevel)"
failed=0
test_targets=()
run_all_tests=0
for area in "${areas[@]}"; do
  case "$area" in
    ats-tui) (cd ats-tui && cargo test --locked) || failed=1 ;;
    mcp-server) uv run pytest mcp-server/tests "$@" || failed=1 ;;
    src/*)
      mod="${area#src/}"
      [ "$mod" = formatters ] && mod=formatter
      if [ -d "tests/$mod" ]; then
        test_targets+=("tests/$mod")
      else
        echo "no tests dir for $area, running all tests" >&2
        run_all_tests=1
      fi
      ;;
  esac
done

if [ "$run_all_tests" -eq 1 ]; then
  test_targets=(tests)
fi
if [ ${#test_targets[@]} -gt 0 ]; then
  mapfile -t test_targets < <(printf '%s\n' "${test_targets[@]}" | sort -u)
  printf 'testing: %s\n' "${test_targets[@]}"
  uv run pytest "${test_targets[@]}" "$@" || failed=1
fi
exit "$failed"
