"""Tests for TUI exporter module."""

import json
import tempfile
from pathlib import Path

import pytest

from src.poc.ui.exporter import (
    SelectResult,
    _pick_jobs,
    ensure_work_dir,
    export_jobs,
    select_and_export,
)
from src.poc.ui.loader import Job


class TestEnsureWorkDir:
    """Tests for ensure_work_dir function."""

    def test_ensure_work_dir_creates_missing_directory(self) -> None:
        """ensure_work_dir should create missing parent directories."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "work" / "subdir" / "selected.json"

            ensure_work_dir(output_path)

            assert output_path.parent.exists()

    def test_ensure_work_dir_noop_if_exists(self) -> None:
        """ensure_work_dir should be a no-op if directory exists."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"
            output_path.parent.mkdir(parents=True, exist_ok=True)

            ensure_work_dir(output_path)

            assert output_path.parent.exists()

    def test_ensure_work_dir_handles_nested_paths(self) -> None:
        """ensure_work_dir should handle deeply nested paths."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "a" / "b" / "c" / "d" / "e" / "selected.json"

            ensure_work_dir(output_path)

            assert output_path.parent.exists()


class TestExportJobs:
    """Tests for export_jobs function."""

    def test_export_jobs_creates_file(self) -> None:
        """export_jobs should create a JSON file."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "work" / "selected.json"

            jobs: list[Job] = [
                {
                    "id": "j1",
                    "title": "Engineer",
                    "company": "Corp",
                    "location": "Seattle",
                    "status": "pending_review",
                }
            ]

            result = export_jobs(jobs, output_path)

            assert result == output_path
            assert output_path.exists()

    def test_export_jobs_writes_valid_json(self) -> None:
        """Exported file should contain valid JSON."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"

            jobs: list[Job] = [
                {
                    "id": "j1",
                    "title": "Engineer",
                    "company": "Corp",
                    "location": "Seattle",
                    "status": "pending_review",
                    "url": "https://example.com",
                }
            ]

            export_jobs(jobs, output_path)

            with open(output_path) as f:
                loaded = json.load(f)

            assert isinstance(loaded, list)
            assert len(loaded) == 1
            assert loaded[0]["id"] == "j1"
            assert loaded[0]["title"] == "Engineer"

    def test_export_jobs_multiple_jobs(self) -> None:
        """Export should handle multiple jobs."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"

            jobs: list[Job] = [
                {
                    "id": f"j{i}",
                    "title": f"Role {i}",
                    "company": "Corp",
                    "location": "Place",
                    "status": "pending_review",
                }
                for i in range(5)
            ]

            export_jobs(jobs, output_path)

            with open(output_path) as f:
                loaded = json.load(f)

            assert len(loaded) == 5
            assert all(job["id"] == f"j{i}" for i, job in enumerate(loaded))

    def test_export_jobs_empty_list(self) -> None:
        """Export should handle empty job list."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"

            export_jobs([], output_path)

            with open(output_path) as f:
                loaded = json.load(f)

            assert loaded == []

    def test_export_jobs_overwrites_existing(self) -> None:
        """Export should overwrite existing file."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"
            output_path.parent.mkdir(parents=True, exist_ok=True)

            initial_job: Job = {
                "id": "old",
                "title": "Old",
                "company": "Corp",
                "location": "Place",
                "status": "pending_review",
            }
            with open(output_path, "w") as f:
                json.dump([initial_job], f)

            new_jobs: list[Job] = [
                {
                    "id": "new",
                    "title": "New",
                    "company": "Corp",
                    "location": "Place",
                    "status": "pending_review",
                }
            ]
            export_jobs(new_jobs, output_path)

            with open(output_path) as f:
                loaded = json.load(f)

            assert len(loaded) == 1
            assert loaded[0]["id"] == "new"

    def test_export_jobs_with_all_optional_fields(self) -> None:
        """Export should preserve all optional fields."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"

            jobs: list[Job] = [
                {
                    "id": "j1",
                    "title": "Engineer",
                    "company": "Corp",
                    "location": "Seattle",
                    "status": "pending_review",
                    "description": "A great role",
                    "url": "https://example.com",
                    "salary_min": 120000,
                    "salary_max": 160000,
                    "posted_date": "2026-08-20",
                    "crawled_at": "2026-08-25T10:00:00",
                }
            ]

            export_jobs(jobs, output_path)

            with open(output_path) as f:
                loaded = json.load(f)

            assert loaded[0]["description"] == "A great role"
            assert loaded[0]["salary_min"] == 120000
            assert loaded[0]["posted_date"] == "2026-08-20"

    def test_export_jobs_creates_parent_dirs(self) -> None:
        """Export should create parent directories if missing."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "deep" / "nested" / "path" / "selected.json"

            jobs: list[Job] = [
                {
                    "id": "j1",
                    "title": "Role",
                    "company": "Corp",
                    "location": "Place",
                    "status": "pending_review",
                }
            ]

            export_jobs(jobs, output_path)

            assert output_path.exists()
            assert output_path.parent.exists()

    def test_export_jobs_returns_path(self) -> None:
        """export_jobs should return the output path."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"

            jobs: list[Job] = []

            result = export_jobs(jobs, output_path)

            assert result == output_path

    def test_export_jobs_uses_proper_encoding(self) -> None:
        """Export should use UTF-8 encoding for non-ASCII characters."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"

            jobs: list[Job] = [
                {
                    "id": "j1",
                    "title": "Ingenieur (French)",
                    "company": "Société Générale",
                    "location": "Paris, France",
                    "status": "confirmed",
                }
            ]

            export_jobs(jobs, output_path)

            with open(output_path, encoding="utf-8") as f:
                loaded = json.load(f)

            assert loaded[0]["company"] == "Société Générale"
            assert "Ingenieur" in loaded[0]["title"]

    def test_export_jobs_pretty_prints_json(self) -> None:
        """Exported JSON should be pretty-printed with indentation."""
        with tempfile.TemporaryDirectory() as tmpdir:
            tmppath = Path(tmpdir)
            output_path = tmppath / "selected.json"

            jobs: list[Job] = [
                {
                    "id": "j1",
                    "title": "Role",
                    "company": "Corp",
                    "location": "Place",
                    "status": "pending_review",
                }
            ]

            export_jobs(jobs, output_path)

            content = output_path.read_text()

            assert "\n" in content
            assert "  " in content


