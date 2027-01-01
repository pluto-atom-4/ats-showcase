"""Tests for the companies source config schema."""

import json
from pathlib import Path

import pytest

from src.config.company_schema import validate_companies

REPO_ROOT = Path(__file__).resolve().parents[2]
TRACKED_CONFIG = REPO_ROOT / "config" / "companies.json"


def test_tracked_config_companies_json_validates():
    raw = json.loads(TRACKED_CONFIG.read_text(encoding="utf-8"))
    result = validate_companies(raw["companies"], "config/companies.json")
    assert set(result) == set(raw["companies"])


def test_inline_fixture_carbon_robotics_shape():
    raw = {
        "Carbon Robotics": {
            "enabled": True,
            "name": "Carbon Robotics",
            "url": "https://carbonrobotics.example.com/careers",
            "notes": ["Uses JS-rendered listings", "Pagination via load-more"],
            "selectors": {"job_container": ".job", "title": "h3", "link": "a"},
            "crawler": {"fetch_detail": True},
        }
    }
    result = validate_companies(raw, "inline")
    assert result["Carbon Robotics"]["notes"] == [
        "Uses JS-rendered listings",
        "Pagination via load-more",
    ]


def test_inline_fixture_workday_shape():
    raw = {
        "Example Workday": {
            "name": "Example Workday",
            "url": "https://example.wd5.myworkdayjobs.example.com/careers",
            "metadata": {"ats": "workday", "tenant": "example"},
            "crawler": {"fetch_detail": False, "page_size": 20},
            "selectors": {"job_container": "li.job", "title": "a.title"},
            "fallback_selectors": {"title": "h2"},
        }
    }
    result = validate_companies(raw, "inline")
    assert result["Example Workday"]["metadata"] == {"ats": "workday", "tenant": "example"}
    assert result["Example Workday"]["fallback_selectors"] == {"title": "h2"}


def test_inline_fixture_adp_no_crawler_no_fallback_selectors():
    raw = {
        "Example ADP": {
            "name": "Example ADP",
            "url": "https://jobs.example.adp.example.com/",
            "selectors": {"job_container": ".posting", "title": ".posting-title"},
        }
    }
    result = validate_companies(raw, "inline")
    assert "crawler" not in result["Example ADP"]
    assert "fallback_selectors" not in result["Example ADP"]


def test_non_dict_companies_rejected():
    with pytest.raises(ValueError, match="inline"):
        validate_companies([{"name": "X"}], "inline")


def test_non_str_selector_value_rejected():
    raw = {"Acme": {"selectors": {"title": 5}}}
    with pytest.raises(ValueError, match="Acme"):
        validate_companies(raw, "inline")


def test_exclude_unset_injects_no_defaults():
    result = validate_companies({"Acme": {"name": "Acme"}}, "inline")
    assert result == {"Acme": {"name": "Acme"}}


def test_extra_keys_allowed_and_kept():
    raw = {"Acme": {"name": "Acme", "owner_team": "talent", "priority": 2}}
    result = validate_companies(raw, "inline")
    assert result["Acme"] == {"name": "Acme", "owner_team": "talent", "priority": 2}


def test_error_names_company():
    raw = {"Good": {"name": "Good"}, "Broken": {"notes": {"bad": "shape"}}}
    with pytest.raises(ValueError) as exc_info:
        validate_companies(raw, "inline")
    message = str(exc_info.value)
    assert message.startswith("inline:")
    assert "Broken" in message
    assert "Good" not in message
