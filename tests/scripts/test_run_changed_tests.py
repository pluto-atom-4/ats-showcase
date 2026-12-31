"""Tests for scripts/run-changed-tests.sh and scripts/chk-git-diff-files.sh."""

import os
import shutil
import subprocess
from dataclasses import dataclass
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[2]
RUN_SCRIPT = REPO_ROOT / "scripts" / "run-changed-tests.sh"
CHK_SCRIPT = REPO_ROOT / "scripts" / "chk-git-diff-files.sh"

STUB = """#!/bin/bash
printf '%s|%s|%s\\n' "$(basename "$0")" "$(pwd -P)" "$*" >> "$STUB_LOG"
[ "$(basename "$0")" = "${STUB_FAIL:-}" ] && exit 1
if [ -n "${STUB_MATCH:-}" ] && [[ "$*" == *"$STUB_MATCH"* ]]; then exit "${STUB_CODE:-1}"; fi
exit 0
"""


@dataclass(frozen=True)
class Call:
    tool: str
    cwd: str
    args: str


CARGO_TUI = Call("cargo", "ats-tui", "test --locked")

CHK_CASES = [
    (["ats-tui/src/main.rs"], ["ats-tui"]),
    (["mcp-server/server.py"], ["mcp-server"]),
    (["src/assessment/assessor.py"], ["src/assessment"]),
    (["src/assessment/prompt.txt"], ["src/assessment"]),
    (["src/verification/deep/nested/x.py"], ["src/verification"]),
    (["src/cli.py"], ["src/cli"]),
    (["src/formatters/view.py"], ["src/formatters"]),
    (["src/__init__.py"], []),
    (
        ["src/cli.py", "src/assessment/a.py", "src/assessment/b.py"],
        ["src/assessment", "src/cli"],
    ),
    (
        ["README.md", "docs/x.md", "tests/cli/test_x.py", "scripts/x.sh"],
        [],
    ),
    (["pyproject.toml", "uv.lock"], []),
]

ROUTING_CASES = [
    (
        ["mcp-server/server.py"],
        [Call("uv", ".", "run pytest mcp-server/tests")],
    ),
    (
        ["src/formatters/view.py"],
        [Call("uv", ".", "run pytest tests/formatters")],
    ),
    (
        ["src/assessment/assessor.py"],
        [Call("uv", ".", "run pytest tests/assessment")],
    ),
    (["src/cli.py"], [Call("uv", ".", "run pytest tests/cli")]),
    (
        ["src/verification/deep/x.py"],
        [Call("uv", ".", "run pytest tests/verification")],
    ),
    (["src/models/x.py"], [Call("uv", ".", "run pytest tests")]),
    (
        ["src/cli.py", "src/models/x.py"],
        [Call("uv", ".", "run pytest tests")],
    ),
    (
        ["ats-tui/src/main.rs", "mcp-server/server.py", "src/assessment/a.py", "src/cli.py"],
        [
            CARGO_TUI,
            Call("uv", ".", "run pytest mcp-server/tests"),
            Call("uv", ".", "run pytest tests/assessment tests/cli"),
        ],
    ),
]


def _git(cwd: Path, *args: str) -> None:
    subprocess.run(
        [
            "git",
            "-c",
            "user.name=test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
            *args,
        ],
        cwd=cwd,
        check=True,
        capture_output=True,
    )


def _write_commit(root: Path, files: dict[str, str], message: str) -> None:
    for rel, text in files.items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    _git(root, "add", "-A")
    _git(root, "commit", "-q", "-m", message)


@pytest.fixture
def repo(tmp_path: Path) -> Path:
    root = tmp_path / "repo"
    root.mkdir()
    _git(root, "init", "-q", "-b", "main")
    _write_commit(root, {"README.md": "base\n"}, "base")
    _git(root, "checkout", "-q", "-b", "feature")
    for test_dir in ("assessment", "cli", "formatters", "verification"):
        (root / "tests" / test_dir).mkdir(parents=True)
        (root / "tests" / test_dir / "test_placeholder.py").write_text("")
    return root


@pytest.fixture
def stub_bin(tmp_path: Path) -> Path:
    bin_dir = tmp_path / "stub-bin"
    bin_dir.mkdir()
    for name in ("uv", "cargo"):
        exe = bin_dir / name
        exe.write_text(STUB)
        exe.chmod(0o755)
    return bin_dir


def _parse_calls(log: Path, repo: Path) -> list[Call]:
    calls = []
    for line in log.read_text().splitlines():
        tool, cwd, args = line.split("|", 2)
        rel = Path(cwd).relative_to(repo.resolve()).as_posix()
        calls.append(Call(tool, rel, args))
    return calls


