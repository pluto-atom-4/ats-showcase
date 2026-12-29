import json
from collections.abc import Callable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, NamedTuple

from ats_mcp.envelope import Envelope, ErrorInfo, LogRecord, Meta, Result
from ats_mcp.jobs import JobLimitError, JobRegistry, JobState, Recorder, Work
from ats_mcp.wrapper import (
    DEFAULT_WORK_ROOT,
    REPO_ROOT,
    FlagKind,
    _Rejected,
    _resolve_config_dir,
    resolve_work_dir,
    run_tool,
)
from src.poc.tweak.common import load_all_company_configs

WORK_ROOT = DEFAULT_WORK_ROOT
CONFIG_DIR = REPO_ROOT / "config"
DETAILS_MODULE = "src.poc.tweak.crawl_details"
BATCH_MODULE = "src.poc.tweak.batch_processor"
LIST_MODULE = "src.poc.tweak.crawl_list"

_REGISTRY = JobRegistry()
_JOB_OUT_DIRS: dict[str, str] = {}

ALLOWED_DETAILS: dict[str, FlagKind] = {
    "--input": "input_path",
    "--max-jobs": "int",
    "--output": "output_path",
    "--config-dir": "config_dir",
    "--timeout-ms": "int",
}
ALLOWED_BATCH: dict[str, FlagKind] = {
    "--input-path": "input_path",
    "--company": "str",
    "--output-json": "output_path",
    "--config-dir": "config_dir",
    "--min-sections-for-real-jd": "int",
    "--min-description-chars": "int",
    # no float FlagKind; passed through as str and parsed by the CLI
    "--fallback-min-section-confidence": "str",
}

ALLOWED_CRAWL_LIST: dict[str, FlagKind] = {
    "--company": "str",
    "--headless": "bool",
    "--no-headless": "bool",
    "--timeout-ms": "int",
    "--output-dir": "output_dir",
    "--config-dir": "config_dir",
    "--force": "bool",
}

TOOL_FLAGS: dict[str, dict[str, FlagKind]] = {
    "crawl_list": ALLOWED_CRAWL_LIST,
    "crawl_details": ALLOWED_DETAILS,
    "batch_processor": ALLOWED_BATCH,
}

# Server-computed flags are not advertised; the CLI still requires --output, the TUI cannot supply it.
SERVER_COMPUTED_FLAGS: frozenset[str] = frozenset({"--output", "--output-json"})

# Mirrors CLI argparse required=True, minus SERVER_COMPUTED_FLAGS.
REQUIRED: dict[str, frozenset[str]] = {
    "crawl_list": frozenset(),
    "crawl_details": frozenset({"--input"}),
    "batch_processor": frozenset(),
}

# Server-applied values only (see tools.py bodies); CLI-only defaults are not listed.
DEFAULTS: dict[str, dict[str, Any]] = {
    "crawl_list": {
        "--config-dir": CONFIG_DIR.relative_to(REPO_ROOT).as_posix(),
        "--output-dir": WORK_ROOT.relative_to(REPO_ROOT).as_posix(),
        "--timeout-ms": 30000,
    },
    "crawl_details": {"--config-dir": CONFIG_DIR.relative_to(REPO_ROOT).as_posix()},
    "batch_processor": {
        "--config-dir": CONFIG_DIR.relative_to(REPO_ROOT).as_posix(),
        "--input-path": "data/work/details_test.json",
    },
}


def flags_meta(tool: str) -> dict[str, Any]:
    entries: list[dict[str, Any]] = []
    for flag, kind in TOOL_FLAGS[tool].items():
        if flag in SERVER_COMPUTED_FLAGS:
            continue
        entry: dict[str, Any] = {"flag": flag, "kind": kind, "required": flag in REQUIRED[tool]}
        if flag in DEFAULTS[tool]:
            entry["default"] = DEFAULTS[tool][flag]
        entries.append(entry)
    return {"ats/allowedFlags": entries}


Entries = list[dict[str, Any]]


