import asyncio
from pathlib import Path

import pytest

from ats_mcp import server
from ats_mcp.tools import ALLOWED_BATCH, ALLOWED_CRAWL_LIST, ALLOWED_DETAILS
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
    monkeypatch.setenv(server.DB_PATH_ENV, str(path))
    return path


def test_db_path_defaults_when_env_unset(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv(server.DB_PATH_ENV, raising=False)
    assert server._db_path() == "data/ats_playground.db"


def test_db_path_reads_env(db_path: Path) -> None:
    assert server._db_path() == str(db_path)


def test_get_stats_empty_db(db_path: Path) -> None:
    assert server.get_stats() == {"job_count": 0, "avg_score": 0}


def test_get_stats_count_and_average(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Dev", 80.0), ("j2", "Java Dev", 60.0)])

    assert server.get_stats() == {"job_count": 2, "avg_score": 70.0}


def test_query_jobs_matches_keyword(db_path: Path) -> None:
    _seed(db_path, [("j1", "Senior Python Developer", 85.0), ("j2", "Java Engineer", 90.0)])

    results = server.query_jobs("python")

    assert [r["job_id"] for r in results] == ["j1"]


def test_query_jobs_min_score_filters(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Developer", 50.0), ("j2", "Python Engineer", 90.0)])

    results = server.query_jobs("python", min_score=75)

    assert [r["job_id"] for r in results] == ["j2"]


def test_query_jobs_no_match_returns_empty(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Developer", 80.0)])

    assert server.query_jobs("haskell") == []


def test_query_jobs_empty_db_returns_empty(db_path: Path) -> None:
    assert server.query_jobs("python") == []


def test_lists_all_five_tools() -> None:
    tools = asyncio.run(server.mcp.list_tools())

    assert sorted(t.name for t in tools) == [
        "batch_processor",
        "crawl_details",
        "crawl_list",
        "get_stats",
        "query_jobs",
    ]


def test_log_level_exposed_only_on_crawl_tools() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}

    for name in ("crawl_list", "crawl_details", "batch_processor"):
        assert "log_level" in tools[name].input_schema["properties"]
    for name in ("query_jobs", "get_stats"):
        assert "log_level" not in tools[name].input_schema["properties"]


def test_allowed_flags_meta_matches_allowed_tables() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    tables = {
        "crawl_list": ALLOWED_CRAWL_LIST,
        "crawl_details": ALLOWED_DETAILS,
        "batch_processor": ALLOWED_BATCH,
    }

    for name, table in tables.items():
        entries = (tools[name].meta or {})["ats/allowedFlags"]
        assert [e["flag"] for e in entries] == list(table.keys())
        assert [e["kind"] for e in entries] == list(table.values())
        assert all(e["required"] is False for e in entries)


def test_allowed_flags_meta_absent_on_query_and_stats_tools() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}

    for name in ("query_jobs", "get_stats"):
        assert not (tools[name].meta or {}).get("ats/allowedFlags")


def test_allowed_flags_not_in_crawl_details_input_schema() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    schema = tools["crawl_details"].input_schema

    assert set(schema["properties"]) == {"input", "max_jobs", "log_level", "output_dir", "config_dir"}
    assert "ats/allowedFlags" not in schema


PARAM_FOR_FLAG = {
    "--company": "company",
    "--headless": "headless",
    "--no-headless": "headless",
    "--timeout-ms": "timeout_ms",
    "--output-dir": "output_dir",
    "--config-dir": "config_dir",
    "--input": "input",
    "--input-path": "input_path",
    "--max-jobs": "max_jobs",
}
SERVER_COMPUTED_FLAGS = {"--output", "--output-json"}
DIR_PARAMS_NOT_FORWARDED = {"crawl_details": {"output_dir"}, "batch_processor": {"output_dir"}}


def test_schema_params_agree_with_allowed_flags() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    tables = {
        "crawl_list": ALLOWED_CRAWL_LIST,
        "crawl_details": ALLOWED_DETAILS,
        "batch_processor": ALLOWED_BATCH,
    }

    for name, table in tables.items():
        schema_params = set(tools[name].input_schema["properties"]) - {"log_level"}
        flag_params = {PARAM_FOR_FLAG[f] for f in table if f not in SERVER_COMPUTED_FLAGS}
        assert schema_params == flag_params | DIR_PARAMS_NOT_FORWARDED.get(name, set()), name


def test_config_dir_kind_is_config_dir_on_all_tools() -> None:
    assert ALLOWED_CRAWL_LIST["--config-dir"] == "config_dir"
    assert ALLOWED_DETAILS["--config-dir"] == "config_dir"
    assert ALLOWED_BATCH["--config-dir"] == "config_dir"


def test_output_flag_kinds_match_tables() -> None:
    assert ALLOWED_DETAILS["--output"] == "output_path"
    assert ALLOWED_BATCH["--output-json"] == "output_path"
    assert ALLOWED_CRAWL_LIST["--output-dir"] == "output_dir"
