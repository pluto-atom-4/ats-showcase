"""Smoke tests for src.nlp.company_parsers routing and per-company requirement parsing."""

from src.nlp.company_parsers import BlueOriginParser, BoeingParser, GenericParser, get_parser

BLUE_ORIGIN_TEXT = """## Minimum Qualifications
- Bachelor's degree in engineering or a related field
- Experience with embedded flight software
- Must be able to work on-site in Huntsville

5+ years experience in distributed systems.
Active security clearance is a plus.
"""

BOEING_TEXT = """### Basic Qualifications
- Bachelor's Degree in Computer Science or a related field
- 3+ years of experience with C++ development
### Preferred Qualifications
- Experience with Kubernetes clusters
"""

GENERIC_TEXT = """## Basic Qualifications
- Bachelor's degree or equivalent practical experience
- 5+ years of experience building web services
"""


def test_get_parser_routes_by_company_name() -> None:
    assert isinstance(get_parser("Blue Origin"), BlueOriginParser)
    assert isinstance(get_parser("boeing"), BoeingParser)
    assert isinstance(get_parser("unknown co"), GenericParser)


def test_blue_origin_parse_requirements_extracts_bullets_years_and_background_check() -> None:
    result = BlueOriginParser().parse_requirements(BLUE_ORIGIN_TEXT)

    assert "Experience with embedded flight software" in result
    assert any("5+ years" in item for item in result)
    assert "Blue's Standard Background Check" in result


def test_boeing_parse_requirements_tags_preferred_and_keeps_degree() -> None:
    result = BoeingParser().parse_requirements(BOEING_TEXT)

    assert result
    assert any("(Preferred)" in item for item in result)
    assert "Bachelor's Degree" in result


def test_generic_parse_requirements_returns_nonempty_for_basic_qualifications() -> None:
    result = GenericParser().parse_requirements(GENERIC_TEXT)

    assert result