def _company_key(company: str, config_dir: Path) -> str | None:
    try:
        merged = load_all_company_configs(str(config_dir))
    except (OSError, ValueError):
        return None
    wanted = company.strip().lower()
    for key, cfg in merged.items():
        name = str(cfg.get("name", "")) if isinstance(cfg, dict) else ""
        if wanted in {key.lower(), name.strip().lower()}:
            return str(key)
    return None


def _bad_arguments(tool: str, message: str) -> Envelope:
    return Envelope(
        tool=tool,
        ok=False,
        result=None,
        error=ErrorInfo(code="bad_arguments", message=message),
        log=[],
        meta=Meta(duration_ms=0, exit_code=None),
    )


def _detail_counts(entries: Entries) -> dict[str, int]:
    return {"jobs": len(entries), "enriched": sum(1 for e in entries if e.get("description"))}


def _batch_counts(entries: Entries) -> dict[str, int]:
    return {
        "jobs": len(entries),
        "sections": sum(e["sections_detected"] for e in entries),
        "requirements": sum(len(e["requirements"]) for e in entries),
        "skills": sum(len(e["skills"]) for e in entries),
        "technologies": sum(len(e["technologies"]) for e in entries),
    }


def _list_counts(entries: Entries) -> dict[str, int]:
    return {"jobs": len(entries)}


def _summarize(env: Envelope, count: Callable[[Entries], dict[str, int]]) -> Envelope:
    if env.result is None or env.result.output_path is None:
        return env
    try:
        entries: Entries = json.loads(Path(env.result.output_path).read_text())
    except (OSError, ValueError) as exc:
        return Envelope(
            tool=env.tool,
            ok=False,
            result=None,
            error=ErrorInfo(code="command_failed", message=f"unreadable output: {exc}"),
            log=env.log,
            meta=env.meta,
        )
    counts = count(entries)
    summary = f"{env.tool}: " + ", ".join(f"{k}={v}" for k, v in counts.items())
    result = Result(summary=summary, counts=counts, output_path=env.result.output_path)
    return Envelope(tool=env.tool, ok=True, result=result, error=None, log=env.log, meta=env.meta)


async def crawl_details(
    input: str,
    max_jobs: int | None = None,
    timeout_ms: int | None = None,
    log_level: str = "info",
    output_dir: str | None = None,
    config_dir: str | None = None,
) -> Envelope:
    """Fetch job detail pages for a listing JSON inside the work root."""
    try:
        base = WORK_ROOT if output_dir is None else resolve_work_dir(output_dir, WORK_ROOT)
        cfg_dir = CONFIG_DIR if config_dir is None else _resolve_config_dir(config_dir)
    except _Rejected as exc:
        return _bad_arguments("crawl_details", str(exc))
    output = base / f"{Path(input).stem}_details.json"
    args = {"--input": input, "--output": str(output), "--config-dir": str(cfg_dir)}
    if max_jobs is not None:
        args["--max-jobs"] = str(max_jobs)
    if timeout_ms is not None:
        args["--timeout-ms"] = str(timeout_ms)
    env = await run_tool(
        "crawl_details",
        DETAILS_MODULE,
        args,
        allowed=ALLOWED_DETAILS,
        log_level=log_level,
        work_root=WORK_ROOT,
    )
    return _summarize(env, _detail_counts)


async def batch_processor(
    input_path: str,
    company: str | None = None,
    min_sections_for_real_jd: int | None = None,
    min_description_chars: int | None = None,
    fallback_min_section_confidence: str | None = None,
    log_level: str = "info",
    output_dir: str | None = None,
    config_dir: str | None = None,
) -> Envelope:
    """Run the batch processor over a details JSON inside the work root."""
    try:
        base = WORK_ROOT if output_dir is None else resolve_work_dir(output_dir, WORK_ROOT)
        cfg_dir = CONFIG_DIR if config_dir is None else _resolve_config_dir(config_dir)
    except _Rejected as exc:
        return _bad_arguments("batch_processor", str(exc))
    if company is not None and _company_key(company, cfg_dir) is None:
        return _bad_arguments("batch_processor", f"company not in config: {company}")
    output = base / f"{Path(input_path).stem}_results.json"
    args = {"--input-path": input_path, "--output-json": str(output), "--config-dir": str(cfg_dir)}
    if company is not None:
        args["--company"] = company
    if min_sections_for_real_jd is not None:
        args["--min-sections-for-real-jd"] = str(min_sections_for_real_jd)
    if min_description_chars is not None:
        args["--min-description-chars"] = str(min_description_chars)
    if fallback_min_section_confidence is not None:
        args["--fallback-min-section-confidence"] = str(fallback_min_section_confidence)
    env = await run_tool(
        "batch_processor",
        BATCH_MODULE,
        args,
        allowed=ALLOWED_BATCH,
        log_level=log_level,
        work_root=WORK_ROOT,
    )
    return _summarize(env, _batch_counts)