def _job(job_id: str, **extra: str) -> Job:
    """Build a minimal Job dict for selection tests."""
    job: Job = {
        "id": job_id,
        "title": f"Role {job_id}",
        "company": "Corp",
        "location": "Place",
        "status": "pending_review",
    }
    job.update(extra)  # type: ignore[typeddict-item]
    return job


class TestPickJobs:
    """Tests for _pick_jobs helper."""

    def test_pick_jobs_keeps_jobs_list_order(self) -> None:
        """_pick_jobs should return picked jobs in jobs-list order, not id order."""
        jobs = [_job("a"), _job("b"), _job("c")]

        picked, warnings = _pick_jobs(jobs, ["c", "a"])

        assert [j["id"] for j in picked] == ["a", "c"]
        assert warnings == []

    def test_pick_jobs_sets_description_none_when_missing(self) -> None:
        """_pick_jobs should default a missing description to None."""
        picked, _ = _pick_jobs([_job("a")], ["a"])

        assert picked[0]["description"] is None

    def test_pick_jobs_keeps_existing_description(self) -> None:
        """_pick_jobs should not overwrite an existing description."""
        picked, _ = _pick_jobs([_job("a", description="kept")], ["a"])

        assert picked[0]["description"] == "kept"

    def test_pick_jobs_warns_on_unknown_id(self) -> None:
        """_pick_jobs should report each requested id that is not found."""
        picked, warnings = _pick_jobs([_job("a")], ["a", "zzz"])

        assert [j["id"] for j in picked] == ["a"]
        assert warnings == ["job not found: zzz"]


class TestSelectAndExport:
    """Tests for select_and_export function."""

    def test_select_and_export_writes_only_selected_in_all_jobs_order(self) -> None:
        """select_and_export should write selected jobs in all_jobs order."""
        with tempfile.TemporaryDirectory() as tmpdir:
            output_path = Path(tmpdir) / "work" / "selected.json"
            jobs = [_job("a"), _job("b"), _job("c")]

            result = select_and_export(jobs, {"c", "a"}, output_path)

            assert result == SelectResult(count=2, path=output_path, warnings=[])
            with open(output_path, encoding="utf-8") as f:
                loaded = json.load(f)
            assert [j["id"] for j in loaded] == ["a", "c"]

    def test_select_and_export_adds_description_default(self) -> None:
        """Exported jobs should carry description null when it was missing."""
        with tempfile.TemporaryDirectory() as tmpdir:
            output_path = Path(tmpdir) / "selected.json"

            select_and_export([_job("a")], ["a"], output_path)

            with open(output_path, encoding="utf-8") as f:
                loaded = json.load(f)
            assert loaded[0]["description"] is None

    def test_select_and_export_unknown_id_warns_and_succeeds(self) -> None:
        """An unknown id should produce a warning, not an error."""
        with tempfile.TemporaryDirectory() as tmpdir:
            output_path = Path(tmpdir) / "selected.json"

            result = select_and_export([_job("a")], ["a", "missing"], output_path)

            assert result.count == 1
            assert result.warnings == ["job not found: missing"]
            assert output_path.exists()

    def test_select_and_export_empty_selection_writes_no_file(self) -> None:
        """An empty selection should return count 0 and not create the file."""
        with tempfile.TemporaryDirectory() as tmpdir:
            output_path = Path(tmpdir) / "selected.json"

            result = select_and_export([_job("a")], [], output_path)

            assert result.count == 0
            assert result.path == output_path
            assert not output_path.exists()
