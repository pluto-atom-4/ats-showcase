#!/bin/bash
# Local CI: Run code quality checks on staged files
# Usage: bash .claude/scripts/run-local-ci.sh [--tests] [--tests-workers=N|auto] [--strict]

set -e
# Fail a pipeline if any stage fails (otherwise `cmd | tee` reports tee's status; Issue #369)
set -o pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
cd "$PROJECT_ROOT"

# Parse arguments
RUN_TESTS=false
STRICT_MODE=false
TEST_WORKERS=""

while [[ $# -gt 0 ]]; do
    case $1 in
        --tests)
            RUN_TESTS=true
            shift
            ;;
        --tests-workers=*)
            TEST_WORKERS="${1#--tests-workers=}"
            if ! [[ "$TEST_WORKERS" =~ ^([1-9][0-9]*|auto)$ ]]; then
                echo "Invalid --tests-workers value: '$TEST_WORKERS' (use a positive integer or 'auto')"
                echo "Usage: bash .claude/scripts/run-local-ci.sh [--tests] [--tests-workers=N|auto] [--strict]"
                exit 1
            fi
            RUN_TESTS=true
            shift
            ;;
        --strict)
            STRICT_MODE=true
            shift
            ;;
        *)
            echo "Unknown option: $1"
            echo "Usage: bash .claude/scripts/run-local-ci.sh [--tests] [--tests-workers=N|auto] [--strict]"
            exit 1
            ;;
    esac
done

# Per-run log files (avoid clobbering across concurrent runs)
LOG_DIR="$(mktemp -d)"
trap 'rm -rf "$LOG_DIR"' EXIT
PRECOMMIT_LOG="$LOG_DIR/precommit.log"
MYPY_LOG="$LOG_DIR/mypy.log"
PYTEST_LOG="$LOG_DIR/pytest.log"
MCP_RUFF_LOG="$LOG_DIR/mcp-ruff.log"
MCP_MYPY_LOG="$LOG_DIR/mcp-mypy.log"
ATS_TUI_FMT_LOG="$LOG_DIR/ats-tui-fmt.log"
ATS_TUI_CLIPPY_LOG="$LOG_DIR/ats-tui-clippy.log"
ATS_TUI_TEST_LOG="$LOG_DIR/ats-tui-test.log"
NUCLEO_RANK_FMT_LOG="$LOG_DIR/nucleo-rank-fmt.log"
NUCLEO_RANK_CLIPPY_LOG="$LOG_DIR/nucleo-rank-clippy.log"
NUCLEO_RANK_TEST_LOG="$LOG_DIR/nucleo-rank-test.log"
DUMMY_RANK_FMT_LOG="$LOG_DIR/dummy-rank-fmt.log"
DUMMY_RANK_CLIPPY_LOG="$LOG_DIR/dummy-rank-clippy.log"
DUMMY_RANK_TEST_LOG="$LOG_DIR/dummy-rank-test.log"

if [ "$RUN_TESTS" = true ]; then
    TOTAL_STEPS=4
else
    TOTAL_STEPS=3
fi

echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "Local CI: Code Quality Checks"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo

# Step 1: Check if uv is available
if ! command -v uv &> /dev/null; then
    echo "❌ uv not found. Install with: pip install uv"
    exit 1
fi

# Step 2: Validate pre-commit config
echo "📋 Step 1/$TOTAL_STEPS: Validating pre-commit config..."
if ! uv run pre-commit validate-config > /dev/null 2>&1; then
    echo "❌ Pre-commit config validation failed"
    exit 1
fi
echo "✅ Pre-commit config valid"
echo

# Step 3: Run pre-commit hooks over the full branch diff vs main
# NOTE: CI on GitHub runs `--all-files`; this only checks the branch diff, so results can differ.
echo "🔍 Step 2/$TOTAL_STEPS: Running pre-commit hooks (branch diff vs main)..."

# Resolve a base ref to diff against (prefer local main, fall back to origin/main).
BASE_REF=""
for candidate in main origin/main; do
    if git rev-parse --verify "$candidate" > /dev/null 2>&1; then
        BASE_REF="$candidate"
        break
    fi
