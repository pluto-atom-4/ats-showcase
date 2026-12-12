"""Smoke tests for src.nlp.confidence scoring helpers."""

from src.nlp.confidence import (
    ExtractionMethod,
    average_confidence,
    build_extraction_with_confidence,
    get_confidence,
)


def test_get_confidence_returns_value_in_unit_range() -> None:
    result = get_confidence(ExtractionMethod.KEYPHRASE_EXACT)

    assert 0.0 <= result <= 1.0


def test_build_extraction_with_confidence_pairs_values_with_scores() -> None:
    result = build_extraction_with_confidence(
        {"skills": ["Python", "Docker"]},
        {"skills": [0.95, 0.5]},
    )

    assert result == {
        "skills": [
            {"value": "Python", "confidence": 0.95},
            {"value": "Docker", "confidence": 0.5},
        ]
    }


def test_average_confidence_returns_float_in_unit_range() -> None:
    items: list[dict[str, float | str]] = [
        {"value": "Python", "confidence": 0.5},
        {"value": "Docker", "confidence": 1.0},
    ]

    result = average_confidence(items)

    assert isinstance(result, float)
    assert 0.0 <= result <= 1.0
