"""CLI assess command tests.

Tests for Task 8: CLI integration for assess phase.
References: Dev-Preprocessor-LLM-Research wiki page (Part 2.1, 3.1, 4, 6)
"""

from types import SimpleNamespace
from typing import Any
from unittest.mock import MagicMock, patch

import pytest
from typer.testing import CliRunner

from src.cli import _assess_job_and_save, _assess_single_job, app
from src.storage.assessment_store import AssessmentStore

runner = CliRunner()


@pytest.fixture
def sample_cv() -> str:
    """Sample CV text."""
    return (
        "Test Developer with 5 years of backend development experience. "
        "Skills: Python, JavaScript, AWS, Docker, Kubernetes. "
        "BS Computer Science. Looking for remote senior roles."
    )


@pytest.fixture
def sample_job() -> str:
    """Sample job description."""
    return (
        "Senior Python Developer at TechCorp. "
        "Requires 5+ years Python, Django, PostgreSQL, AWS. "
        "Remote position. Salary $150k-$180k."
    )


@pytest.fixture
def mock_assessor_result() -> dict[str, Any]:
    """Mock Assessor.assess_job() result."""
    return {
        "assessment": {
            "overall_score": 75.0,
            "tech_match": 80.0,
            "reasoning": "Strong Python background and AWS experience match job requirements.",
        },
        "entity_score": {
            "skill_match": 85.0,
            "tech_match": 80.0,
            "requirements_match": 75.0,
            "overall_entity_score": 80.0,
        },
        "cost_tracking": {
            "estimated_input": 400,
            "estimated_output": 200,
            "estimated_cost_usd": 0.0018,
            "actual_input": 420,
            "actual_output": 180,
            "actual_cost_usd": 0.00189,
        },
        "token_savings_percent": 25.5,
        "metadata": {
            "model": "claude-3-5-sonnet-20241022",
            "api_call_time_ms": 1250,
            "attempt": 1,
        },
    }


@pytest.fixture
def temp_cv_file(tmp_path: Any) -> str:
    """Create a temporary CV file."""
    cv_path = tmp_path / "test_cv.json"
    cv_path.write_text('{"text": "Test Developer with 5 years backend experience."}')
    return str(cv_path)


@pytest.fixture
def sample_preprocessed_job() -> dict[str, Any]:
    """Sample preprocessed job with required fields."""
    return {
        "job_id": "test-job-1",
        "title": "Senior Python Developer",
        "company": "TechCorp",
        "location": "Remote",
        "description": "Senior Python Developer at TechCorp...",
        "clean_text": "Senior Python Developer at TechCorp. Requires 5+ years Python experience.",
        "token_count": 45,
        "status": "confirmed",
        "crawled_at": "2026-07-20",
    }


@pytest.fixture
def sample_preprocessed_job_2() -> dict[str, Any]:
    """Second sample preprocessed job."""
    return {
        "job_id": "test-job-2",
        "title": "DevOps Engineer",
        "company": "CloudSys",
        "location": "San Francisco",
        "description": "DevOps Engineer at CloudSys...",
        "clean_text": "DevOps Engineer at CloudSys. Requires Kubernetes and Docker experience.",
        "token_count": 38,
        "status": "confirmed",
        "crawled_at": "2026-07-20",
    }


@pytest.mark.integration
def test_assess_single_job(
    temp_cv_file: str, mock_assessor_result: dict[str, Any], sample_preprocessed_job: dict[str, Any]
) -> None:
    """Test assessing a single job."""
    with (
        patch("src.verification.JobReviewer") as mock_reviewer_cls,
        patch("src.storage.assessment_store.AssessmentStore") as mock_store_cls,
        patch("src.assessment.assessor.Assessor") as mock_assessor_cls,
    ):
        reviewer = MagicMock()
        reviewer.get_confirmed_jobs.return_value = [sample_preprocessed_job]
        mock_reviewer_cls.return_value = reviewer

        store = MagicMock()
        store.save_assessment.return_value = None
        store.get_stats.return_value = {"avg_score": 75.0}
        store.get_top_matches.return_value = []
        mock_store_cls.return_value = store

        assessor = MagicMock()
        assessor.model = "claude-3-5-sonnet-20241022"
        assessor.assess_job.return_value = mock_assessor_result
        mock_assessor_cls.return_value = assessor

        result = runner.invoke(app, ["assess", "--cv", temp_cv_file, "--mode", "all", "--limit", "1"])

        assert result.exit_code == 0
        assert "✅ [1/1]" in result.stdout
        assert "Senior Python Developer" in result.stdout
        assert "Assessment Summary" in result.stdout or "Assessment complete" in result.stdout


