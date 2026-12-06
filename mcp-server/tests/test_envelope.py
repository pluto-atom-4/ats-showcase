from typing import Any

import pytest
from pydantic import ValidationError

from ats_mcp.envelope import Envelope


def _ok() -> dict[str, Any]:
    return {
        "tool": "query_jobs",
        "ok": True,
        "result": {"summary": "3 jobs", "counts": {"jobs": 3}},
        "error": None,
        "log": [],
        "meta": {"duration_ms": 12, "exit_code": 0},
    }


def _error() -> dict[str, Any]:
    return {
        "tool": "query_jobs",
        "ok": False,
        "result": None,
        "error": {"code": "timeout", "message": "took too long"},
        "log": [],
        "meta": {"duration_ms": 5000, "exit_code": None},
    }


def test_valid_ok_envelope() -> None:
    envelope = Envelope.model_validate(_ok())
    assert envelope.schema_version == 1
    assert envelope.result is not None
    assert envelope.result.counts == {"jobs": 3}


def test_valid_error_envelope() -> None:
    envelope = Envelope.model_validate(_error())
    assert envelope.ok is False
    assert envelope.error is not None
    assert envelope.error.code == "timeout"


def test_ok_with_error_set_rejected() -> None:
    data = _ok()
    data["error"] = {"code": "internal", "message": "boom"}
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)


def test_ok_with_null_result_rejected() -> None:
    data = _ok()
    data["result"] = None
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)


def test_ok_with_nonzero_exit_code_rejected() -> None:
    data = _ok()
    data["meta"]["exit_code"] = 1
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)


def test_ok_with_null_exit_code_rejected() -> None:
    data = _ok()
    data["meta"]["exit_code"] = None
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)


def test_not_ok_with_non_null_result_rejected() -> None:
    data = _error()
    data["result"] = {"summary": "partial", "counts": {}}
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)


def test_not_ok_with_null_error_rejected() -> None:
    data = _error()
    data["error"] = None
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)


def test_log_level_must_be_lower_case() -> None:
    data = _ok()
    data["log"] = [
        {"ts": "2026-12-06T10:00:00Z", "level": "Warn", "target": "crawl", "message": "slow"},
    ]
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)


def test_log_record_accepts_lower_case_level_and_fields() -> None:
    data = _ok()
    data["log"] = [
        {
            "ts": "2026-12-06T10:00:00Z",
            "level": "warn",
            "target": "crawl",
            "message": "slow",
            "fields": {"retries": 2, "host": "example.com"},
        },
    ]
    envelope = Envelope.model_validate(data)
    assert envelope.log[0].fields == {"retries": 2, "host": "example.com"}


def test_error_code_must_be_closed_list() -> None:
    data = _error()
    data["error"] = {"code": "unknown_code", "message": "nope"}
    with pytest.raises(ValidationError):
        Envelope.model_validate(data)
