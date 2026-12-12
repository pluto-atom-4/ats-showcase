"""Unit tests for Phase 4 LLM assessment."""

import json
import sqlite3
import tempfile
from pathlib import Path
from typing import Optional
from unittest.mock import MagicMock, patch

import pytest

from llm.provider import LLMAssessmentResult, LLMProvider
from storage.assessment_store import AssessmentStore


class TestLLMAssessmentResult:
    """Test LLMAssessmentResult class."""

    def test_init(self):
        """Test initialization."""
        result = LLMAssessmentResult(
            job_id="job_1",
            overall_score=85.0,
            tech_score=90.0,
            seniority_score=80.0,
            location_score=85.0,
            recommendations=["Learn Kubernetes"],
            summary="Good fit",
            tokens_used=650,
            actual_cost=0.002,
        )

        assert result.job_id == "job_1"
        assert result.overall_score == 85.0
        assert result.tech_score == 90.0

    def test_to_dict(self):
        """Test conversion to dict."""
        result = LLMAssessmentResult(
            job_id="job_1",
            overall_score=85.0,
            tech_score=90.0,
            seniority_score=80.0,
            location_score=85.0,
            recommendations=["Learn Kubernetes"],
            summary="Good fit",
            tokens_used=650,
            actual_cost=0.002,
        )

        result_dict = result.to_dict()
        assert result_dict["job_id"] == "job_1"
        assert result_dict["overall_score"] == 85.0
        assert isinstance(result_dict, dict)

    def test_to_assessment_model(self):
        """Test conversion to Pydantic model."""
        result = LLMAssessmentResult(
            job_id="job_1",
            overall_score=85.0,
            tech_score=90.0,
            seniority_score=80.0,
            location_score=85.0,
            recommendations=["Learn Kubernetes"],
            summary="Good fit",
            tokens_used=650,
            actual_cost=0.002,
        )

        model = result.to_assessment_model()
        assert model.job_id == "job_1"
        assert model.overall_score == 85.0


class TestLLMProvider:
    """Test LLMProvider class."""

    @pytest.fixture
    def mock_anthropic(self):
        """Mock Anthropic client."""
        with patch("anthropic.Anthropic") as mock_class:
            client = MagicMock()
            mock_class.return_value = client

            response = MagicMock()
            response.usage.input_tokens = 600
            response.usage.output_tokens = 50

            text_block = MagicMock()
            text_block.text = json.dumps(
                {
                    "tech_score": 85,
                    "seniority_score": 80,
                    "location_score": 70,
                    "overall_score": 78,
                    "recommendations": ["Learn AWS"],
                    "summary": "Good fit",
                }
            )

            response.content = [text_block]
            client.messages.create.return_value = response

            yield mock_class, client

    def test_init_with_api_key(self, mock_anthropic):
        """Test initialization with API key."""
        mock, _ = mock_anthropic
        provider = LLMProvider(api_key="test-key")

        assert provider.api_key == "test-key"  # pragma: allowlist secret
        assert provider.model == "claude-sonnet-5"

    def test_init_without_api_key_raises(self):
        """Test initialization without API key raises error."""
        with patch.dict("os.environ", {}, clear=True):
            with pytest.raises(ValueError):
                LLMProvider()

    def test_assess_job_success(self, mock_anthropic):
        """Test successful job assessment."""
        mock, client = mock_anthropic
        provider = LLMProvider(api_key="test-key")

        result = provider.assess_job(
            job_id="job_1",
            job_chunks=["Senior Engineer", "Seattle, WA"],
            cv_text="Python developer with 5 years experience",
        )

        assert result.job_id == "job_1"
        assert result.overall_score == 78
        assert result.tech_score == 85
        assert result.tokens_used == 650

    def test_assess_job_with_markdown_json(self, mock_anthropic):
        """Test assessment with markdown-wrapped JSON response."""
        mock, client = mock_anthropic

        response = MagicMock()
        response.usage.input_tokens = 600
        response.usage.output_tokens = 50

        text_block = MagicMock()
        text_block.text = (
            "```json\n"
            + json.dumps(
                {
                    "tech_score": 85,
                    "seniority_score": 80,
                    "location_score": 70,
                    "overall_score": 78,
                    "recommendations": ["Learn AWS"],
                    "summary": "Good fit",
                }
            )
            + "\n```"
        )
        response.content = [text_block]
        client.messages.create.return_value = response

        provider = LLMProvider(api_key="test-key")
        result = provider.assess_job(
            job_id="job_1",
            job_chunks=["Senior Engineer"],
            cv_text="Python developer",
        )

        assert result.overall_score == 78

    def test_assess_job_token_cost_calculation(self, mock_anthropic):
        """Test token cost calculation."""
        mock, client = mock_anthropic
        provider = LLMProvider(api_key="test-key")

        result = provider.assess_job(
            job_id="job_1",
            job_chunks=["Job description"],
            cv_text="CV text",
        )

        expected_cost = (600 / 1_000_000) * 3.0 + (50 / 1_000_000) * 15.0
        assert abs(result.actual_cost - expected_cost) < 0.000001

    def test_build_assessment_prompt(self):
        """Test prompt building."""
        provider = LLMProvider(api_key="test-key")

        prompt = provider._build_assessment_prompt(
            cv_text="Python developer",
            job_text="Senior Engineer",
        )

        assert "Python developer" in prompt
        assert "Senior Engineer" in prompt
        assert "tech_score" in prompt
        assert "overall_score" in prompt


