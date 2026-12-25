import inspect
import json
from pathlib import Path

import pytest

from ats_mcp import job_tools, server


def _job(job_id: str) -> dict[str, str]:
    return {"id": job_id, "title": f"Dev {job_id}", "company": "Acme", "location": "Remote", "status": "new"}


@pytest.fixture
def work_root(tmp_path: Path) -> Path:
    (tmp_path / "acme_jobs.json").write_text(json.dumps([_job("j1"), _job("j2")]), encoding="utf-8")
    return tmp_path


def test_list_jobs_returns_jobs_and_warnings(work_root: Path) -> None:
    result = job_tools._list_jobs(work_root)

    assert [j["id"] for j in result["jobs"]] == ["j1", "j2"]
    assert result["warnings"] == []


def test_list_jobs_missing_dir_warns(tmp_path: Path) -> None:
    result = job_tools._list_jobs(tmp_path / "absent")

    assert result["jobs"] == []
    assert len(result["warnings"]) == 1
    assert "Directory not found" in result["warnings"][0]


def test_select_jobs_writes_selected_json(work_root: Path) -> None:
    result = job_tools._select_jobs(work_root, ["j2"])

    assert result["selected"] == 1
    assert result["path"] == str(work_root / "selected.json")
    assert result["warnings"] == []
    written = json.loads((work_root / "selected.json").read_text(encoding="utf-8"))
    assert [j["id"] for j in written] == ["j2"]


def test_select_jobs_unknown_id_warns_no_write(work_root: Path) -> None:
    result = job_tools._select_jobs(work_root, ["nope"])

    assert result["selected"] == 0
    assert result["warnings"]
    assert not (work_root / "selected.json").exists()


def test_public_wrappers_forward_default_work_root(monkeypatch: pytest.MonkeyPatch) -> None:
    calls: list[tuple[object, ...]] = []

    def fake_list(root: Path) -> dict[str, object]:
        calls.append(("list", root))
        return {}

    def fake_select(root: Path, job_ids: list[str]) -> dict[str, object]:
        calls.append(("select", root, job_ids))
        return {}

    monkeypatch.setattr(job_tools, "_list_jobs", fake_list)
    monkeypatch.setattr(job_tools, "_select_jobs", fake_select)

    job_tools.list_jobs()
    job_tools.select_jobs(["j1"])

    assert calls == [
        ("list", job_tools.DEFAULT_WORK_ROOT),
        ("select", job_tools.DEFAULT_WORK_ROOT, ["j1"]),
    ]


def test_public_signatures_expose_no_work_root() -> None:
    assert list(inspect.signature(job_tools.list_jobs).parameters) == []
    assert list(inspect.signature(job_tools.select_jobs).parameters) == ["job_ids"]


def test_tools_registered() -> None:
    import asyncio

    names = {t.name for t in asyncio.run(server.mcp.list_tools())}

    assert {"list_jobs", "select_jobs"} <= names
