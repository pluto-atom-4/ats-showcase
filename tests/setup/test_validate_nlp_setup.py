"""Smoke tests for src/setup/validate_nlp_setup.py (issue #1331).

Optional deps are faked through sys.modules and subprocess.run is replaced by
a recorder, so no real pip, brew, dpkg or subprocess call happens.
"""

import subprocess
import sys
import types
from collections.abc import Callable
from types import SimpleNamespace
from typing import Any

import pytest

from src.setup import validate_nlp_setup
from src.setup.validate_nlp_setup import (
    check_system_dependencies,
    main,
    print_status,
    validate_beautifulsoup,
    validate_lxml,
    validate_markitdown,
    validate_pydantic,
    validate_python_version,
    validate_spacy,
    validate_tiktoken,
)


class FakeRun:
    """Stands in for subprocess.run; returns scripted output and records argv."""

    def __init__(self, stdout: str = "", returncode: int = 0, raises: Exception | None = None) -> None:
        self.stdout = stdout
        self.returncode = returncode
        self.raises = raises
        self.calls: list[list[str]] = []

    def __call__(self, cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
        self.calls.append(cmd)
        if self.raises is not None:
            raise self.raises
        return subprocess.CompletedProcess(cmd, self.returncode, stdout=self.stdout, stderr="")


@pytest.fixture
def fake_run(monkeypatch: pytest.MonkeyPatch) -> FakeRun:
    fake = FakeRun()
    monkeypatch.setattr(validate_nlp_setup.subprocess, "run", fake)
    return fake


def _module(name: str, **attrs: Any) -> types.ModuleType:
    mod = types.ModuleType(name)
    for key, value in attrs.items():
        setattr(mod, key, value)
    return mod


class TestPrintStatus:
    @pytest.mark.parametrize(
        ("glyph", "expected_prefix"),
        [("✅", "✅"), ("❌", "❌"), ("⚠️", "⚠️"), ("ℹ️", "ℹ️")],
    )
    def test_each_glyph_prints_component_and_details(
        self, capsys: pytest.CaptureFixture[str], glyph: str, expected_prefix: str
    ) -> None:
        print_status(glyph, "spaCy", "model loaded")
        out = capsys.readouterr().out
        assert expected_prefix in out
        assert "spaCy: model loaded" in out

    def test_unknown_glyph_prints_nothing(self, capsys: pytest.CaptureFixture[str]) -> None:
        print_status("?", "spaCy", "detail")
        assert capsys.readouterr().out == ""


class TestValidatePythonVersion:
    def test_312_passes(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(sys, "version_info", SimpleNamespace(major=3, minor=12, micro=1))
        result = validate_python_version()
        assert result["status"] == "✅"
        assert result["version"] == "3.12.1"

    def test_311_fails(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(sys, "version_info", SimpleNamespace(major=3, minor=11, micro=9))
        result = validate_python_version()
        assert result["status"] == "❌"
        assert "3.12+ required" in result["detail"]


class TestValidateSpacy:
    def test_success(self, monkeypatch: pytest.MonkeyPatch) -> None:
        loaded: list[str] = []

        def load(name: str) -> Callable[[str], str]:
            loaded.append(name)
            return lambda text: text

        monkeypatch.setitem(sys.modules, "spacy", _module("spacy", __version__="3.8.2", load=load))
        result = validate_spacy()
        assert result["status"] == "✅"
        assert result["version"] == "3.8.2"
        assert loaded == ["en_core_web_md"]

    def test_model_missing_is_warning(self, monkeypatch: pytest.MonkeyPatch) -> None:
        def load(name: str) -> None:
            raise OSError("[E050] Can't find model")

        monkeypatch.setitem(sys.modules, "spacy", _module("spacy", __version__="3.8.2", load=load))
        result = validate_spacy()
        assert result["status"] == "⚠️"
        assert "model not found" in result["detail"]

    def test_not_installed(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "spacy", None)
        result = validate_spacy()
        assert result["status"] == "❌"
        assert result["version"] == "not installed"

    def test_version_below_38_fails(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "spacy", _module("spacy", __version__="3.7.5", load=lambda name: None))
        result = validate_spacy()
        assert result["status"] == "❌"
        assert "3.8.0+ required" in result["detail"]


class TestValidateMarkitdown:
    def test_present(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "markitdown", _module("markitdown", __version__="0.1.0"))
        result = validate_markitdown()
        assert result["status"] == "✅"
        assert result["version"] == "0.1.0"

    def test_missing_falls_back_to_bs4(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "markitdown", None)
        result = validate_markitdown()
        assert result["status"] == "⚠️"
        assert result["fallback"] == "BeautifulSoup"


class TestValidateBeautifulsoup:
    def test_present(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "bs4", _module("bs4", __version__="4.12.3"))
        result = validate_beautifulsoup()
        assert result["status"] == "✅"
        assert result["version"] == "4.12.3"

    def test_missing(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "bs4", None)
        assert validate_beautifulsoup()["status"] == "❌"


class TestValidateLxml:
    def test_present(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "lxml", _module("lxml"))
        assert validate_lxml()["status"] == "✅"

    def test_missing_falls_back_to_html_parser(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "lxml", None)
        result = validate_lxml()
        assert result["status"] == "⚠️"
        assert result["fallback"] == "html.parser"


class TestValidateTiktoken:
    def test_success(self, monkeypatch: pytest.MonkeyPatch) -> None:
        class Encoding:
            def encode(self, text: str) -> list[int]:
                return [1, 2, 3, 4, 5]

        tk = _module("tiktoken", encoding_for_model=lambda model: Encoding())
        monkeypatch.setitem(sys.modules, "tiktoken", tk)
        result = validate_tiktoken()
        assert result["status"] == "✅"
        assert "test: 5 tokens" in result["detail"]

    def test_generic_exception_is_error(self, monkeypatch: pytest.MonkeyPatch) -> None:
        def boom(model: str) -> None:
            raise RuntimeError("no encoding cache")

        monkeypatch.setitem(sys.modules, "tiktoken", _module("tiktoken", encoding_for_model=boom))
        result = validate_tiktoken()
        assert result["status"] == "❌"
        assert "no encoding cache" in result["detail"]


class TestValidatePydantic:
    def test_v2_passes(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "pydantic", _module("pydantic", __version__="2.7.1"))
        result = validate_pydantic()
        assert result["status"] == "✅"
        assert result["version"] == "2.7.1"

    def test_v1_fails(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "pydantic", _module("pydantic", __version__="1.10.13"))
        result = validate_pydantic()
        assert result["status"] == "❌"
        assert "v2+ required" in result["detail"]

    def test_missing(self, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setitem(sys.modules, "pydantic", None)
        assert validate_pydantic()["status"] == "❌"


class TestCheckSystemDependencies:
    def test_linux_all_installed(
        self, monkeypatch: pytest.MonkeyPatch, fake_run: FakeRun, capsys: pytest.CaptureFixture[str]
    ) -> None:
        monkeypatch.setattr(validate_nlp_setup.platform, "system", lambda: "Linux")
        fake_run.stdout = "ii libxml2\nii libxslt\nii python3-dev\n"
        result = check_system_dependencies()
        assert result == {
            "platform": "Linux",
            "checks": {"libxml2": "✅", "libxslt": "✅", "python3-dev": "✅"},
        }
        assert all(cmd == ["dpkg", "-l"] for cmd in fake_run.calls)
        assert "Install missing" in capsys.readouterr().out

    def test_linux_missing_and_error(self, monkeypatch: pytest.MonkeyPatch, fake_run: FakeRun) -> None:
        monkeypatch.setattr(validate_nlp_setup.platform, "system", lambda: "Linux")
        fake_run.stdout = ""
        assert check_system_dependencies()["checks"] == {"libxml2": "⚠️", "libxslt": "⚠️", "python3-dev": "⚠️"}

        fake_run.raises = OSError("dpkg not found")
        assert check_system_dependencies()["checks"] == {"libxml2": "⚠️", "libxslt": "⚠️", "python3-dev": "⚠️"}

    def test_darwin_brew_results(self, monkeypatch: pytest.MonkeyPatch, fake_run: FakeRun) -> None:
        monkeypatch.setattr(validate_nlp_setup.platform, "system", lambda: "Darwin")
        fake_run.returncode = 0
        result = check_system_dependencies()
        assert result == {"platform": "Darwin", "checks": {"libxml2": "✅", "libxslt": "✅"}}
        assert fake_run.calls[0] == ["brew", "list", "libxml2"]

        fake_run.returncode = 1
        assert check_system_dependencies()["checks"] == {"libxml2": "⚠️", "libxslt": "⚠️"}

    def test_windows_skips_subprocess(self, monkeypatch: pytest.MonkeyPatch, fake_run: FakeRun) -> None:
        monkeypatch.setattr(validate_nlp_setup.platform, "system", lambda: "Windows")
        result = check_system_dependencies()
        assert result == {"platform": "Windows", "checks": {"windows_wheels": "✅"}}
        assert fake_run.calls == []


class TestMain:
    @staticmethod
    def _patch_validators(monkeypatch: pytest.MonkeyPatch, py_status: str) -> None:
        ok = {"status": "✅", "detail": "ok", "version": "x"}
        canned: dict[str, dict[str, Any]] = {
            "validate_python_version": {"status": py_status, "detail": "Python 3.11.9 found, but 3.12+ required"},
            "validate_spacy": dict(ok),
            "validate_pydantic": dict(ok),
            "validate_tiktoken": dict(ok),
            "validate_markitdown": dict(ok),
            "validate_beautifulsoup": dict(ok),
            "validate_lxml": dict(ok),
        }
        for name, value in canned.items():
            monkeypatch.setattr(validate_nlp_setup, name, lambda value=value: value)
        monkeypatch.setattr(
            validate_nlp_setup,
            "check_system_dependencies",
            lambda: {"platform": "Linux", "checks": {}},
        )

    def test_all_ok_returns_zero(self, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]) -> None:
        self._patch_validators(monkeypatch, py_status="✅")
        assert main() == 0
        assert "ALL CRITICAL COMPONENTS OK" in capsys.readouterr().out

    def test_python_fail_returns_one(self, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]) -> None:
        self._patch_validators(monkeypatch, py_status="❌")
        assert main() == 1
        out = capsys.readouterr().out
        assert "CRITICAL ISSUES FOUND" in out
        assert "3.12+ required" in out