class TestAssessmentStore:
    """Test AssessmentStore class."""

    @pytest.fixture
    def temp_db(self):
        """Create temporary database."""
        with tempfile.NamedTemporaryFile(suffix=".db", delete=False) as f:
            db_path = f.name
        yield db_path
        Path(db_path).unlink(missing_ok=True)

    def test_init_creates_db(self, temp_db):
        """Test database initialization."""
        store = AssessmentStore(db_path=temp_db)
        store._close_db()

        assert Path(temp_db).exists()

    def test_save_assessment(self, temp_db):
        """Test saving assessment."""
        store = AssessmentStore(db_path=temp_db)

        store.save_assessment(
            job_id="job_1",
            title="Senior Engineer",
            company="TechCorp",
            location="SF, CA",
            overall_score=85.0,
            tech_score=90.0,
            seniority_score=80.0,
            location_score=75.0,
            recommendations=["Learn AWS"],
            summary="Good fit",
            tokens_used=650,
            actual_cost=0.002,
        )

        result = store.get_assessment_by_id("job_1")
        assert result is not None
        assert result["overall_score"] == 85.0
        assert result["title"] == "Senior Engineer"

        store._close_db()

    def test_get_top_matches(self, temp_db):
        """Test getting top matches."""
        store = AssessmentStore(db_path=temp_db)

        for i in range(5):
            store.save_assessment(
                job_id=f"job_{i}",
                title=f"Job {i}",
                company="TechCorp",
                location="SF",
                overall_score=70 + (i * 5),
                tech_score=75,
                seniority_score=75,
                location_score=75,
                recommendations=[],
                summary="",
                tokens_used=650,
                actual_cost=0.002,
            )

        top = store.get_top_matches(limit=2)
        assert len(top) == 2
        assert top[0]["overall_score"] >= top[1]["overall_score"]

        store._close_db()

    def test_get_assessments_by_score(self, temp_db):
        """Test filtering by score."""
        store = AssessmentStore(db_path=temp_db)

        for i, score in enumerate([45, 55, 65, 75, 85, 95]):
            store.save_assessment(
                job_id=f"job_{i}",
                title=f"Job {i}",
                company="TechCorp",
                location="SF",
                overall_score=float(score),
                tech_score=75,
                seniority_score=75,
                location_score=75,
                recommendations=[],
                summary="",
                tokens_used=650,
                actual_cost=0.002,
            )

        results = store.get_assessments_by_score(min_score=70)
        assert len(results) == 3

        store._close_db()

    def test_search_assessments(self, temp_db):
        """Test full-text search."""
        store = AssessmentStore(db_path=temp_db)

        store.save_assessment(
            job_id="job_1",
            title="Python Developer",
            company="TechCorp",
            location="SF",
            overall_score=80.0,
            tech_score=85,
            seniority_score=75,
            location_score=75,
            recommendations=["Learn AWS"],
            summary="Strong Python skills",
            tokens_used=650,
            actual_cost=0.002,
        )

        results = store.search_assessments("Python")
        assert len(results) >= 1

        store._close_db()

    def test_get_stats(self, temp_db):
        """Test getting statistics."""
        store = AssessmentStore(db_path=temp_db)

        for i in range(3):
            store.save_assessment(
                job_id=f"job_{i}",
                title=f"Job {i}",
                company="TechCorp",
                location="SF",
                overall_score=80.0,
                tech_score=85,
                seniority_score=75,
                location_score=75,
                recommendations=[],
                summary="",
                tokens_used=650,
                actual_cost=0.002,
            )

        stats = store.get_stats()
        assert stats["total_assessments"] == 3
        assert stats["avg_score"] == 80.0
        assert abs(stats["total_cost"] - 0.006) < 0.0001

        store._close_db()

    def test_get_score_distribution(self, temp_db):
        """Test score distribution."""
        store = AssessmentStore(db_path=temp_db)

        scores = [25, 55, 72, 88]
        for i, score in enumerate(scores):
            store.save_assessment(
                job_id=f"job_{i}",
                title=f"Job {i}",
                company="TechCorp",
                location="SF",
                overall_score=float(score),
                tech_score=75,
                seniority_score=75,
                location_score=75,
                recommendations=[],
                summary="",
                tokens_used=650,
                actual_cost=0.002,
            )

        distribution = store.get_score_distribution()
        assert distribution["0-50"] >= 1
        assert distribution["50-70"] >= 1
        assert distribution["70-85"] >= 1
        assert distribution["85-100"] >= 1

        store._close_db()

    def test_count_assessments(self, temp_db):
        """Test counting assessments."""
        store = AssessmentStore(db_path=temp_db)

        for i in range(5):
            store.save_assessment(
                job_id=f"job_{i}",
                title=f"Job {i}",
                company="TechCorp",
                location="SF",
                overall_score=80.0,
                tech_score=85,
                seniority_score=75,
                location_score=75,
                recommendations=[],
                summary="",
                tokens_used=650,
                actual_cost=0.002,
            )

        assert store.count_assessments() == 5

        store._close_db()

    def test_delete_assessment(self, temp_db):
        """Test deleting assessment."""
        store = AssessmentStore(db_path=temp_db)

        store.save_assessment(
            job_id="job_1",
            title="Senior Engineer",
            company="TechCorp",
            location="SF",
            overall_score=85.0,
            tech_score=90,
            seniority_score=80,
            location_score=75,
            recommendations=[],
            summary="",
            tokens_used=650,
            actual_cost=0.002,
        )

        assert store.count_assessments() == 1

        store.delete_assessment("job_1")

        assert store.count_assessments() == 0

        store._close_db()

    def test_persistence(self, temp_db):
        """Test database persistence."""
        store1 = AssessmentStore(db_path=temp_db)
        store1.save_assessment(
            job_id="job_1",
            title="Job",
            company="Corp",
            location="SF",
            overall_score=80.0,
            tech_score=85,
            seniority_score=75,
            location_score=75,
            recommendations=[],
            summary="",
            tokens_used=650,
            actual_cost=0.002,
        )
        store1._close_db()

        store2 = AssessmentStore(db_path=temp_db)
        result = store2.get_assessment_by_id("job_1")
        assert result is not None
        assert result["title"] == "Job"
        store2._close_db()


