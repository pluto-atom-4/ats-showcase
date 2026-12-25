from pathlib import Path
from typing import Any

from ats_mcp.wrapper import DEFAULT_WORK_ROOT
from src.poc.ui.exporter import select_and_export
from src.poc.ui.loader import load_jobs


def _list_jobs(root: Path) -> dict[str, Any]:
    result = load_jobs(root)
    return {"jobs": result.jobs, "warnings": result.warnings}


def _select_jobs(root: Path, job_ids: list[str]) -> dict[str, Any]:
    jobs = load_jobs(root)
    res = select_and_export(jobs.jobs, job_ids, root / "selected.json")
    return {"selected": res.count, "path": str(res.path), "warnings": jobs.warnings + res.warnings}


def list_jobs() -> dict[str, Any]:
    """List the jobs available for selection, with any loader warnings."""
    return _list_jobs(DEFAULT_WORK_ROOT)


def select_jobs(job_ids: list[str]) -> dict[str, Any]:
    """Write the jobs matching job_ids to selected.json in the work directory."""
    return _select_jobs(DEFAULT_WORK_ROOT, job_ids)