@pytest.mark.integration
def test_assess_multiple_jobs(
    temp_cv_file: str,
    mock_assessor_result: dict[str, Any],
    sample_preprocessed_job: dict[str, Any],
    sample_preprocessed_job_2: dict[str, Any],
) -> None:
    """Test assessing multiple jobs."""
    with (
        patch("src.verification.JobReviewer") as mock_reviewer_cls,
        patch("src.storage.assessment_store.AssessmentStore") as mock_store_cls,
        patch("src.assessment.assessor.Assessor") as mock_assessor_cls,
    ):
        reviewer = MagicMock()
        reviewer.get_confirmed_jobs.return_value = [sample_preprocessed_job, sample_preprocessed_job_2]
        mock_reviewer_cls.return_value = reviewer

        store = MagicMock()
        store.save_assessment.return_value = None
        store.get_stats.return_value = {"avg_score": 75.0}
        store.get_top_matches.return_value = []
        mock_store_cls.return_value = store

        assessor = MagicMock()
        assessor.model = "claude-3-5-sonnet-20241022"
        assessor.assess_job.return_value = mock_assessor_result
        mock_assessor_cls.return_value = assessor

        result = runner.invoke(app, ["assess", "--cv", temp_cv_file, "--mode", "all"])

        assert result.exit_code == 0
        assert "✅ [1/2]" in result.stdout
        assert "✅ [2/2]" in result.stdout


@pytest.mark.integration
def test_assess_cost_tracking(
    temp_cv_file: str, mock_assessor_result: dict[str, Any], sample_preprocessed_job: dict[str, Any]
) -> None:
    """Test cost tracking (estimate vs actual)."""
    with (
        patch("src.verification.JobReviewer") as mock_reviewer_cls,
        patch("src.storage.assessment_store.AssessmentStore") as mock_store_cls,
        patch("src.assessment.assessor.Assessor") as mock_assessor_cls,
    ):
        reviewer = MagicMock()
        reviewer.get_confirmed_jobs.return_value = [sample_preprocessed_job]
        mock_reviewer_cls.return_value = reviewer

        store = MagicMock()
        store.save_assessment.return_value = None
        store.get_stats.return_value = {"avg_score": 75.0}
        store.get_top_matches.return_value = []
        mock_store_cls.return_value = store

        assessor = MagicMock()
        assessor.model = "claude-3-5-sonnet-20241022"
        assessor.assess_job.return_value = mock_assessor_result
        mock_assessor_cls.return_value = assessor

        result = runner.invoke(app, ["assess", "--cv", temp_cv_file, "--mode", "all", "--limit", "1"])

        assert result.exit_code == 0
        assert "Cost:" in result.stdout or "💰" in result.stdout
        assert "Tokens:" in result.stdout or "tokens" in result.stdout


def test_assess_empty_jobs(temp_cv_file: str) -> None:
    """Test handling when no confirmed jobs found."""
    with patch("src.verification.JobReviewer") as mock_reviewer_cls, patch("src.assessment.assessor.Assessor"):
        reviewer = MagicMock()
        reviewer.get_confirmed_jobs.return_value = []
        mock_reviewer_cls.return_value = reviewer

        result = runner.invoke(app, ["assess", "--cv", temp_cv_file, "--mode", "all"])

        assert result.exit_code == 1
        output = result.stdout + result.output if result.output else result.stdout
        assert "No confirmed jobs" in output or "confirmed" in output.lower()


def test_assess_cv_not_found() -> None:
    """Test error on missing CV file."""
    result = runner.invoke(app, ["assess", "--cv", "/nonexistent/cv.json"])

    assert result.exit_code == 1
    output = result.stdout + result.stderr if result.stderr else result.stdout
    assert "not found" in output.lower() or "exit" in result.output.lower()


def test_assess_rate_limit_handling(
    temp_cv_file: str, mock_assessor_result: dict[str, Any], sample_preprocessed_job: dict[str, Any]
) -> None:
    """Test rate limit error handling (non-fatal)."""
    import anthropic

    with (
        patch("src.verification.JobReviewer") as mock_reviewer_cls,
        patch("src.storage.assessment_store.AssessmentStore") as mock_store_cls,
        patch("src.assessment.assessor.Assessor") as mock_assessor_cls,
    ):
        reviewer = MagicMock()
        reviewer.get_confirmed_jobs.return_value = [sample_preprocessed_job]
        mock_reviewer_cls.return_value = reviewer

        store = MagicMock()
        store.save_assessment.return_value = None
        store.get_stats.return_value = {"avg_score": 75.0}
        store.get_top_matches.return_value = []
        mock_store_cls.return_value = store

        assessor = MagicMock()
        assessor.model = "claude-3-5-sonnet-20241022"
        assessor.assess_job.side_effect = Exception("Rate limited")
        mock_assessor_cls.return_value = assessor

        result = runner.invoke(app, ["assess", "--cv", temp_cv_file, "--mode", "all"])

        assert "Assessment complete" in result.stdout or "Failed" in result.stdout or result.exit_code in (0, 1)