async def _crawl_one(
    key: str, out_dir: str, cfg_dir: Path, *, headless: bool, timeout_ms: int, log_level: str, force: bool = False
) -> Envelope:
    args = {
        "--company": key,
        "--output-dir": out_dir,
        "--config-dir": str(cfg_dir),
        "--timeout-ms": str(timeout_ms),
        ("--headless" if headless else "--no-headless"): "true",
    }
    if force:
        args["--force"] = "true"
    env = await run_tool(
        "crawl_list",
        LIST_MODULE,
        args,
        allowed=ALLOWED_CRAWL_LIST,
        log_level=log_level,
        work_root=WORK_ROOT,
        output_name=f"{key}_jobs.json",
    )
    return _summarize(env, _list_counts)


class _CrawlTally(NamedTuple):
    counts: dict[str, int]
    files: list[str]
    failed: list[dict[str, Any]]


def _tally_crawl(out_dir: str, total: int, runs: list[tuple[str, Envelope]]) -> _CrawlTally:
    failed = [
        {"company": key, "code": env.error.code, "message": env.error.message, "exit_code": env.meta.exit_code}
        for key, env in runs
        if env.error is not None
    ]
    jobs = sum(env.result.counts.get("jobs", 0) for _, env in runs if env.result is not None)
    files = [str(Path(out_dir) / f"{key}_jobs.json") for key, env in runs if env.error is None]
    files = [path for path in files if Path(path).exists()]
    counts = {"companies": total, "done": len(runs), "jobs": jobs, "failed": len(failed)}
    return _CrawlTally(counts, files, failed)


def _failure_detail(failed: list[dict[str, Any]]) -> str:
    return ", ".join(
        f"{f['company']}: exit {f['exit_code']}" if f["exit_code"] else f"{f['company']}: {f['code']}" for f in failed
    )


def _job_envelope(tool: str, job_id: str, job: JobState, out_dir: str) -> Envelope:
    runs: list[tuple[str, Envelope]] = list(job.results)
    tally = _tally_crawl(out_dir, job.total, runs)
    log = [record for _, env in runs for record in env.log]
    duration = sum(env.meta.duration_ms for _, env in runs)
    seen = f"{len(runs)} of {job.total} companies"
    if job.status == "done":
        summary = f"crawl_list: companies={job.total}, jobs={tally.counts['jobs']}"
        if tally.failed:
            log.append(
                LogRecord(
                    ts=datetime.now(UTC),
                    level="warn",
                    target="mcp::server",
                    message=f"{len(tally.failed)} of {job.total} companies failed: {_failure_detail(tally.failed)}",
                )
            )
    elif job.status == "running":
        summary = f"crawl_list: running, done={len(runs)} of {job.total}"
    elif job.status == "cancelled":
        summary = f"crawl_list: cancelled after {seen}"
    else:
        summary = f"crawl_list: failed after {seen}: {job.reason or 'unknown error'}"
    result = Result.model_validate(
        {
            "summary": summary,
            "counts": tally.counts,
            "output_path": out_dir,
            "files": tally.files,
            "job_id": job_id,
            "status": job.status,
            "failed": tally.failed,
        }
    )
    return Envelope(
        tool=tool,
        ok=True,
        result=result,
        error=None,
        log=log,
        meta=Meta(duration_ms=duration, exit_code=0),
    )