done

FROM_REF="HEAD~1"
if [ -n "$BASE_REF" ]; then
    if MERGE_BASE=$(git merge-base "$BASE_REF" HEAD 2>/dev/null); then
        if [ "$MERGE_BASE" = "$(git rev-parse HEAD)" ]; then
            # HEAD has no divergent commits vs the base (e.g. running on main itself).
            # Diffing HEAD..HEAD would check nothing, so fall back to the last commit.
            echo "⚠️  HEAD has no commits ahead of $BASE_REF; falling back to HEAD~1"
        else
            FROM_REF="$MERGE_BASE"
        fi
    else
        echo "⚠️  No merge-base found with $BASE_REF; falling back to HEAD~1 (only last commit will be linted)"
    fi
else
    echo "⚠️  Could not resolve local 'main' or 'origin/main'; falling back to HEAD~1 (only last commit will be linted)"
fi

if ! uv run pre-commit run --from-ref "$FROM_REF" --to-ref HEAD 2>&1 | tee "$PRECOMMIT_LOG"; then
    echo "❌ Pre-commit hooks failed"
    cat "$PRECOMMIT_LOG"
    exit 1
fi
echo "✅ Pre-commit hooks passed"
echo

# Step 4: Run mypy type checking
echo "🔎 Step 3/$TOTAL_STEPS: Type checking with mypy..."
MYPY_ARGS="--python-version=3.12 --ignore-missing-imports"
if [ "$STRICT_MODE" = true ]; then
    MYPY_ARGS="--strict"
fi

if ! uv run mypy src/ tests/ $MYPY_ARGS > "$MYPY_LOG" 2>&1; then
    echo "❌ mypy type checking failed"
    cat "$MYPY_LOG"
    exit 1
fi
echo "✅ Type checking passed"
echo

# Step 5: Optional - Run tests for changed areas
if [ "$RUN_TESTS" = true ]; then
    echo "🧪 Step 4/$TOTAL_STEPS: Running tests..."
    export PYTHONPATH="${PROJECT_ROOT}/src:$PYTHONPATH"
    TEST_ARGS=()
    if [ -n "$TEST_WORKERS" ]; then
        TEST_ARGS+=("--tests-workers=$TEST_WORKERS")
    fi
    if ! bash scripts/run-changed-tests.sh "$FROM_REF" "${TEST_ARGS[@]}" -v --tb=short > "$PYTEST_LOG" 2>&1; then
        echo "❌ Tests failed"
        cat "$PYTEST_LOG"
        exit 1
    fi
    if grep -q '^no changed areas vs ' "$PYTEST_LOG"; then
        echo "ℹ️  No changed areas vs $FROM_REF; no tests run"
    else
        echo "✅ Tests passed"
    fi
    echo
fi

# mcp-server/ has its own CI (mcp-server.yml); check it only when this branch touched it
if [ -n "$(git diff --name-only "$FROM_REF" HEAD -- mcp-server/)" ]; then
    echo "🧩 mcp-server/ changed: running mcp-server checks..."
    if ! { uv run ruff format --check mcp-server && uv run ruff check mcp-server; } > "$MCP_RUFF_LOG" 2>&1; then
        echo "❌ mcp-server ruff failed"
        cat "$MCP_RUFF_LOG"
        exit 1
    fi
    if ! uv run mypy mcp-server > "$MCP_MYPY_LOG" 2>&1; then
        echo "❌ mcp-server mypy failed"
        cat "$MCP_MYPY_LOG"
        exit 1
    fi
    echo "✅ mcp-server checks passed"
    echo
fi

