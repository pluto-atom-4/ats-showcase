"""Smoke tests for src.nlp.domains public detection and keyphrase helpers."""

from src.nlp.domains import Domain, detect_domain, get_keyphrases, get_keyphrases_auto

AEROSPACE_TEXT = "Aerospace engineer for GNC flight dynamics and launch operations."


def test_detect_domain_returns_aerospace_for_aerospace_text() -> None:
    assert detect_domain(AEROSPACE_TEXT) == Domain.AEROSPACE


def test_detect_domain_returns_general_without_signal() -> None:
    assert detect_domain("We are hiring a friendly person to join our team.") == Domain.GENERAL


def test_get_keyphrases_returns_nonempty_strings_for_aerospace() -> None:
    result = get_keyphrases(Domain.AEROSPACE)

    assert result
    assert all(isinstance(phrase, str) for phrase in result)


def test_get_keyphrases_auto_returns_nonempty_set_for_aerospace_text() -> None:
    result = get_keyphrases_auto(AEROSPACE_TEXT)

    assert isinstance(result, set)
    assert result