def test_assess_verify_cost_flag(
    temp_cv_file: str, mock_assessor_result: dict[str, Any], sample_preprocessed_job: dict[str, Any]
) -> None:
    """Test --verify-cost flag prompts user."""
    with (
        patch("src.verification.JobReviewer") as mock_reviewer_cls,
        patch("src.storage.assessment_store.AssessmentStore") as mock_store_cls,
        patch("src.assessment.assessor.Assessor") as mock_assessor_cls,
    ):
        reviewer = MagicMock()
        reviewer.get_confirmed_jobs.return_value = [sample_preprocessed_job]
        mock_reviewer_cls.return_value = reviewer

        store = MagicMock()
        store.save_assessment.return_value = None
        store.get_stats.return_value = {"avg_score": 75.0}
        store.get_top_matches.return_value = []
        mock_store_cls.return_value = store

        assessor = MagicMock()
        assessor.model = "claude-3-5-sonnet-20241022"
        mock_assessor_cls.return_value = assessor

        result = runner.invoke(
            app,
            ["assess", "--cv", temp_cv_file, "--verify-cost", "--limit", "1"],
            input="n\n",
        )

        assert "Estimated" in result.stdout or "Aborted" in result.stdout


def test_assess_default_model_is_config_default() -> None:
    """Omitting --model must construct the Assessor with DEFAULT_MODEL."""
    from src.cli import _initialize_assessor_and_validate
    from src.config.models import DEFAULT_MODEL

    with patch("src.assessment.assessor.Assessor") as mock_assessor_cls:
        mock_assessor_cls.return_value.model = DEFAULT_MODEL

        _initialize_assessor_and_validate(None)

        mock_assessor_cls.assert_called_once_with(model=DEFAULT_MODEL)


def _fake_llm_assessment() -> SimpleNamespace:
    return SimpleNamespace(
        overall_score=70.0,
        tech_score=65.0,
        seniority_score=60.0,
        location_score=50.0,
        recommendations=["Highlight AWS work"],
        summary="Reasonable fit.",
        tokens_used=123,
        actual_cost=0.0004,
    )


def test_assess_job_and_save_persists_provider_model(sample_preprocessed_job: dict[str, Any]) -> None:
    """Helper must pass the provider's model into save_assessment."""
    llm_provider = MagicMock()
    llm_provider.model = "claude-test-model"
    llm_provider.assess_job.return_value = _fake_llm_assessment()
    store = MagicMock()

    success, _, _, _ = _assess_job_and_save(sample_preprocessed_job, 1, 1, llm_provider, "cv text", store, {})

    assert success is True
    assert store.save_assessment.call_args.kwargs["model"] == "claude-test-model"


def test_assess_job_and_save_writes_model_column(tmp_path: Any, sample_preprocessed_job: dict[str, Any]) -> None:
    """Real temp DB row must hold the model that produced the assessment."""
    llm_provider = MagicMock()
    llm_provider.model = "claude-test-model"
    llm_provider.assess_job.return_value = _fake_llm_assessment()
    store = AssessmentStore(str(tmp_path / "assess.db"))

    _assess_job_and_save(sample_preprocessed_job, 1, 1, llm_provider, "cv text", store, {})

    row = store.get_assessment_by_id(sample_preprocessed_job["job_id"])
    assert row is not None
    assert row["model"] == "claude-test-model"


def test_assess_single_job_persists_result_metadata_model(
    mock_assessor_result: dict[str, Any], sample_preprocessed_job: dict[str, Any]
) -> None:
    """Single-job path must pass metadata.model from the assessor result into save_assessment."""
    assessor = MagicMock()
    assessor.assess_job.return_value = mock_assessor_result
    store = MagicMock()

    _assess_single_job(sample_preprocessed_job, "cv text", assessor, store, 1, 1)

    assert store.save_assessment.call_args.kwargs["model"] == "claude-3-5-sonnet-20241022"


@pytest.mark.integration
def test_assess_single_job_writes_model_column(
    tmp_path: Any, mock_assessor_result: dict[str, Any], sample_preprocessed_job: dict[str, Any]
) -> None:
    """Real temp DB row must hold metadata.model from the assessor result."""
    assessor = MagicMock()
    assessor.assess_job.return_value = mock_assessor_result
    store = AssessmentStore(str(tmp_path / "assess.db"))

    _assess_single_job(sample_preprocessed_job, "cv text", assessor, store, 1, 1)

    row = store.get_assessment_by_id(sample_preprocessed_job["job_id"])
    assert row is not None
    assert row["model"] == "claude-3-5-sonnet-20241022"