class TestAssessmentStoreModelColumn:
    """Test per-assessment model persistence (#809 D2)."""

    @staticmethod
    def _save(store: AssessmentStore, job_id: str, **extra) -> None:
        store.save_assessment(
            job_id=job_id,
            title="Job",
            company="Corp",
            location="SF",
            overall_score=80.0,
            tech_score=85,
            seniority_score=75,
            location_score=75,
            recommendations=[],
            summary="",
            tokens_used=650,
            actual_cost=0.002,
            **extra,
        )

    @staticmethod
    def _model_of(db_path: str, job_id: str) -> Optional[str]:
        conn = sqlite3.connect(db_path)
        try:
            row = conn.execute("SELECT model FROM job_assessments WHERE job_id = ?", (job_id,)).fetchone()
        finally:
            conn.close()
        assert row is not None
        stored: Optional[str] = row[0]
        return stored

    def test_model_round_trips(self, tmp_path):
        """Model passed to save_assessment is stored on the row."""
        db_path = str(tmp_path / "assess.db")
        store = AssessmentStore(db_path=db_path)
        self._save(store, "job_1", model="claude-sonnet-5")
        store._close_db()

        assert self._model_of(db_path, "job_1") == "claude-sonnet-5"

    def test_omitted_model_stores_null(self, tmp_path):
        """Omitting model keeps the call working and stores NULL."""
        db_path = str(tmp_path / "assess.db")
        store = AssessmentStore(db_path=db_path)
        self._save(store, "job_1")
        store._close_db()

        assert self._model_of(db_path, "job_1") is None

    def test_old_schema_gains_model_column_and_is_idempotent(self, tmp_path):
        """DB created without model column gets it on open; old rows stay NULL; reopen is safe."""
        db_path = str(tmp_path / "old.db")
        conn = sqlite3.connect(db_path)
        conn.execute(
            """CREATE TABLE job_assessments (
                job_id TEXT PRIMARY KEY, title TEXT, company TEXT, location TEXT,
                overall_score REAL, tech_score REAL, seniority_score REAL, location_score REAL,
                recommendations TEXT, summary TEXT, tokens_used INTEGER,
                input_tokens INTEGER DEFAULT 0, output_tokens INTEGER DEFAULT 0,
                actual_cost REAL, assessed_date TIMESTAMP
            )"""
        )
        conn.execute(
            "INSERT INTO job_assessments (job_id, title, overall_score, tokens_used, actual_cost) "
            "VALUES ('old_job', 'Old', 70, 100, 0.001)"
        )
        conn.commit()
        conn.close()

        store = AssessmentStore(db_path=db_path)
        store._close_db()
        assert self._model_of(db_path, "old_job") is None

        reopened = AssessmentStore(db_path=db_path)
        self._save(reopened, "new_job", model="claude-haiku-5-5")
        reopened._close_db()

        conn = sqlite3.connect(db_path)
        columns = [row[1] for row in conn.execute("PRAGMA table_info(job_assessments)")]
        conn.close()
        assert columns.count("model") == 1
        assert self._model_of(db_path, "old_job") is None
        assert self._model_of(db_path, "new_job") == "claude-haiku-5-5"

    def test_fresh_db_has_model_column(self, tmp_path):
        """Fresh DB gets the model column via the migration loop, not the CREATE TABLE SQL."""
        db_path = str(tmp_path / "fresh.db")
        store = AssessmentStore(db_path=db_path)
        store._close_db()

        conn = sqlite3.connect(db_path)
        columns = [row[1] for row in conn.execute("PRAGMA table_info(job_assessments)")]
        conn.close()
        assert "model" in columns


