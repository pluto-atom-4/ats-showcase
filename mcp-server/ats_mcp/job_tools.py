from typing import Any

from ats_mcp.wrapper import DEFAULT_WORK_ROOT
from src.poc.ui.exporter import select_and_export
from src.poc.ui.loader import load_jobs


def list_jobs() -> dict[str, Any]:
    """List the jobs available for selection, with any loader warnings."""
    result = load_jobs(DEFAULT_WORK_ROOT)
    return {"jobs": result.jobs, "warnings": result.warnings}


def select_jobs(job_ids: list[str]) -> dict[str, Any]:
    """Write the jobs matching job_ids to selected.json in the work directory."""
    jobs = load_jobs(DEFAULT_WORK_ROOT)
    res = select_and_export(jobs.jobs, job_ids, DEFAULT_WORK_ROOT / "selected.json")
    return {"selected": res.count, "path": str(res.path), "warnings": jobs.warnings + res.warnings}
