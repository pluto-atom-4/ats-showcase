import os
from typing import Any

from src.storage.assessment_store import AssessmentStore

DB_PATH_ENV = "ATS_DB_PATH"
DEFAULT_DB_PATH = "data/ats_playground.db"


def _db_path() -> str:
    return os.environ.get(DB_PATH_ENV, DEFAULT_DB_PATH)


def query_jobs(keyword: str, min_score: int = 0) -> list[dict[str, Any]]:
    """Search assessed jobs by keyword, returning those scoring at least min_score."""
    store = AssessmentStore(_db_path())
    try:
        return store.search_by_keyword(keyword, min_score=min_score)
    finally:
        store.close()


def get_stats() -> dict[str, Any]:
    """Return the number of assessed jobs and their average overall score."""
    store = AssessmentStore(_db_path())
    try:
        stats = store.get_stats()
    finally:
        store.close()
    return {
        "job_count": stats.get("total_assessments", 0),
        "avg_score": stats.get("avg_score", 0),
    }
