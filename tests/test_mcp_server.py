import asyncio
from pathlib import Path

import pytest

from src import mcp_server
from src.storage.assessment_store import AssessmentStore


def _seed(db_path: Path, rows: list[tuple[str, str, float]]) -> None:
    store = AssessmentStore(str(db_path))
    try:
        for job_id, title, score in rows:
            store.save_assessment(
                job_id=job_id,
                title=title,
                company="Acme",
                location="Remote",
                overall_score=score,
                tech_score=score,
                seniority_score=score,
                location_score=score,
                recommendations=[],
                summary=f"{title} summary",
                tokens_used=100,
                actual_cost=0.001,
            )
    finally:
        store._close_db()


@pytest.fixture
def db_path(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    path = tmp_path / "test.db"
    monkeypatch.setenv(mcp_server.DB_PATH_ENV, str(path))
    return path


def test_db_path_defaults_when_env_unset(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv(mcp_server.DB_PATH_ENV, raising=False)
    assert mcp_server._db_path() == "data/ats_playground.db"


def test_db_path_reads_env(db_path: Path) -> None:
    assert mcp_server._db_path() == str(db_path)


def test_get_stats_empty_db(db_path: Path) -> None:
    assert mcp_server.get_stats() == {"job_count": 0, "avg_score": 0}


def test_get_stats_count_and_average(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Dev", 80.0), ("j2", "Java Dev", 60.0)])

    assert mcp_server.get_stats() == {"job_count": 2, "avg_score": 70.0}


def test_query_jobs_matches_keyword(db_path: Path) -> None:
    _seed(db_path, [("j1", "Senior Python Developer", 85.0), ("j2", "Java Engineer", 90.0)])

    results = mcp_server.query_jobs("python")

    assert [r["job_id"] for r in results] == ["j1"]


def test_query_jobs_min_score_filters(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Developer", 50.0), ("j2", "Python Engineer", 90.0)])

    results = mcp_server.query_jobs("python", min_score=75)

    assert [r["job_id"] for r in results] == ["j2"]


def test_query_jobs_no_match_returns_empty(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Developer", 80.0)])

    assert mcp_server.query_jobs("haskell") == []


def test_query_jobs_empty_db_returns_empty(db_path: Path) -> None:
    assert mcp_server.query_jobs("python") == []


def test_exposes_only_read_only_tools() -> None:
    tools = asyncio.run(mcp_server.mcp.list_tools())

    assert sorted(t.name for t in tools) == ["get_stats", "query_jobs"]
