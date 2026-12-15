import asyncio
import contextlib
import sys
from collections.abc import Awaitable, Callable, Mapping
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from time import perf_counter
from typing import Literal

from ats_mcp.envelope import Envelope, ErrorCode, ErrorInfo, LogLevel, LogRecord, Meta, Result

REPO_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_WORK_ROOT = REPO_ROOT / "data" / "work"
DEFAULT_TIMEOUT_S = 600.0
MAX_STREAM_BYTES = 4 * 1024 * 1024
DEFAULT_LOG_LEVEL: LogLevel = "info"
OUTPUT_FLAG = "--output"

FlagKind = Literal["int", "str", "bool", "input_path", "output_path", "output_dir", "config_dir"]
Runner = Callable[[list[str]], Awaitable[asyncio.subprocess.Process]]

_LEVEL_RANK: dict[str, int] = {"error": 0, "warn": 1, "info": 2, "debug": 3, "trace": 4}
_READ_CHUNK = 64 * 1024


class _Rejected(Exception):
    def __init__(self, code: ErrorCode, message: str) -> None:
        super().__init__(message)
        self.code = code


@dataclass(frozen=True)
class _Run:
    exit_code: int | None
    killed: bool
    stdout: str
    stderr: str
    stdout_cut: bool
    stderr_cut: bool


async def _spawn_module(argv: list[str]) -> asyncio.subprocess.Process:
    return await asyncio.create_subprocess_exec(
        sys.executable,
        "-m",
        *argv,
        stdin=asyncio.subprocess.DEVNULL,
        stdout=asyncio.subprocess.PIPE,
        stderr=asyncio.subprocess.PIPE,
    )


def _log(level: LogLevel, target: str, message: str, **fields: str | int) -> LogRecord:
    return LogRecord(
        ts=datetime.now(UTC),
        level=level,
        target=target,
        message=message,
        fields=dict(fields) or None,
    )


def _lines(text: str) -> list[str]:
    return [line.strip() for line in text.splitlines() if line.strip()]


def _ms(started: float) -> int:
    return int((perf_counter() - started) * 1000)


def _resolve_under(value: str, root: Path) -> Path:
    candidate = Path(value)
    if not candidate.is_absolute():
        candidate = REPO_ROOT / candidate
    resolved = candidate.resolve()
    if not resolved.is_relative_to(root):
        raise _Rejected("bad_arguments", f"path outside work root: {value}")
    return resolved


def resolve_work_dir(value: str, root: Path) -> Path:
    return _resolve_under(value, root.resolve())


def _resolve_config_dir(value: str) -> Path:
    candidate = Path(value)
    if not candidate.is_absolute():
        candidate = REPO_ROOT / candidate
    resolved = candidate.resolve()
    if not resolved.is_relative_to(REPO_ROOT):
        raise _Rejected("bad_arguments", "config dir outside repo root")
    if not resolved.is_dir():
        raise _Rejected("bad_arguments", "config dir missing or not a directory")
    return resolved


def _flag_argv(flag: str, kind: FlagKind, value: str, root: Path) -> list[str]:
    if kind == "config_dir":
        return [flag, str(_resolve_config_dir(value))]
    if kind == "int":
        try:
            int(value)
        except ValueError:
            raise _Rejected("bad_arguments", f"{flag} must be an integer") from None
        return [flag, value]
    if kind == "str":
        return [flag, value]
    if kind == "bool":
        if value not in ("true", "false"):
            raise _Rejected("bad_arguments", f"{flag} must be true or false")
        # false emits nothing; a paired negative flag (e.g. --no-headless) carries the other state
        return [flag] if value == "true" else []
    path = _resolve_under(value, root)
    if kind == "input_path" and not path.is_file():
        raise _Rejected("bad_arguments", f"input file missing: {value}")
    return [flag, str(path)]


def _build_argv(
    module: str,
    args: Mapping[str, str],
    allowed: Mapping[str, FlagKind],
    root: Path,
) -> tuple[list[str], Path, bool]:
    argv = [module]
    output: Path | None = None
    is_dir = False
    for flag, value in args.items():
        kind = allowed.get(flag)
        if kind is None:
            raise _Rejected("bad_arguments", f"unknown flag: {flag}")
        if value.startswith("-"):
            raise _Rejected("bad_arguments", f"value for {flag} starts with '-'")
        argv += _flag_argv(flag, kind, value, root)
        if kind in ("output_path", "output_dir"):
            output = _resolve_under(value, root)
            is_dir = kind == "output_dir"
    if output is None:
        raise _Rejected("bad_arguments", f"{OUTPUT_FLAG} is required as output_path")
    return argv, output, is_dir


def _target(output: Path, is_dir: bool, output_name: str | None) -> Path:
    if not is_dir:
        if output_name is not None:
            raise _Rejected("bad_arguments", "output_name needs an output_dir flag")
        return output
    if output_name is None:
        raise _Rejected("bad_arguments", "output_name is required with output_dir")
    if output_name in {"", ".", ".."} or Path(output_name).name != output_name:
        raise _Rejected("bad_arguments", f"invalid output_name: {output_name}")
    return output / output_name


