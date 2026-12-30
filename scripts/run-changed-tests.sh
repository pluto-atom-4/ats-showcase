#!/usr/bin/env bash
# Usage: run-changed-tests.sh [base-ref] [--tests-workers=N|auto] [pytest args...]
set -euo pipefail

base="${1:-origin/main}"
[ $# -gt 0 ] && shift
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

TEST_WORKERS=""
pytest_args=()
while [ $# -gt 0 ]; do
  case "$1" in
    --tests-workers=*)
      TEST_WORKERS="${1#--tests-workers=}"
      if ! [[ "$TEST_WORKERS" =~ ^([1-9][0-9]*|auto)$ ]]; then
        echo "Invalid --tests-workers value: '$TEST_WORKERS' (use a positive integer or 'auto')" >&2
        echo "Usage: run-changed-tests.sh [base-ref] [--tests-workers=N|auto] [pytest args...]" >&2
        exit 2
      fi
      ;;
    *) pytest_args+=("$1") ;;
  esac
  shift
done

# pytest exits 5 when nothing was collected; a narrowed target may have no perf tests
pytest_phase() {
  local name="$1" rc=0
  shift
  uv run pytest "$@" || rc=$?
  [ "$rc" -eq 5 ] && return 0
  if [ "$rc" -ne 0 ]; then
    echo "Tests failed ($name phase)"
  fi
  return "$rc"
}

run_pytest() {
  if [ -z "$TEST_WORKERS" ]; then
    uv run pytest "$@" "${pytest_args[@]}"
    return
  fi
  pytest_phase parallel "$@" -m "not perf" -n "$TEST_WORKERS" "${pytest_args[@]}" || return 1
  # perf tests are timing-sensitive, so they run serially after the parallel phase
  pytest_phase perf "$@" -m perf -n 0 "${pytest_args[@]}"
}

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
    mcp-server) run_pytest mcp-server/tests || failed=1 ;;
    src/*)
      mod="${area#src/}"
      if [ -d "tests/$mod" ] && find "tests/$mod" \( -name 'test_*.py' -o -name '*_test.py' \) -print -quit | grep -q .; then
        test_targets+=("tests/$mod")
      elif [ ! -e "src/$mod" ] && [ ! -e "src/$mod.py" ]; then
        echo "module removed, skipping $area" >&2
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
  run_pytest "${test_targets[@]}" || failed=1
fi
exit "$failed"
