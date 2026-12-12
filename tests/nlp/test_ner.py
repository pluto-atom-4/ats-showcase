"""Smoke tests for src.nlp.ner.JobNERExtractor public methods."""

from typing import Any

import pytest

from src.nlp.ner import JobNERExtractor

JOB_TEXT = """
About the role: We are hiring a software engineer to build backend services.

## Minimum Qualifications
- 5+ years of experience in Python
- Bachelor's Degree in Computer Science or a related field

Experience with distributed systems is required.
"""


@pytest.fixture
def extractor(spacy_model: Any, monkeypatch: pytest.MonkeyPatch) -> JobNERExtractor:
    monkeypatch.setattr("src.nlp.ner.spacy.load", lambda model: spacy_model)
    return JobNERExtractor(company_name=None)


def test_extract_skills_with_confidence_returns_dict(extractor: JobNERExtractor) -> None:
    result = extractor.extract_skills_with_confidence(JOB_TEXT)

    assert isinstance(result, dict)


def test_extract_skills_returns_set(extractor: JobNERExtractor) -> None:
    result = extractor.extract_skills(JOB_TEXT)

    assert isinstance(result, set)
    assert all(isinstance(skill, str) for skill in result)


def test_extract_technologies_with_confidence_returns_dict(extractor: JobNERExtractor) -> None:
    result = extractor.extract_technologies_with_confidence(JOB_TEXT)

    assert isinstance(result, dict)


def test_extract_technologies_returns_set(extractor: JobNERExtractor) -> None:
    result = extractor.extract_technologies(JOB_TEXT)

    assert isinstance(result, set)
    assert all(isinstance(tech, str) for tech in result)


def test_extract_narrative_requirements_returns_set(extractor: JobNERExtractor) -> None:
    result = extractor.extract_narrative_requirements(JOB_TEXT)

    assert isinstance(result, set)


def test_extract_narrative_skills_returns_set(extractor: JobNERExtractor) -> None:
    result = extractor.extract_narrative_skills(JOB_TEXT)

    assert isinstance(result, set)


def test_extract_narrative_qualifications_returns_set(extractor: JobNERExtractor) -> None:
    result = extractor.extract_narrative_qualifications(JOB_TEXT)

    assert isinstance(result, set)


def test_extract_requirements_with_confidence_returns_dict(extractor: JobNERExtractor) -> None:
    result = extractor.extract_requirements_with_confidence(JOB_TEXT)

    assert isinstance(result, dict)


def test_extract_requirements_returns_nonempty_set(extractor: JobNERExtractor) -> None:
    result = extractor.extract_requirements(JOB_TEXT)

    assert isinstance(result, set)
    assert result


def test_extract_all_with_confidence_returns_dict(extractor: JobNERExtractor) -> None:
    result = extractor.extract_all_with_confidence(JOB_TEXT)

    assert isinstance(result, dict)


def test_extract_all_returns_dict(extractor: JobNERExtractor) -> None:
    result = extractor.extract_all(JOB_TEXT)

    assert isinstance(result, dict)
