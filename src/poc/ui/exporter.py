"""Export selected jobs to JSON file."""

import json
from collections.abc import Iterable
from dataclasses import dataclass, field
from pathlib import Path

from src.poc.ui.loader import Job


def ensure_work_dir(path: Path = Path("data/work/selected.json")) -> None:
    """Ensure the work directory exists. Create if needed.

    Args:
        path: Full path to output file (includes filename).
    """
    path.parent.mkdir(parents=True, exist_ok=True)


def export_jobs(
    jobs: list[Job],
    output_path: Path = Path("data/work/selected.json"),
) -> Path:
    """Export jobs to JSON file.

    Creates parent directory if needed. Always overwrites existing file.

    Args:
        jobs: List of Job dicts to export.
        output_path: Destination file path.

    Returns:
        The output_path (for chaining or verification).

    Raises:
        OSError: If directory creation or file write fails.
    """
    ensure_work_dir(output_path)

    with open(output_path, "w", encoding="utf-8") as f:
        json.dump(jobs, f, indent=2, ensure_ascii=False)

    return output_path


@dataclass(frozen=True)
class SelectResult:
    """Outcome of select_and_export: exported count, output path, and per-id warnings."""

    count: int
    path: Path
    warnings: list[str] = field(default_factory=list)


def _pick_jobs(jobs: list[Job], job_ids: Iterable[str]) -> tuple[list[Job], list[str]]:
    """Return the jobs whose ids were requested, in jobs order, plus not-found warnings."""
    wanted = set(job_ids)
    picked: list[Job] = []
    found: set[str] = set()
    for job in jobs:
        if job["id"] in wanted:
            found.add(job["id"])
            if "description" not in job:
                job["description"] = None
            picked.append(job)
    warnings = [f"job not found: {jid}" for jid in sorted(wanted - found)]
    return picked, warnings


def select_and_export(
    jobs: list[Job],
    job_ids: Iterable[str],
    output_path: Path = Path("data/work/selected.json"),
) -> SelectResult:
    """Write the requested jobs to output_path; skips the write when nothing matches."""
    picked, warnings = _pick_jobs(jobs, job_ids)
    if picked:
        export_jobs(picked, output_path)
    return SelectResult(count=len(picked), path=output_path, warnings=warnings)
