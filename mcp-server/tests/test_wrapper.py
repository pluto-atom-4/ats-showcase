import asyncio
import os
import sys
from collections.abc import Mapping
from pathlib import Path

import pytest

from ats_mcp import wrapper
from ats_mcp.envelope import Envelope, LogRecord
from ats_mcp.wrapper import MAX_STREAM_BYTES, FlagKind, Runner, _Rejected, resolve_work_dir, run_tool

ALLOWED: Mapping[str, FlagKind] = {
    "--input": "input_path",
    "--limit": "int",
    "--name": "str",
    "--output": "output_path",
}
MODULE = "src.poc.fake"
WRITE_OUTPUT = (
    "import sys, pathlib; a = sys.argv[1:]; "
    "pathlib.Path(a[a.index('--output') + 1]).write_text('{}'); print('wrote output')"
)


def _child(script: str, seen: list[list[str]] | None = None) -> Runner:
    async def spawn(argv: list[str]) -> asyncio.subprocess.Process:
        if seen is not None:
            seen.append(argv)
        return await asyncio.create_subprocess_exec(
            sys.executable,
            "-c",
            script,
            *argv,
            stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )

    return spawn


def _work(tmp_path: Path) -> Path:
    root = tmp_path / "work"
    root.mkdir()
    (root / "in.json").write_text("{}")
    return root


def _run(
    root: Path,
    runner: Runner,
    args: Mapping[str, str] | None = None,
    log_level: str = "info",
    timeout_s: float = 30.0,
) -> Envelope:
    default = {"--input": str(root / "in.json"), "--output": str(root / "out.json")}
    return asyncio.run(
        run_tool(
            "fake_tool",
            MODULE,
            default if args is None else args,
            allowed=ALLOWED,
            log_level=log_level,
            runner=runner,
            work_root=root,
            timeout_s=timeout_s,
        )
    )


def _with_level(env: Envelope, level: str) -> list[LogRecord]:
    return [r for r in env.log if r.level == level]


