"""Tests for scripts/run-changed-tests.sh and scripts/chk-git-diff-files.sh."""

import os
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
        [Call("uv", ".", "run pytest tests/formatter")],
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
    for test_dir in ("assessment", "cli", "formatter", "verification"):
        (root / "tests" / test_dir).mkdir(parents=True)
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
) -> tuple[subprocess.CompletedProcess[str], list[Call]]:
    log = tmp_path / "stub.log"
    log.write_text("")
    env = {k: v for k, v in os.environ.items() if k not in ("PWD", "STUB_FAIL")}
    env["PATH"] = f"{stub_bin}{os.pathsep}{env['PATH']}"
    env["STUB_LOG"] = str(log)
    if fail is not None:
        env["STUB_FAIL"] = fail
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
