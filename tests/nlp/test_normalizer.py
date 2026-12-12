"""Smoke tests for src.nlp.normalizer public functions."""

from src.nlp.normalizer import (
    deduplicate_requirements,
    normalize_requirement,
    normalize_requirements,
    normalize_skills,
    normalize_technologies,
)


def test_normalize_requirement_rewrites_demonstrated_experience_and_drops_parenthetical() -> None:
    result = normalize_requirement("Demonstrated experience in Python (e.g. Django)")

    assert result.startswith("Experience in")
    assert "(" not in result


def test_deduplicate_requirements_collapses_near_duplicates() -> None:
    result = deduplicate_requirements({"Experience with Python", "Experience with Python programming"})

    assert len(result) < 2


def test_normalize_requirements_returns_nonempty_strings() -> None:
    result = normalize_requirements({"Demonstrated experience in Python"})

    assert result
    assert all(req.strip() for req in result)


def test_normalize_skills_preserves_known_casing_and_capitalizes_unknown() -> None:
    assert "Python Coding" in normalize_skills({"python coding"})
    assert normalize_skills({"Mentoring"}) == {"Mentoring"}


def test_normalize_technologies_returns_input_unchanged() -> None:
    technologies = {"Python", "AWS"}

    assert normalize_technologies(technologies) == technologies
