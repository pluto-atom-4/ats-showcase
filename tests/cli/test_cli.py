"""Tests for src.cli helper functions.

Focused on `_preprocess_single_job`, which maps a raw crawled job dict into
a `PreprocessedJob`. Issue #195 / Phase 8 added `title` and
`markdown_description` field mapping so downstream consumers (export,
query, TUI job table) don't have to re-parse them out of `clean_text`.
"""

import inspect
import json
from pathlib import Path
from typing import Any
from unittest.mock import AsyncMock, patch

import pytest
import typer
from typer.testing import CliRunner

import src.cli as cli_module
from src.cli import _preprocess_single_job, _run_phase_crawl, app
from src.poc.tweak.crawl_list import extract_job_from_container
from src.tokenization.chunker import SemanticChunker
from src.tokenization.counter import TokenCounter
from src.tokenization.preprocessor import Preprocessor


class TestPreprocessSingleJobFieldMapping:
    """Verify title / markdown_description are correctly mapped onto PreprocessedJob."""

    def test_title_and_markdown_description_mapped(self) -> None:
        job_dict = {
            "title": "Senior Python Developer",
            "company": "Acme Corp",
            "location": "Remote",
            "description": (
                "# Senior Python Developer\n\nWe need a strong backend engineer with Python and FastAPI experience."
            ),
            "requirements": ["Python", "FastAPI"],
        }

        chunker = SemanticChunker()
        counter = TokenCounter()
        preprocessor = Preprocessor()

        result = _preprocess_single_job(
            job_dict=job_dict,
            chunker=chunker,
            counter=counter,
            preprocessor=preprocessor,
            pricing_date="2026-07-18",
            show_estimates=False,
            job_index=1,
        )

        assert result is not None
        preprocessed, token_count, estimated_cost, trigger_requirements = result

        assert preprocessed.title == job_dict["title"]
        assert job_dict["title"] in preprocessed.markdown_description
        assert job_dict["location"] in preprocessed.markdown_description
        assert token_count > 0
        assert estimated_cost >= 0

    def test_returns_none_on_missing_required_field(self) -> None:
        """Invalid job dict (missing required JobPosting fields) fails gracefully."""
        job_dict = {"title": "Incomplete Job"}

        chunker = SemanticChunker()
        counter = TokenCounter()
        preprocessor = Preprocessor()

        result = _preprocess_single_job(
            job_dict=job_dict,
            chunker=chunker,
            counter=counter,
            preprocessor=preprocessor,
            pricing_date="2026-07-18",
            show_estimates=False,
            job_index=1,
        )

        assert result is None


JOB_DICT: dict[str, Any] = {
    "title": "Backend Engineer",
    "company": "Acme",
    "location": "Remote",
    "url": "https://acme.example/jobs/1",
    "description": "Build Python services with FastAPI and PostgreSQL.",
}


def _write_config(path: Path) -> Path:
    config = {"companies": {"Acme": {"enabled": True, "url": "https://acme.example/careers"}}}
    path.write_text(json.dumps(config), encoding="utf-8")
    return path


