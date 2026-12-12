"""Unit tests for src/models/job.py Pydantic schemas."""

from datetime import UTC, datetime
from typing import Any

import pytest
from pydantic import ValidationError

from src.models.job import Assessment, JobPosting, PreprocessedJob


def _job_kwargs(**overrides: Any) -> dict[str, Any]:
    base: dict[str, Any] = {
        "title": "Senior Python Developer",
        "company": "Tech Corp",
        "description": "We are looking for...",
    }
    base.update(overrides)
    return base


def _preprocessed_kwargs(**overrides: Any) -> dict[str, Any]:
    base: dict[str, Any] = {
        "job_id": "job_12345",
        "clean_text": "Senior Python Developer...",
        "sentences": ["Senior Python Developer."],
        "chunks": ["Senior Python Developer..."],
        "token_count": 687,
        "estimated_cost": 0.00206,
    }
    base.update(overrides)
    return base


def _assessment_kwargs(**overrides: Any) -> dict[str, Any]:
    base: dict[str, Any] = {
        "job_id": "job_12345",
        "overall_score": 82.5,
        "tech_score": 85,
        "seniority_score": 80,
        "location_score": 70,
        "recommendations": ["Learn Kubernetes"],
        "summary": "Good fit",
        "tokens_used": 500,
        "actual_cost": 0.001,
    }
    base.update(overrides)
    return base


class TestJobPosting:
    def test_defaults(self) -> None:
        job = JobPosting(**_job_kwargs())
        assert job.id is None
        assert job.location is None
        assert job.url is None
        assert job.requirements is None
        assert job.salary_min is None
        assert job.salary_max is None
        assert job.posted_date is None
        assert job.status == "pending_review"

    def test_crawled_at_defaults_to_utc_now(self) -> None:
        before = datetime.now(UTC)
        job = JobPosting(**_job_kwargs())
        after = datetime.now(UTC)
        assert before <= job.crawled_at <= after
        assert job.crawled_at.tzinfo is not None

    def test_each_instance_gets_own_crawled_at_factory(self) -> None:
        first = JobPosting(**_job_kwargs())
        second = JobPosting(**_job_kwargs())
        assert first.crawled_at <= second.crawled_at

    @pytest.mark.parametrize("missing", ["title", "company", "description"])
    def test_required_fields(self, missing: str) -> None:
        kwargs = _job_kwargs()
        del kwargs[missing]
        with pytest.raises(ValidationError):
            JobPosting(**kwargs)

    def test_url_is_validated(self) -> None:
        job = JobPosting(**_job_kwargs(url="https://example.com/jobs/1"))
        assert str(job.url) == "https://example.com/jobs/1"
        with pytest.raises(ValidationError):
            JobPosting(**_job_kwargs(url="not a url"))

    def test_requirements_list_roundtrip(self) -> None:
        job = JobPosting(**_job_kwargs(requirements=["Python 3.11+", "FastAPI"]))
        assert job.requirements == ["Python 3.11+", "FastAPI"]

    def test_json_schema_example_exposed(self) -> None:
        schema = JobPosting.model_json_schema()
        assert schema["example"]["title"] == "Senior Python Developer"


class TestPreprocessedJob:
    def test_defaults(self) -> None:
        job = PreprocessedJob(**_preprocessed_kwargs())
        assert job.title is None
        assert job.company is None
        assert job.markdown_description is None
        assert job.trigger_requirements is None
        assert job.sectioned_requirements is None
        assert job.skills == []
        assert job.technologies == []
        assert job.requirements == []
        assert job.model_name == "claude-sonnet-5"
        assert job.pricing_date == "2026-07-18"
        assert job.preprocessing_version == "v2.0"

    def test_list_defaults_are_not_shared(self) -> None:
        first = PreprocessedJob(**_preprocessed_kwargs())
        second = PreprocessedJob(**_preprocessed_kwargs())
        first.skills.append("python")
        assert second.skills == []

    def test_processed_date_defaults_to_utc_now(self) -> None:
        job = PreprocessedJob(**_preprocessed_kwargs())
        assert job.processed_date.tzinfo is not None

    @pytest.mark.parametrize(
        "missing",
        ["job_id", "clean_text", "sentences", "chunks", "token_count", "estimated_cost"],
    )
    def test_required_fields(self, missing: str) -> None:
        kwargs = _preprocessed_kwargs()
        del kwargs[missing]
        with pytest.raises(ValidationError):
            PreprocessedJob(**kwargs)

    def test_sectioned_requirements_accepts_dict(self) -> None:
        payload = {"must_have": [{"text": "Python", "confidence": 0.9}]}
        job = PreprocessedJob(**_preprocessed_kwargs(sectioned_requirements=payload))
        assert job.sectioned_requirements == payload


class TestAssessment:
    def test_defaults_and_fields(self) -> None:
        assessment = Assessment(**_assessment_kwargs())
        assert assessment.overall_score == 82.5
        assert assessment.location_score == 70
        assert assessment.assessed_date.tzinfo is not None

    @pytest.mark.parametrize(
        "field",
        ["overall_score", "tech_score", "seniority_score", "location_score"],
    )
    @pytest.mark.parametrize("value", [-0.1, 100.1])
    def test_scores_out_of_range_rejected(self, field: str, value: float) -> None:
        with pytest.raises(ValidationError):
            Assessment(**_assessment_kwargs(**{field: value}))

    @pytest.mark.parametrize(
        "field",
        ["overall_score", "tech_score", "seniority_score", "location_score"],
    )
    @pytest.mark.parametrize("value", [0, 100])
    def test_score_bounds_inclusive(self, field: str, value: float) -> None:
        assessment = Assessment(**_assessment_kwargs(**{field: value}))
        assert getattr(assessment, field) == value

    def test_missing_required_field_rejected(self) -> None:
        kwargs = _assessment_kwargs()
        del kwargs["summary"]
        with pytest.raises(ValidationError):
            Assessment(**kwargs)
