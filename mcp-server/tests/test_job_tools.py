import json
from pathlib import Path

import pytest

from ats_mcp import job_tools, server


def _job(job_id: str) -> dict[str, str]:
    return {"id": job_id, "title": f"Dev {job_id}", "company": "Acme", "location": "Remote", "status": "new"}


@pytest.fixture
def work_root(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    monkeypatch.setattr(job_tools, "DEFAULT_WORK_ROOT", tmp_path)
    (tmp_path / "acme_jobs.json").write_text(json.dumps([_job("j1"), _job("j2")]), encoding="utf-8")
    return tmp_path


def test_list_jobs_returns_jobs_and_warnings(work_root: Path) -> None:
    result = job_tools.list_jobs()

    assert [j["id"] for j in result["jobs"]] == ["j1", "j2"]
    assert result["warnings"] == []


def test_list_jobs_missing_dir_warns(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    missing = tmp_path / "absent"
    monkeypatch.setattr(job_tools, "DEFAULT_WORK_ROOT", missing)

    result = job_tools.list_jobs()

    assert result["jobs"] == []
    assert len(result["warnings"]) == 1
    assert "Directory not found" in result["warnings"][0]


def test_select_jobs_writes_selected_json(work_root: Path) -> None:
    result = job_tools.select_jobs(["j2"])

    assert result["selected"] == 1
    assert result["path"] == str(work_root / "selected.json")
    assert result["warnings"] == []
    written = json.loads((work_root / "selected.json").read_text(encoding="utf-8"))
    assert [j["id"] for j in written] == ["j2"]


def test_select_jobs_unknown_id_warns_no_write(work_root: Path) -> None:
    result = job_tools.select_jobs(["nope"])

    assert result["selected"] == 0
    assert result["warnings"]
    assert not (work_root / "selected.json").exists()


def test_tools_registered() -> None:
    import asyncio

    names = {t.name for t in asyncio.run(server.mcp.list_tools())}

    assert {"list_jobs", "select_jobs"} <= names