class TestCrawlCompaniesRewire:
    """`crawl` and the workflow crawl phase use crawl_companies and write dict jobs."""

    def test_writes_dict_jobs_to_lowercased_path(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = _write_config(tmp_path / "companies.json")
        mock = AsyncMock(return_value={"Acme": [JOB_DICT]})

        with patch("src.cli.crawl_companies", mock):
            result = CliRunner().invoke(app, ["crawl", "--config", str(config)])

        assert result.exit_code == 0, result.output
        out_file = tmp_path / "data" / "extracted_jobs" / "acme_jobs.json"
        assert json.loads(out_file.read_text(encoding="utf-8")) == [JOB_DICT]

    def test_all_companies_failed_exits_1(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = _write_config(tmp_path / "companies.json")

        with patch("src.cli.crawl_companies", AsyncMock(return_value={})):
            result = CliRunner().invoke(app, ["crawl", "--config", str(config)])

        assert result.exit_code == 1
        assert "no jobs crawled" in result.output

    def test_partial_failure_exits_0(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = tmp_path / "companies.json"
        config.write_text(
            json.dumps(
                {
                    "companies": {
                        "Acme": {"enabled": True, "url": "https://acme.example/careers"},
                        "Globex": {"enabled": True, "url": "https://globex.example/careers"},
                    }
                }
            ),
            encoding="utf-8",
        )

        with patch("src.cli.crawl_companies", AsyncMock(return_value={"Acme": [JOB_DICT]})):
            result = CliRunner().invoke(app, ["crawl", "--config", str(config)])

        assert result.exit_code == 0, result.output

    def test_timeout_and_no_headless_pass_through(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = _write_config(tmp_path / "companies.json")
        mock = AsyncMock(return_value={"Acme": [JOB_DICT]})

        with patch("src.cli.crawl_companies", mock):
            result = CliRunner().invoke(app, ["crawl", "--config", str(config), "--timeout", "5000", "--no-headless"])

        assert result.exit_code == 0, result.output
        assert mock.await_args is not None
        assert mock.await_args.kwargs == {"headless": False, "timeout_ms": 5000}

    def test_company_with_no_jobs_exits_0(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = _write_config(tmp_path / "companies.json")

        with patch("src.cli.crawl_companies", AsyncMock(return_value={"Acme": []})):
            result = CliRunner().invoke(app, ["crawl", "--config", str(config)])

        assert result.exit_code == 0, result.output
        assert "0 jobs" in result.output

    def test_exception_exits_1_with_crawl_failed(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = _write_config(tmp_path / "companies.json")

        with patch("src.cli.crawl_companies", AsyncMock(side_effect=RuntimeError("browser down"))):
            result = CliRunner().invoke(app, ["crawl", "--config", str(config)])

        assert result.exit_code == 1
        assert "Crawl failed" in result.output


class TestRunPhaseCrawl:
    """Workflow crawl phase uses a 30s timeout and stops cleanly at up_to=crawl."""

    def test_uses_30000_timeout_and_default_headless(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = _write_config(tmp_path / "companies.json")
        mock = AsyncMock(return_value={"Acme": [JOB_DICT]})

        with patch("src.cli.crawl_companies", mock), pytest.raises(typer.Exit) as exc:
            _run_phase_crawl(str(config), None, True, "crawl")

        assert exc.value.exit_code == 0
        assert mock.await_args is not None
        assert mock.await_args.kwargs == {"headless": True, "timeout_ms": 30000}

    def test_failing_crawl_exits_1_even_when_up_to_crawl(self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.chdir(tmp_path)
        config = _write_config(tmp_path / "companies.json")

        with (
            patch("src.cli.crawl_companies", AsyncMock(side_effect=RuntimeError("boom"))),
            pytest.raises(typer.Exit) as exc,
        ):
            _run_phase_crawl(str(config), None, True, "crawl")

        assert exc.value.exit_code == 1


class TestPreprocessKeepsCrawledJobWithoutUrl:
    """crawl_companies emits url None and description ""; preprocess must keep the job."""

    @pytest.mark.asyncio
    async def test_crawl_companies_shape_is_kept(self) -> None:
        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Backend Engineer")
        location_elem = AsyncMock()
        location_elem.text_content = AsyncMock(return_value="Remote")
        elements = {"title": title_elem, "location": location_elem}

        container = AsyncMock()
        container.query_selector = AsyncMock(side_effect=lambda selector: elements.get(selector))
        container.evaluate = AsyncMock(return_value=None)

        crawled = await extract_job_from_container(
            page=AsyncMock(),
            container=container,
            company_name="Acme",
            selectors={"title": "title", "location": "location"},
            base_url="",
        )

        assert crawled is not None
        assert crawled["url"] is None
        assert crawled["description"] == ""

        result = _preprocess_single_job(
            job_dict=crawled,
            chunker=SemanticChunker(),
            counter=TokenCounter(),
            preprocessor=Preprocessor(),
            pricing_date="2026-07-18",
            show_estimates=False,
            job_index=1,
        )

        assert result is not None
        preprocessed, _, _, _ = result
        assert preprocessed.job_id == crawled["id"]
        assert preprocessed.title == "Backend Engineer"


def test_cli_source_does_not_reference_browser_crawler() -> None:
    source = inspect.getsource(cli_module)

    assert "browser.crawler" not in source
    assert "Crawler" not in source