# ats-tui/ is a Rust crate; cargo absent locally skips rather than fails
if [ -n "$(git diff --name-only "$FROM_REF" HEAD -- ats-tui/)" ]; then
    if ! command -v cargo &> /dev/null; then
        echo "⚠️  ats-tui/ changed but cargo not found; skipping ats-tui checks"
        echo
    else
        echo "🦀 ats-tui/ changed: running cargo checks..."
        if ! (cd ats-tui && cargo fmt --check) > "$ATS_TUI_FMT_LOG" 2>&1; then
            echo "❌ ats-tui cargo fmt failed"
            cat "$ATS_TUI_FMT_LOG"
            exit 1
        fi
        if ! (cd ats-tui && cargo clippy --locked -- -D warnings) > "$ATS_TUI_CLIPPY_LOG" 2>&1; then
            echo "❌ ats-tui clippy failed"
            cat "$ATS_TUI_CLIPPY_LOG"
            exit 1
        fi
        if ! (cd ats-tui && cargo test --locked) > "$ATS_TUI_TEST_LOG" 2>&1; then
            echo "❌ ats-tui cargo test failed"
            cat "$ATS_TUI_TEST_LOG"
            exit 1
        fi
        echo "✅ ats-tui cargo checks passed"
        echo
    fi
fi

# nucleo-rank/ is a standalone Rust crate; same skip rule as ats-tui/
if [ -n "$(git diff --name-only "$FROM_REF" HEAD -- nucleo-rank/)" ]; then
    if ! command -v cargo &> /dev/null; then
        echo "⚠️  nucleo-rank/ changed but cargo not found; skipping nucleo-rank checks"
        echo
    else
        echo "🦀 nucleo-rank/ changed: running cargo checks..."
        if ! (cd nucleo-rank && cargo fmt --check) > "$NUCLEO_RANK_FMT_LOG" 2>&1; then
            echo "❌ nucleo-rank cargo fmt failed"
            cat "$NUCLEO_RANK_FMT_LOG"
            exit 1
        fi
        if ! (cd nucleo-rank && cargo clippy --locked -- -D warnings) > "$NUCLEO_RANK_CLIPPY_LOG" 2>&1; then
            echo "❌ nucleo-rank clippy failed"
            cat "$NUCLEO_RANK_CLIPPY_LOG"
            exit 1
        fi
        if ! (cd nucleo-rank && cargo test --locked) > "$NUCLEO_RANK_TEST_LOG" 2>&1; then
            echo "❌ nucleo-rank cargo test failed"
            cat "$NUCLEO_RANK_TEST_LOG"
            exit 1
        fi
        echo "✅ nucleo-rank cargo checks passed"
        echo
    fi
fi

# dummy-rank/ is a standalone Rust crate; same skip rule as nucleo-rank/
if [ -n "$(git diff --name-only "$FROM_REF" HEAD -- dummy-rank/)" ]; then
    if ! command -v cargo &> /dev/null; then
        echo "⚠️  dummy-rank/ changed but cargo not found; skipping dummy-rank checks"
        echo
    else
        echo "🦀 dummy-rank/ changed: running cargo checks..."
        if ! (cd dummy-rank && cargo fmt --check) > "$DUMMY_RANK_FMT_LOG" 2>&1; then
            echo "❌ dummy-rank cargo fmt failed"
            cat "$DUMMY_RANK_FMT_LOG"
            exit 1
        fi
        if ! (cd dummy-rank && cargo clippy --locked -- -D warnings) > "$DUMMY_RANK_CLIPPY_LOG" 2>&1; then
            echo "❌ dummy-rank clippy failed"
            cat "$DUMMY_RANK_CLIPPY_LOG"
            exit 1
        fi
        if ! (cd dummy-rank && cargo test --locked) > "$DUMMY_RANK_TEST_LOG" 2>&1; then
            echo "❌ dummy-rank cargo test failed"
            cat "$DUMMY_RANK_TEST_LOG"
            exit 1
        fi
        echo "✅ dummy-rank cargo checks passed"
        echo
    fi
fi

# Final summary
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo "✅ All $TOTAL_STEPS checks passed!"
echo "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━"
echo
echo "💡 Tip: Use 'git commit' to commit staged changes"
echo "   Use '--tests' to also run tests for changed areas: bash .claude/scripts/run-local-ci.sh --tests"
echo "   Use '--tests-workers=auto' to run non-perf tests in parallel (perf stays serial)"
echo "   Use '--strict' for strict mypy mode: bash .claude/scripts/run-local-ci.sh --strict"