def _run(
    repo: Path,
    tmp_path: Path,
    stub_bin: Path,
    *args: str,
    base: str = "main",
    fail: str | None = None,
    match: str | None = None,
    code: int = 1,
) -> tuple[subprocess.CompletedProcess[str], list[Call]]:
    log = tmp_path / "stub.log"
    log.write_text("")
    env = {k: v for k, v in os.environ.items() if k not in ("PWD", "STUB_FAIL", "STUB_MATCH", "STUB_CODE")}
    env["PATH"] = f"{stub_bin}{os.pathsep}{env['PATH']}"
    env["STUB_LOG"] = str(log)
    if fail is not None:
        env["STUB_FAIL"] = fail
    if match is not None:
        env["STUB_MATCH"] = match
        env["STUB_CODE"] = str(code)
    proc = subprocess.run(
        ["bash", str(RUN_SCRIPT), base, *args],
        cwd=repo,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    return proc, _parse_calls(log, repo)


@pytest.mark.parametrize(("changed", "expected"), CHK_CASES)
def test_chk_prints_unique_areas(repo: Path, changed: list[str], expected: list[str]) -> None:
    _write_commit(repo, dict.fromkeys(changed, "x\n"), "change")
    proc = subprocess.run(
        ["bash", str(CHK_SCRIPT), "main"],
        cwd=repo,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0
    assert proc.stdout.splitlines() == expected


def test_chk_bad_base_ref_exits_2(repo: Path) -> None:
    proc = subprocess.run(
        ["bash", str(CHK_SCRIPT), "no-such-ref"],
        cwd=repo,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 2
    assert "bad base ref" in proc.stderr


@pytest.mark.parametrize(("changed", "expected"), ROUTING_CASES)
def test_routes_changed_areas_to_suites(
    repo: Path, tmp_path: Path, stub_bin: Path, changed: list[str], expected: list[Call]
) -> None:
    _write_commit(repo, dict.fromkeys(changed, "x\n"), "change")
    proc, calls = _run(repo, tmp_path, stub_bin)
    assert proc.returncode == 0
    assert calls == expected


def _head(repo: Path) -> str:
    out = subprocess.run(["git", "rev-parse", "HEAD"], cwd=repo, capture_output=True, text=True, check=True)
    return out.stdout.strip()


@pytest.mark.parametrize(
    "module_files",
    [["src/browser/x.py", "tests/browser/test_x.py"], ["src/browser.py"]],
    ids=["package", "flat-module"],
)
def test_deleted_module_without_tests_dir_is_skipped(
    repo: Path, tmp_path: Path, stub_bin: Path, module_files: list[str]
) -> None:
    _write_commit(repo, dict.fromkeys(module_files, "x\n"), "add browser")
    base = _head(repo)
    shutil.rmtree(repo / "src" / "browser", ignore_errors=True)
    shutil.rmtree(repo / "tests" / "browser", ignore_errors=True)
    (repo / "src" / "browser.py").unlink(missing_ok=True)
    _git(repo, "add", "-A")
    _git(repo, "commit", "-q", "-m", "remove browser")
    proc, calls = _run(repo, tmp_path, stub_bin, base=base)
    assert proc.returncode == 0
    assert "src/browser" in proc.stderr
    assert calls == []


@pytest.mark.parametrize("module_file", ["src/models/x.py", "src/models.py"], ids=["package", "flat-module"])
def test_existing_module_without_tests_dir_runs_full_suite(
    repo: Path, tmp_path: Path, stub_bin: Path, module_file: str
) -> None:
    _write_commit(repo, {module_file: "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin)
    assert proc.returncode == 0
    assert calls == [Call("uv", ".", "run pytest tests")]


def _add_pycache_only(root: Path, mod: str) -> None:
    pycache = root / "tests" / mod / "__pycache__"
    pycache.mkdir(parents=True)
    (pycache / "x.cpython-312.pyc").write_bytes(b"")


def test_deleted_module_with_pycache_only_tests_dir_is_skipped(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"src/browser/x.py": "x\n"}, "add browser")
    base = _head(repo)
    shutil.rmtree(repo / "src" / "browser")
    _git(repo, "add", "-A")
    _git(repo, "commit", "-q", "-m", "remove browser")
    _add_pycache_only(repo, "browser")
    proc, calls = _run(repo, tmp_path, stub_bin, base=base)
    assert proc.returncode == 0
    assert "src/browser" in proc.stderr
    assert calls == []


def test_existing_module_with_pycache_only_tests_dir_runs_full_suite(
    repo: Path, tmp_path: Path, stub_bin: Path
) -> None:
    _write_commit(repo, {"src/models/x.py": "x\n"}, "change")
    _add_pycache_only(repo, "models")
    proc, calls = _run(repo, tmp_path, stub_bin)
    assert proc.returncode == 0
    assert calls == [Call("uv", ".", "run pytest tests")]


def test_no_changed_areas_exits_zero(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"docs/notes.md": "x\n", "tests/cli/test_x.py": "x\n"}, "docs")
    proc, calls = _run(repo, tmp_path, stub_bin)
    assert proc.returncode == 0
    assert "no changed areas" in proc.stdout
    assert calls == []


def test_bad_base_ref_exits_2_without_running_suites(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, base="no-such-ref")
    assert proc.returncode == 2
    assert "bad base ref" in proc.stderr
    assert calls == []


def test_extra_args_go_to_pytest_only(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"ats-tui/src/main.rs": "x\n", "src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, "-k", "smoke")
    assert proc.returncode == 0
    assert calls == [
        CARGO_TUI,
        Call("uv", ".", "run pytest tests/cli -k smoke"),
    ]


def test_failing_cargo_does_not_stop_pytest(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"ats-tui/src/main.rs": "x\n", "src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, fail="cargo")
    assert proc.returncode == 1
    assert calls == [CARGO_TUI, Call("uv", ".", "run pytest tests/cli")]


def test_failing_pytest_does_not_stop_other_pytest_suite(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"mcp-server/server.py": "x\n", "src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, fail="uv")
    assert proc.returncode == 1
    assert calls == [
        Call("uv", ".", "run pytest mcp-server/tests"),
        Call("uv", ".", "run pytest tests/cli"),
    ]


PARALLEL = "-m not perf -n"
SERIAL = "-m perf -n 0"


def test_tests_workers_runs_parallel_then_serial_perf_phase(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, "--tests-workers=3")
    assert proc.returncode == 0
    assert calls == [
        Call("uv", ".", f"run pytest tests/cli {PARALLEL} 3"),
        Call("uv", ".", f"run pytest tests/cli {SERIAL}"),
    ]


def test_tests_workers_applies_to_mcp_server_target(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"mcp-server/server.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, "--tests-workers=auto")
    assert proc.returncode == 0
    assert calls == [
        Call("uv", ".", f"run pytest mcp-server/tests {PARALLEL} auto"),
        Call("uv", ".", f"run pytest mcp-server/tests {SERIAL}"),
    ]


def test_tests_workers_forwards_extra_pytest_args_to_both_phases(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, "--tests-workers=2", "-v", "--tb=short")
    assert proc.returncode == 0
    assert calls == [
        Call("uv", ".", f"run pytest tests/cli {PARALLEL} 2 -v --tb=short"),
        Call("uv", ".", f"run pytest tests/cli {SERIAL} -v --tb=short"),
    ]


@pytest.mark.parametrize("match", [PARALLEL, SERIAL])
def test_tests_workers_tolerates_exit_5_no_tests_collected(
    repo: Path, tmp_path: Path, stub_bin: Path, match: str
) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, "--tests-workers=2", match=match, code=5)
    assert proc.returncode == 0
    assert len(calls) == 2


def test_tests_workers_parallel_failure_stops_before_perf_phase(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, "--tests-workers=2", match=PARALLEL, code=1)
    assert proc.returncode == 1
    assert "Tests failed (parallel phase)" in proc.stdout
    assert calls == [Call("uv", ".", f"run pytest tests/cli {PARALLEL} 2")]


def test_tests_workers_perf_failure_fails_script(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, "--tests-workers=2", match=SERIAL, code=1)
    assert proc.returncode == 1
    assert "Tests failed (perf phase)" in proc.stdout
    assert calls == [
        Call("uv", ".", f"run pytest tests/cli {PARALLEL} 2"),
        Call("uv", ".", f"run pytest tests/cli {SERIAL}"),
    ]


@pytest.mark.parametrize("value", ["0", "-1", "abc", "", "01", "2.5"])
def test_invalid_tests_workers_exits_2_with_usage(repo: Path, tmp_path: Path, stub_bin: Path, value: str) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin, f"--tests-workers={value}")
    assert proc.returncode == 2
    assert "Usage:" in proc.stderr
    assert calls == []


def test_no_tests_workers_option_runs_single_unmarked_pytest(repo: Path, tmp_path: Path, stub_bin: Path) -> None:
    _write_commit(repo, {"src/cli.py": "x\n"}, "change")
    proc, calls = _run(repo, tmp_path, stub_bin)
    assert proc.returncode == 0
    assert calls == [Call("uv", ".", "run pytest tests/cli")]