async def _capture(stream: asyncio.StreamReader) -> tuple[bytes, bool]:
    kept = bytearray()
    total = 0
    while chunk := await stream.read(_READ_CHUNK):
        total += len(chunk)
        if len(kept) < MAX_STREAM_BYTES:
            kept += chunk[: MAX_STREAM_BYTES - len(kept)]
    return bytes(kept), total > MAX_STREAM_BYTES


async def _execute(argv: list[str], runner: Runner, timeout_s: float) -> _Run:
    proc = await runner(argv)
    if proc.stdout is None or proc.stderr is None:
        raise RuntimeError("runner must pipe stdout and stderr")
    out_task = asyncio.create_task(_capture(proc.stdout))
    err_task = asyncio.create_task(_capture(proc.stderr))
    killed = False
    try:
        async with asyncio.timeout(timeout_s):
            await asyncio.gather(out_task, err_task, proc.wait())
    except TimeoutError:
        killed = True
    finally:
        if proc.returncode is None:
            with contextlib.suppress(ProcessLookupError):
                proc.kill()
        # reap after kill so the child leaves the process table, not just stops returning
        await proc.wait()
        await asyncio.gather(out_task, err_task, return_exceptions=True)
    if killed:
        return _Run(None, True, "", "", False, False)
    out, out_cut = out_task.result()
    err, err_cut = err_task.result()
    return _Run(
        proc.returncode,
        False,
        out.decode(errors="replace"),
        err.decode(errors="replace"),
        out_cut,
        err_cut,
    )


def _stream_records(stream: str, text: str, cut: bool) -> list[LogRecord]:
    records = [_log("trace", "mcp::python", line, stream=stream) for line in _lines(text)]
    if cut:
        records.append(_log("warn", "mcp::python", f"{stream} cut at {MAX_STREAM_BYTES} bytes", stream=stream))
    return records


def _filter(records: list[LogRecord], log_level: str) -> list[LogRecord]:
    limit = _LEVEL_RANK.get(log_level, _LEVEL_RANK[DEFAULT_LOG_LEVEL])
    return [r for r in records if r.level == "error" or _LEVEL_RANK[r.level] <= limit]


def _failure(
    tool: str,
    code: ErrorCode,
    message: str,
    records: list[LogRecord],
    log_level: str,
    started: float,
    exit_code: int | None,
) -> Envelope:
    return Envelope(
        tool=tool,
        ok=False,
        result=None,
        error=ErrorInfo(code=code, message=message),
        log=_filter(records, log_level),
        meta=Meta(duration_ms=_ms(started), exit_code=exit_code),
    )


async def run_tool(
    tool: str,
    module: str,
    args: Mapping[str, str],
    *,
    allowed: Mapping[str, FlagKind],
    log_level: str = DEFAULT_LOG_LEVEL,
    runner: Runner = _spawn_module,
    work_root: Path = DEFAULT_WORK_ROOT,
    timeout_s: float = DEFAULT_TIMEOUT_S,
    output_name: str | None = None,
) -> Envelope:
    """Run one allow-listed POC module and return its response envelope."""
    started = perf_counter()
    records = [_log("info", "mcp::server", f"running {tool}")]
    try:
        if log_level not in _LEVEL_RANK:
            raise _Rejected("bad_arguments", f"unknown log_level: {log_level}")
        argv, base, is_dir = _build_argv(module, args, allowed, work_root.resolve())
        output = _target(base, is_dir, output_name)
        records.append(_log("debug", "mcp::wrapper", "argv", argv=" ".join(argv)))
        run = await _execute(argv, runner, timeout_s)
    except _Rejected as exc:
        return _failure(tool, exc.code, str(exc), records, log_level, started, None)
    except Exception as exc:
        return _failure(tool, "internal", f"{type(exc).__name__}: {exc}", records, log_level, started, None)

    if run.killed:
        message = f"timed out after {timeout_s:g}s"
        records.append(_log("debug", "mcp::wrapper", "killed", killed=1))
        records.append(_log("warn", "mcp::wrapper", message))
        return _failure(tool, "timeout", message, records, log_level, started, None)

    records.extend(_stream_records("stdout", run.stdout, run.stdout_cut))
    records.extend(_stream_records("stderr", run.stderr, run.stderr_cut))
    if run.exit_code is not None:
        records.append(_log("debug", "mcp::wrapper", "exited", exit_code=run.exit_code))
    stderr_lines = _lines(run.stderr)

    if run.exit_code != 0:
        message = f"exit {run.exit_code}"
        records.append(_log("error", "mcp::python", stderr_lines[0] if stderr_lines else message))
        return _failure(tool, "command_failed", message, records, log_level, started, run.exit_code)

    if not output.is_file():
        message = f"output file missing: {output.name}"
        records.append(_log("error", "mcp::python", stderr_lines[0] if stderr_lines else message))
        return _failure(tool, "command_failed", message, records, log_level, started, 0)

    stdout_lines = _lines(run.stdout)
    return Envelope(
        tool=tool,
        ok=True,
        result=Result(summary=stdout_lines[-1] if stdout_lines else f"{tool} done", output_path=str(output)),
        error=None,
        log=_filter(records, log_level),
        meta=Meta(duration_ms=_ms(started), exit_code=0),
    )
