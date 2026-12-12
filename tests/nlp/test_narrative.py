"""Smoke tests for src.nlp.narrative.NarrativeRequirementExtractor."""

import re

import pytest
from spacy.language import Language

from src.nlp.narrative import NarrativeRequirementExtractor


@pytest.fixture
def extractor(spacy_model: Language) -> NarrativeRequirementExtractor:
    return NarrativeRequirementExtractor(spacy_model)


def test_extract_narrative_requirements_happy_path(extractor: NarrativeRequirementExtractor) -> None:
    text = (
        "The candidate must have experience with distributed systems and "
        "demonstrated ability to lead cross-functional teams."
    )

    result = extractor.extract_narrative_requirements(text)

    assert result
    assert any("experience" in item or "ability" in item for item in result)


def test_extract_skill_requirements_happy_path(extractor: NarrativeRequirementExtractor) -> None:
    text = "The ideal candidate has experience with Python and expertise in distributed systems."

    assert extractor.extract_skill_requirements(text)


def test_extract_qualification_requirements_happy_path(extractor: NarrativeRequirementExtractor) -> None:
    text = "Requires a B.S. Degree in Computer Science or equivalent experience."

    result = extractor.extract_qualification_requirements(text)

    assert any(re.search(r"B\.?S\.?\s+Degree", item) for item in result)


def test_extract_responsibility_requirements_happy_path(extractor: NarrativeRequirementExtractor) -> None:
    text = "She led a team of 10 engineers and developed the core platform."

    assert extractor.extract_responsibility_requirements(text)


def test_extract_soft_skills_happy_path(extractor: NarrativeRequirementExtractor) -> None:
    text = "Looking for someone with strong communication skills and a collaborative mindset."

    assert extractor.extract_soft_skills(text)
