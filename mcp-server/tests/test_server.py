import argparse
import asyncio
import importlib
from pathlib import Path

import pytest

from ats_mcp import queries, server
from ats_mcp import tools as mcp_tools
from ats_mcp.tools import ALLOWED_BATCH, ALLOWED_CRAWL_LIST, ALLOWED_DETAILS, BATCH_MODULE, DETAILS_MODULE, LIST_MODULE
from ats_mcp.wrapper import REPO_ROOT, _resolve_config_dir, resolve_work_dir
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
    monkeypatch.setenv(queries.DB_PATH_ENV, str(path))
    return path


def test_db_path_defaults_when_env_unset(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv(queries.DB_PATH_ENV, raising=False)
    assert queries._db_path() == "data/ats_playground.db"


def test_db_path_reads_env(db_path: Path) -> None:
    assert queries._db_path() == str(db_path)


def test_get_stats_empty_db(db_path: Path) -> None:
    assert queries.get_stats() == {"job_count": 0, "avg_score": 0}


def test_get_stats_count_and_average(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Dev", 80.0), ("j2", "Java Dev", 60.0)])

    assert queries.get_stats() == {"job_count": 2, "avg_score": 70.0}


def test_query_jobs_matches_keyword(db_path: Path) -> None:
    _seed(db_path, [("j1", "Senior Python Developer", 85.0), ("j2", "Java Engineer", 90.0)])

    results = queries.query_jobs("python")

    assert [r["job_id"] for r in results] == ["j1"]


def test_query_jobs_min_score_filters(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Developer", 50.0), ("j2", "Python Engineer", 90.0)])

    results = queries.query_jobs("python", min_score=75)

    assert [r["job_id"] for r in results] == ["j2"]


def test_query_jobs_no_match_returns_empty(db_path: Path) -> None:
    _seed(db_path, [("j1", "Python Developer", 80.0)])

    assert queries.query_jobs("haskell") == []


def test_query_jobs_empty_db_returns_empty(db_path: Path) -> None:
    assert queries.query_jobs("python") == []


def test_lists_all_nine_tools() -> None:
    tools = asyncio.run(server.mcp.list_tools())

    assert sorted(t.name for t in tools) == [
        "batch_processor",
        "crawl_details",
        "crawl_list",
        "crawl_list_cancel",
        "crawl_list_status",
        "get_stats",
        "list_jobs",
        "query_jobs",
        "select_jobs",
    ]


@pytest.mark.parametrize("name", ["crawl_list_status", "crawl_list_cancel"])
def test_job_tools_take_only_required_job_id(name: str) -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    schema = tools[name].input_schema

    assert set(schema["properties"]) == {"job_id"}
    assert schema["required"] == ["job_id"]
    assert not (tools[name].meta or {}).get("ats/allowedFlags")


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
        advertised = {f: k for f, k in table.items() if f not in SERVER_COMPUTED_FLAGS}
        entries = (tools[name].meta or {})["ats/allowedFlags"]
        assert [e["flag"] for e in entries] == list(advertised.keys())
        assert [e["kind"] for e in entries] == list(advertised.values())
        assert {e["flag"] for e in entries if e["required"]} == EXPECTED_REQUIRED[name]


EXPECTED_REQUIRED: dict[str, set[str]] = {
    "crawl_list": set(),
    "crawl_details": {"--input"},
    "batch_processor": set(),
}


def _cli_parser(monkeypatch: pytest.MonkeyPatch, module_name: str) -> argparse.ArgumentParser:
    captured: dict[str, argparse.ArgumentParser] = {}

    class _Captured(Exception):
        pass

    def _capture(self: argparse.ArgumentParser, *_args: object, **_kwargs: object) -> None:
        captured["parser"] = self
        raise _Captured

    monkeypatch.setattr(argparse.ArgumentParser, "parse_args", _capture)
    with pytest.raises(_Captured):
        importlib.import_module(module_name).main()
    return captured["parser"]


@pytest.mark.parametrize(
    ("tool", "module"),
    [("crawl_list", LIST_MODULE), ("crawl_details", DETAILS_MODULE), ("batch_processor", BATCH_MODULE)],
)
def test_meta_required_and_flags_match_cli_argparse(monkeypatch: pytest.MonkeyPatch, tool: str, module: str) -> None:
    parser = _cli_parser(monkeypatch, module)
    cli_required = {opt for a in parser._actions if a.required for opt in a.option_strings}
    cli_flags = {opt for a in parser._actions for opt in a.option_strings}
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    entries = (tools[tool].meta or {})["ats/allowedFlags"]

    assert {e["flag"] for e in entries if e["required"]} == cli_required - SERVER_COMPUTED_FLAGS
    assert {e["flag"] for e in entries} <= cli_flags


def test_defaults_resolve_to_server_roots() -> None:
    defaults = mcp_tools.DEFAULTS["crawl_list"]
    assert _resolve_config_dir(defaults["--config-dir"]) == mcp_tools.CONFIG_DIR
    assert resolve_work_dir(defaults["--output-dir"], mcp_tools.WORK_ROOT) == mcp_tools.WORK_ROOT
    assert defaults["--timeout-ms"] == 30000


def test_batch_input_path_default_resolves_under_repo_root() -> None:
    default = mcp_tools.DEFAULTS["batch_processor"]["--input-path"]
    assert (REPO_ROOT / default).resolve().is_relative_to(REPO_ROOT.resolve())


def test_new_flags_in_flags_meta_with_kinds() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    entries = {e["flag"]: e for e in (tools["batch_processor"].meta or {})["ats/allowedFlags"]}
    details = {e["flag"]: e for e in (tools["crawl_details"].meta or {})["ats/allowedFlags"]}

    assert entries["--input-path"]["kind"] == "input_path"
    assert entries["--input-path"]["default"] == "data/work/details_test.json"
    assert entries["--min-sections-for-real-jd"]["kind"] == "int"
    assert entries["--min-description-chars"]["kind"] == "int"
    assert entries["--fallback-min-section-confidence"]["kind"] == "str"
    assert "default" not in entries["--min-sections-for-real-jd"]
    assert details["--timeout-ms"]["kind"] == "int"
    assert "default" not in details["--timeout-ms"]
    assert "--log-level" not in entries and "--log-level" not in details


def test_crawl_list_force_flag_is_bool_without_default() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    crawl_list = {e["flag"]: e for e in (tools["crawl_list"].meta or {})["ats/allowedFlags"]}

    assert crawl_list["--force"]["kind"] == "bool"
    assert crawl_list["--force"]["required"] is False
    assert "default" not in crawl_list["--force"]
    assert "--force" in ALLOWED_CRAWL_LIST
    assert ALLOWED_CRAWL_LIST["--force"] == "bool"


def test_log_level_absent_from_all_allowed_tables() -> None:
    for table in (ALLOWED_CRAWL_LIST, ALLOWED_DETAILS, ALLOWED_BATCH):
        assert "--log-level" not in table


def test_allowed_flags_meta_absent_on_query_and_stats_tools() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}

    for name in ("query_jobs", "get_stats"):
        assert not (tools[name].meta or {}).get("ats/allowedFlags")


def test_allowed_flags_not_in_crawl_details_input_schema() -> None:
    tools = {t.name: t for t in asyncio.run(server.mcp.list_tools())}
    schema = tools["crawl_details"].input_schema

    assert set(schema["properties"]) == {"input", "max_jobs", "timeout_ms", "log_level", "output_dir", "config_dir"}
    assert "ats/allowedFlags" not in schema


# Allowlisted for the CLI but not exposed as tool parameters.
ALLOWLIST_ONLY_FLAGS: dict[str, set[str]] = {}
PARAM_FOR_FLAG = {
    "--company": "company",
    "--headless": "headless",
    "--no-headless": "headless",
    "--force": "force",
    "--timeout-ms": "timeout_ms",
    "--output-dir": "output_dir",
    "--config-dir": "config_dir",
    "--input": "input",
    "--input-path": "input_path",
    "--max-jobs": "max_jobs",
    "--min-sections-for-real-jd": "min_sections_for_real_jd",
    "--min-description-chars": "min_description_chars",
    "--fallback-min-section-confidence": "fallback_min_section_confidence",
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
        flag_params = {
            PARAM_FOR_FLAG[f]
            for f in table
            if f not in SERVER_COMPUTED_FLAGS and f not in ALLOWLIST_ONLY_FLAGS.get(name, set())
        }
        assert schema_params == flag_params | DIR_PARAMS_NOT_FORWARDED.get(name, set()), name


class _ArgsCaptured(Exception):
    pass


def _capture_args(monkeypatch: pytest.MonkeyPatch) -> dict[str, str]:
    captured: dict[str, str] = {}

    async def _stub(tool: str, module: str, args: dict[str, str], **kwargs: object) -> None:
        captured.update(args)
        raise _ArgsCaptured

    monkeypatch.setattr(mcp_tools, "run_tool", _stub)
    return captured


def test_batch_forwards_threshold_flags_only_when_set(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    source = tmp_path / "details.json"
    source.write_text("[]")
    captured = _capture_args(monkeypatch)
    monkeypatch.setattr(mcp_tools, "WORK_ROOT", tmp_path)

    with pytest.raises(_ArgsCaptured):
        asyncio.run(
            mcp_tools.batch_processor(
                str(source),
                min_sections_for_real_jd=3,
                min_description_chars=500,
                fallback_min_section_confidence="0.5",
            )
        )
    assert captured["--min-sections-for-real-jd"] == "3"
    assert captured["--min-description-chars"] == "500"
    assert captured["--fallback-min-section-confidence"] == "0.5"

    captured.clear()
    with pytest.raises(_ArgsCaptured):
        asyncio.run(mcp_tools.batch_processor(str(source)))
    assert "--min-sections-for-real-jd" not in captured
    assert "--min-description-chars" not in captured
    assert "--fallback-min-section-confidence" not in captured


def test_crawl_details_forwards_timeout_ms_only_when_set(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    listing = tmp_path / "listing.json"
    listing.write_text("[]")
    captured = _capture_args(monkeypatch)
    monkeypatch.setattr(mcp_tools, "WORK_ROOT", tmp_path)

    with pytest.raises(_ArgsCaptured):
        asyncio.run(mcp_tools.crawl_details(str(listing), timeout_ms=4321))
    assert captured["--timeout-ms"] == "4321"

    captured.clear()
    with pytest.raises(_ArgsCaptured):
        asyncio.run(mcp_tools.crawl_details(str(listing)))
    assert "--timeout-ms" not in captured


def test_config_dir_kind_is_config_dir_on_all_tools() -> None:
    assert ALLOWED_CRAWL_LIST["--config-dir"] == "config_dir"
    assert ALLOWED_DETAILS["--config-dir"] == "config_dir"
    assert ALLOWED_BATCH["--config-dir"] == "config_dir"


def test_output_flag_kinds_match_tables() -> None:
    assert ALLOWED_DETAILS["--output"] == "output_path"
    assert ALLOWED_BATCH["--output-json"] == "output_path"
    assert ALLOWED_CRAWL_LIST["--output-dir"] == "output_dir"