def test_success_builds_ok_envelope_with_output(tmp_path: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    env = _run(root, _child(WRITE_OUTPUT, seen))
    assert env.ok is True
    assert env.error is None
    assert env.result is not None
    assert env.result.summary == "wrote output"
    assert env.result.output_path == str((root / "out.json").resolve())
    assert (root / "out.json").is_file()
    assert env.meta.exit_code == 0
    assert seen[0][0] == MODULE
    assert seen[0][1:3] == ["--input", str((root / "in.json").resolve())]


def _outside_cases(tmp_path: Path) -> dict[str, str]:
    outside = tmp_path / "outside.json"
    outside.write_text("{}")
    escape = os.path.join(os.pardir, "escape.json")
    return {"absolute": str(outside), "relative": escape}


@pytest.mark.parametrize(
    "case",
    [
        "unknown_flag",
        "bad_int",
        "negative_int_starts_with_dash",
        "value_starts_with_dash",
        "absolute_path_outside_root",
        "relative_path_outside_root",
        "missing_input_file",
    ],
)
def test_bad_arguments_rejected_before_spawn(tmp_path: Path, case: str) -> None:
    root = _work(tmp_path)
    outside = _outside_cases(tmp_path)
    extra = {
        "unknown_flag": {"--bogus": "x"},
        "bad_int": {"--limit": "abc"},
        "negative_int_starts_with_dash": {"--limit": "-5"},
        "value_starts_with_dash": {"--name": "--output=elsewhere"},
        "absolute_path_outside_root": {"--input": outside["absolute"]},
        "relative_path_outside_root": {"--input": outside["relative"]},
        "missing_input_file": {"--input": str(root / "missing.json")},
    }[case]
    seen: list[list[str]] = []
    args = {"--output": str(root / "out.json"), **extra}
    env = _run(root, _child(WRITE_OUTPUT, seen), args=args)
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.result is None
    assert env.meta.exit_code is None
    assert seen == []


def test_bad_arguments_on_unknown_log_level(tmp_path: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    env = _run(root, _child(WRITE_OUTPUT, seen), log_level="loud")
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert seen == []


def test_symlink_escaping_work_root_rejected(tmp_path: Path) -> None:
    root = _work(tmp_path)
    outside = tmp_path / "outside.json"
    outside.write_text("{}")
    (root / "link.json").symlink_to(outside)
    seen: list[list[str]] = []
    args = {"--input": str(root / "link.json"), "--output": str(root / "o.json")}
    env = _run(root, _child(WRITE_OUTPUT, seen), args=args)
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert seen == []


def test_nonzero_exit_is_command_failed_with_first_stderr_line(tmp_path: Path) -> None:
    root = _work(tmp_path)
    script = "import sys; print('boom', file=sys.stderr); print('later', file=sys.stderr); sys.exit(3)"
    env = _run(root, _child(script), log_level="error")
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "command_failed"
    assert env.meta.exit_code == 3
    errors = _with_level(env, "error")
    assert len(errors) == 1
    assert errors[0].message == "boom"


def test_exit_zero_without_output_is_command_failed(tmp_path: Path) -> None:
    root = _work(tmp_path)
    env = _run(root, _child("print('quiet')"))
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "command_failed"
    assert env.meta.exit_code == 0
    assert len(_with_level(env, "error")) == 1


def test_injected_exception_is_internal(tmp_path: Path) -> None:
    root = _work(tmp_path)

    async def explode(argv: list[str]) -> asyncio.subprocess.Process:
        raise RuntimeError("injected")

    env = _run(root, explode)
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "internal"
    assert "injected" in env.error.message


def test_stream_past_cap_gets_one_marker_and_result_survives(tmp_path: Path) -> None:
    root = _work(tmp_path)
    script = (
        "import sys, pathlib; sys.stdout.write('x' * (5 * 1024 * 1024)); "
        "a = sys.argv[1:]; pathlib.Path(a[a.index('--output') + 1]).write_text('{}')"
    )
    env = _run(root, _child(script), log_level="trace")
    assert env.ok is True
    assert env.result is not None
    assert env.result.output_path == str((root / "out.json").resolve())
    markers = [r for r in _with_level(env, "warn") if r.target == "mcp::python"]
    assert len(markers) == 1
    assert markers[0].fields == {"stream": "stdout"}
    stdout_lines = [r for r in _with_level(env, "trace") if r.fields == {"stream": "stdout"}]
    assert len(stdout_lines) == 1
    assert len(stdout_lines[0].message) == MAX_STREAM_BYTES


def test_killed_child_on_timeout_is_gone_from_process_table(tmp_path: Path) -> None:
    root = _work(tmp_path)
    pids: list[int] = []

    async def sleeper(argv: list[str]) -> asyncio.subprocess.Process:
        proc = await asyncio.create_subprocess_exec(
            sys.executable,
            "-c",
            "import time; time.sleep(600)",
            stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )
        pids.append(proc.pid)
        return proc

    env = _run(root, sleeper, log_level="trace", timeout_s=0.5)
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "timeout"
    assert env.meta.exit_code is None
    assert len(_with_level(env, "warn")) == 1
    assert _with_level(env, "error") == []
    assert len(pids) == 1
    with pytest.raises(ProcessLookupError):
        os.kill(pids[0], 0)


@pytest.mark.parametrize(
    ("level", "present"),
    [("error", False), ("warn", False), ("info", True), ("debug", True), ("trace", True)],
)
def test_server_info_line_follows_log_level(tmp_path: Path, level: str, present: bool) -> None:
    root = _work(tmp_path)
    env = _run(root, _child(WRITE_OUTPUT), log_level=level)
    info = [r for r in env.log if r.target == "mcp::server" and r.level == "info"]
    assert (len(info) == 1) is present


@pytest.mark.parametrize("level", ["error", "warn", "info", "debug"])
def test_python_trace_lines_dropped_below_trace(tmp_path: Path, level: str) -> None:
    root = _work(tmp_path)
    env = _run(root, _child(WRITE_OUTPUT), log_level=level)
    assert [r for r in env.log if r.target == "mcp::python" and r.level == "trace"] == []


def test_python_trace_lines_kept_at_trace(tmp_path: Path) -> None:
    root = _work(tmp_path)
    env = _run(root, _child(WRITE_OUTPUT), log_level="trace")
    lines = [r for r in env.log if r.target == "mcp::python" and r.level == "trace"]
    assert [r.message for r in lines] == ["wrote output"]
    assert lines[0].fields == {"stream": "stdout"}


def test_error_record_always_kept_at_error_level(tmp_path: Path) -> None:
    root = _work(tmp_path)
    env = _run(root, _child("import sys; print('bad', file=sys.stderr); sys.exit(1)"), log_level="error")
    assert [r.message for r in env.log] == ["bad"]


BOOL_ALLOWED: Mapping[str, FlagKind] = {"--headless": "bool", "--no-headless": "bool", "--output": "output_path"}
DIR_ALLOWED: Mapping[str, FlagKind] = {"--output-dir": "output_dir", "--headless": "bool"}
DIR_WRITE = (
    "import sys, pathlib; a = sys.argv[1:]; d = pathlib.Path(a[a.index('--output-dir') + 1]); "
    "(d / 'acme_jobs.json').write_text('[]'); print('wrote output')"
)


def _call(
    root: Path,
    runner: Runner,
    args: Mapping[str, str],
    allowed: Mapping[str, FlagKind],
    output_name: str | None = None,
) -> Envelope:
    return asyncio.run(
        run_tool(
            "fake_tool",
            MODULE,
            args,
            allowed=allowed,
            runner=runner,
            work_root=root,
            output_name=output_name,
        )
    )


def test_bool_true_emits_bare_flag(tmp_path: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    args = {"--headless": "true", "--output": str(root / "out.json")}
    env = _call(root, _child(WRITE_OUTPUT, seen), args, BOOL_ALLOWED)
    assert env.ok is True
    assert seen[0][1:4] == ["--headless", "--output", str((root / "out.json").resolve())]


def test_bool_false_emits_nothing(tmp_path: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    args = {"--headless": "false", "--output": str(root / "out.json")}
    env = _call(root, _child(WRITE_OUTPUT, seen), args, BOOL_ALLOWED)
    assert env.ok is True
    assert "--headless" not in seen[0]
    assert seen[0][1:3] == ["--output", str((root / "out.json").resolve())]


def test_bool_negative_flag_emits_only_its_own_name(tmp_path: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    args = {"--no-headless": "true", "--output": str(root / "out.json")}
    env = _call(root, _child(WRITE_OUTPUT, seen), args, BOOL_ALLOWED)
    assert env.ok is True
    assert "--no-headless" in seen[0]
    assert "--headless" not in seen[0]


@pytest.mark.parametrize("value", ["yes", "1", ""])
def test_bool_value_other_than_true_false_rejected(tmp_path: Path, value: str) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    args = {"--headless": value, "--output": str(root / "out.json")}
    env = _call(root, _child(WRITE_OUTPUT, seen), args, BOOL_ALLOWED)
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert seen == []


def test_output_dir_with_output_file_present_is_ok(tmp_path: Path) -> None:
    root = _work(tmp_path)
    out_dir = root / "data"
    out_dir.mkdir()
    seen: list[list[str]] = []
    args = {"--output-dir": str(out_dir)}
    env = _call(root, _child(DIR_WRITE, seen), args, DIR_ALLOWED, output_name="acme_jobs.json")
    assert env.ok is True
    assert env.result is not None
    assert env.result.output_path == str((out_dir / "acme_jobs.json").resolve())
    assert (out_dir / "acme_jobs.json").is_file()


def test_output_dir_with_output_file_missing_is_command_failed(tmp_path: Path) -> None:
    root = _work(tmp_path)
    out_dir = root / "data"
    out_dir.mkdir()
    env = _call(
        root, _child("print('quiet')"), {"--output-dir": str(out_dir)}, DIR_ALLOWED, output_name="acme_jobs.json"
    )
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "command_failed"
    assert env.meta.exit_code == 0


@pytest.mark.parametrize(
    ("mode", "name"),
    [("dir", None), ("dir", "../x.json"), ("dir", "."), ("dir", ""), ("file", "x.json")],
)
def test_output_name_misuse_rejected_before_spawn(tmp_path: Path, mode: str, name: str | None) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    if mode == "dir":
        allowed, args = DIR_ALLOWED, {"--output-dir": str(root)}
    else:
        allowed, args = ALLOWED, {"--output": str(root / "out.json")}
    env = _call(root, _child(DIR_WRITE, seen), args, allowed, output_name=name)
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert seen == []


CONFIG_ALLOWED: Mapping[str, FlagKind] = {"--config-dir": "config_dir", "--output": "output_path"}


@pytest.fixture
def fake_repo(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    repo = tmp_path / "repo"
    (repo / "config").mkdir(parents=True)
    monkeypatch.setattr(wrapper, "REPO_ROOT", repo)
    return repo


def _config_call(root: Path, runner: Runner, config_dir: str) -> Envelope:
    args = {"--config-dir": config_dir, "--output": str(root / "out.json")}
    return _call(root, runner, args, CONFIG_ALLOWED)


def test_config_dir_inside_repo_accepted(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    env = _config_call(root, _child(WRITE_OUTPUT, seen), str(fake_repo / "config"))
    assert env.ok is True
    assert seen[0][1:3] == ["--config-dir", str((fake_repo / "config").resolve())]


def test_config_dir_relative_resolves_against_repo_root(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    env = _config_call(root, _child(WRITE_OUTPUT, seen), "config")
    assert env.ok is True
    assert seen[0][1:3] == ["--config-dir", str(fake_repo / "config")]


def test_config_dir_outside_repo_rejected(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    outside = tmp_path / "elsewhere"
    outside.mkdir()
    seen: list[list[str]] = []
    env = _config_call(root, _child(WRITE_OUTPUT, seen), str(outside))
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == "config dir outside repo root"
    assert seen == []


def test_config_dir_relative_escape_rejected(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    (tmp_path / "sibling").mkdir()
    seen: list[list[str]] = []
    env = _config_call(root, _child(WRITE_OUTPUT, seen), os.path.join(os.pardir, "sibling"))
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == "config dir outside repo root"
    assert seen == []


def test_config_dir_symlink_escaping_repo_rejected(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    outside = tmp_path / "outside"
    outside.mkdir()
    (fake_repo / "link").symlink_to(outside, target_is_directory=True)
    seen: list[list[str]] = []
    env = _config_call(root, _child(WRITE_OUTPUT, seen), str(fake_repo / "link"))
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == "config dir outside repo root"
    assert seen == []


def test_config_dir_missing_rejected(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    seen: list[list[str]] = []
    env = _config_call(root, _child(WRITE_OUTPUT, seen), str(fake_repo / "nope"))
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == "config dir missing or not a directory"
    assert seen == []


def test_config_dir_plain_file_rejected(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    (fake_repo / "config" / "companies.json").write_text("{}")
    seen: list[list[str]] = []
    env = _config_call(root, _child(WRITE_OUTPUT, seen), str(fake_repo / "config" / "companies.json"))
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == "config dir missing or not a directory"
    assert seen == []


def test_existing_work_root_message_unchanged(tmp_path: Path, fake_repo: Path) -> None:
    root = _work(tmp_path)
    outside = tmp_path / "outside.json"
    outside.write_text("{}")
    seen: list[list[str]] = []
    args = {"--input": str(outside), "--output": str(root / "out.json")}
    env = _call(root, _child(WRITE_OUTPUT, seen), args, ALLOWED)
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == f"path outside work root: {outside}"
    assert seen == []


def test_resolve_work_dir_accepts_dir_under_root(tmp_path: Path) -> None:
    root = _work(tmp_path)
    (root / "data").mkdir()
    assert resolve_work_dir(str(root / "data"), root) == (root / "data").resolve()


def test_resolve_work_dir_rejects_escape(tmp_path: Path) -> None:
    root = _work(tmp_path)
    with pytest.raises(_Rejected, match="path outside work root"):
        resolve_work_dir(str(tmp_path), root)
    with pytest.raises(_Rejected, match="path outside work root"):
        resolve_work_dir(os.path.join(os.pardir, "x"), root)