class TestAssessmentStoreClose:
    """Test AssessmentStore public close() and context manager support."""

    def test_close_releases_connection(self, tmp_path):
        """close() makes the underlying sqlite connection unusable."""
        store = AssessmentStore(db_path=str(tmp_path / "close.db"))
        conn = store.conn
        store.close()

        with pytest.raises(sqlite3.ProgrammingError):
            conn.execute("SELECT 1")

    def test_close_is_idempotent(self, tmp_path):
        """Calling close() twice does not raise."""
        store = AssessmentStore(db_path=str(tmp_path / "close_twice.db"))
        store.close()
        store.close()

    def test_with_block_closes_on_exit(self, tmp_path):
        """Leaving the with block closes the connection."""
        with AssessmentStore(db_path=str(tmp_path / "with.db")) as store:
            conn = store.conn
            assert conn is not None
            conn.execute("SELECT 1")

        with pytest.raises(sqlite3.ProgrammingError):
            conn.execute("SELECT 1")

    def test_with_block_closes_when_body_raises(self, tmp_path):
        """An exception inside the with block still closes the connection and propagates."""
        store_ref: Optional[AssessmentStore] = None
        with pytest.raises(RuntimeError, match="boom"):
            with AssessmentStore(db_path=str(tmp_path / "raise.db")) as store:
                store_ref = store
                raise RuntimeError("boom")

        assert store_ref is not None
        with pytest.raises(sqlite3.ProgrammingError):
            store_ref.conn.execute("SELECT 1")

    def test_close_db_still_closes(self, tmp_path):
        """Legacy _close_db() still releases the connection."""
        store = AssessmentStore(db_path=str(tmp_path / "legacy.db"))
        conn = store.conn
        store._close_db()

        with pytest.raises(sqlite3.ProgrammingError):
            conn.execute("SELECT 1")
