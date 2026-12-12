"""Smoke tests for src.nlp.patterns public extraction helpers."""

from src.nlp.patterns import (
    extract_requirement_spans,
    extract_skill_candidates,
    extract_technologies,
)


def test_extract_technologies_finds_known_names() -> None:
    result = extract_technologies("We build services in Python on AWS with Docker.")

    assert result == {"Python", "AWS", "Docker"}


def test_extract_requirement_spans_collects_experience_degree_and_citizenship() -> None:
    text = "5+ years of experience in Python. BS in Computer Science. U.S. citizen required."

    spans = extract_requirement_spans(text)

    assert spans["years_experience"] == ["5+ years of experience"]
    assert spans["degrees"] == ["BS"]
    assert spans["citizen_status"] == ["U.S. citizen"]


def test_extract_skill_candidates_reads_bullet_lines() -> None:
    text = "* Design reviews\n- Lead the team\n"

    candidates = extract_skill_candidates(text)

    assert candidates == {"Design reviews", "Lead the team"}