def _crawl_all_work(
    keys: list[str],
    out_dir: str,
    cfg_dir: Path,
    *,
    headless: bool,
    timeout_ms: int,
    log_level: str,
    force: bool = False,
) -> Work:
    async def work(record: Recorder) -> None:
        for key in keys:
            env = await _crawl_one(
                key, out_dir, cfg_dir, headless=headless, timeout_ms=timeout_ms, log_level=log_level, force=force
            )
            record((key, env))

    return work


def _running_crawl_all() -> str | None:
    for job_id in list(_JOB_OUT_DIRS):
        job = _REGISTRY.get(job_id)
        if job is None:
            del _JOB_OUT_DIRS[job_id]
        elif job.status == "running":
            return job_id
    return None


async def crawl_list(
    company: str | None = None,
    headless: bool = True,
    timeout_ms: int = 30000,
    log_level: str = "info",
    output_dir: str | None = None,
    config_dir: str | None = None,
    force: bool = False,
) -> Envelope:
    """Crawl one company, or start an all-companies job (poll crawl_list_status). force=True re-crawls."""
    try:
        out_dir = str(WORK_ROOT) if output_dir is None else str(resolve_work_dir(output_dir, WORK_ROOT))
        cfg_dir = CONFIG_DIR if config_dir is None else _resolve_config_dir(config_dir)
    except _Rejected as exc:
        return _bad_arguments("crawl_list", str(exc))
    if company is not None:
        key = _company_key(company, cfg_dir)
        if key is None:
            return _bad_arguments("crawl_list", f"company not in config: {company}")
        return await _crawl_one(
            key, out_dir, cfg_dir, headless=headless, timeout_ms=timeout_ms, log_level=log_level, force=force
        )
    try:
        merged = load_all_company_configs(str(cfg_dir))
    except (OSError, ValueError) as exc:
        return _bad_arguments("crawl_list", f"config unreadable: {exc}")
    keys = [str(key) for key, cfg in merged.items() if isinstance(cfg, dict) and cfg.get("enabled", True)]
    if not keys:
        return _bad_arguments("crawl_list", "no enabled companies in config")
    running = _running_crawl_all()
    if running is not None:
        return _bad_arguments("crawl_list", f"crawl already running (job {running})")
    work = _crawl_all_work(
        keys, out_dir, cfg_dir, headless=headless, timeout_ms=timeout_ms, log_level=log_level, force=force
    )
    try:
        job_id = _REGISTRY.start(len(keys), work)
    except JobLimitError as exc:
        return _bad_arguments("crawl_list", str(exc))
    _JOB_OUT_DIRS[job_id] = out_dir
    counts = {"companies": len(keys), "done": 0, "jobs": 0, "failed": 0}
    result = Result.model_validate(
        {
            "summary": f"crawl_list: started job {job_id}",
            "counts": counts,
            "job_id": job_id,
            "status": "running",
        }
    )
    return Envelope(
        tool="crawl_list", ok=True, result=result, error=None, log=[], meta=Meta(duration_ms=0, exit_code=0)
    )


async def crawl_list_status(job_id: str) -> Envelope:
    """Report a crawl_list job: aggregate so far, final once the job has finished."""
    out_dir = _JOB_OUT_DIRS.get(job_id)
    job = _REGISTRY.get(job_id)
    if out_dir is None or job is None:
        return _bad_arguments("crawl_list_status", f"unknown job_id: {job_id}")
    return _job_envelope("crawl_list_status", job_id, job, out_dir)


async def crawl_list_cancel(job_id: str) -> Envelope:
    """Cancel a running crawl_list job; a finished job is left as it is and its status returned."""
    out_dir = _JOB_OUT_DIRS.get(job_id)
    job = _REGISTRY.get(job_id)
    if out_dir is None or job is None:
        return _bad_arguments("crawl_list_cancel", f"unknown job_id: {job_id}")
    _REGISTRY.cancel(job_id)
    return _job_envelope("crawl_list_cancel", job_id, job, out_dir)
