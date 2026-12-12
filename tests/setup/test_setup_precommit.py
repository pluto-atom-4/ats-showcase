"""Tests for src/setup/setup_precommit.py (issue #1331).

Every subprocess call is replaced by a fake recorder. No real hook is installed,
no git state changes, and files live under tmp_path only.
"""

import subprocess
from pathlib import Path
from typing import Any

import pytest

from src.setup import setup_precommit
from src.setup.setup_precommit import PreCommitSetup


class FakeRun:
    """Stands in for subprocess.run; records calls and returns scripted codes."""

    def __init__(self, returncode: int = 0, stdout: str = "", raises: Exception | None = None) -> None:
        self.returncode = returncode
        self.stdout = stdout
        self.raises = raises
        self.calls: list[list[str]] = []

    def __call__(self, cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
        self.calls.append(cmd)
        if self.raises is not None:
            raise self.raises
        return subprocess.CompletedProcess(cmd, self.returncode, stdout=self.stdout, stderr="boom")


@pytest.fixture
def fake_run(monkeypatch: pytest.MonkeyPatch) -> FakeRun:
    """Replace subprocess.run so no real command executes."""
    fake = FakeRun()
    monkeypatch.setattr(setup_precommit.subprocess, "run", fake)
    return fake


@pytest.fixture
def project(tmp_path: Path) -> Path:
    """Fake project root with .git dir and pre-commit config."""
    (tmp_path / ".git").mkdir()
    (tmp_path / ".pre-commit-config.yaml").write_text("repos: []\n", encoding="utf-8")
    return tmp_path


@pytest.fixture
def setup_mgr(project: Path) -> PreCommitSetup:
    return PreCommitSetup(project_root=project)


class TestInit:
    def test_explicit_root_sets_config_path(self, project: Path) -> None:
        mgr = PreCommitSetup(project_root=project)
        assert mgr.project_root == project
        assert mgr.config_file == project / ".pre-commit-config.yaml"

    def test_default_root_is_repo_root(self) -> None:
        mgr = PreCommitSetup()
        assert (mgr.project_root / "src" / "setup" / "setup_precommit.py").exists()


class TestRunCommand:
    def test_success_without_capture_returns_empty_output(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        assert setup_mgr._run_command(["git", "--version"]) == (0, "")
        assert fake_run.calls == [["git", "--version"]]

    def test_capture_returns_stdout(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        fake_run.stdout = "git version 2.0\n"
        assert setup_mgr._run_command(["git", "--version"], capture_output=True) == (0, "git version 2.0\n")

    def test_nonzero_with_check_raises_called_process_error(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        fake_run.returncode = 3
        with pytest.raises(subprocess.CalledProcessError):
            setup_mgr._run_command(["pre-commit", "run"])

    def test_nonzero_with_capture_raises_runtime_error(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        fake_run.returncode = 1
        with pytest.raises(RuntimeError, match="Command failed"):
            setup_mgr._run_command(["pre-commit", "run"], capture_output=True)

    def test_nonzero_without_check_returns_code(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        fake_run.returncode = 2
        assert setup_mgr._run_command(["pre-commit", "run"], check=False) == (2, "")

    def test_missing_binary_raises_runtime_error(
        self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setattr(setup_precommit.subprocess, "run", FakeRun(raises=FileNotFoundError()))
        with pytest.raises(RuntimeError, match="Command not found: pre-commit"):
            setup_mgr._run_command(["pre-commit", "--version"])

    def test_cwd_is_project_root(
        self, setup_mgr: PreCommitSetup, project: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        seen: dict[str, Any] = {}

        def spy(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            seen.update(kwargs)
            return subprocess.CompletedProcess(cmd, 0, stdout="", stderr="")

        monkeypatch.setattr(setup_precommit.subprocess, "run", spy)
        setup_mgr._run_command(["git", "--version"])
        assert seen["cwd"] == project


class TestValidateConfig:
    def test_missing_config_returns_false_without_running(self, tmp_path: Path, fake_run: FakeRun) -> None:
        assert PreCommitSetup(project_root=tmp_path).validate_config() is False
        assert fake_run.calls == []

    def test_success(self, setup_mgr: PreCommitSetup, fake_run: FakeRun, capsys: pytest.CaptureFixture[str]) -> None:
        assert setup_mgr.validate_config() is True
        assert fake_run.calls == [["pre-commit", "validate-config"]]
        assert "Config validated" in capsys.readouterr().out

    def test_failure_returns_false(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        fake_run.returncode = 1
        assert setup_mgr.validate_config() is False


class TestInstallHooks:
    def test_success(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        assert setup_mgr.install_hooks() is True
        assert fake_run.calls == [["pre-commit", "install"]]

    def test_failure_returns_false(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        fake_run.returncode = 1
        assert setup_mgr.install_hooks() is False


class TestRunAllHooks:
    def test_success(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        assert setup_mgr.run_all_hooks() is True
        assert fake_run.calls == [["pre-commit", "run", "--all-files"]]

    def test_fixable_failure_returns_false(
        self, setup_mgr: PreCommitSetup, fake_run: FakeRun, capsys: pytest.CaptureFixture[str]
    ) -> None:
        fake_run.returncode = 1
        assert setup_mgr.run_all_hooks() is False
        assert "Some files need fixing" in capsys.readouterr().out

    def test_unexpected_error_returns_false(self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(setup_precommit.subprocess, "run", FakeRun(raises=OSError("disk")))
        assert setup_mgr.run_all_hooks() is False


class TestPrerequisites:
    def test_check_git_missing_dot_git_returns_false_without_running(self, tmp_path: Path, fake_run: FakeRun) -> None:
        assert PreCommitSetup(project_root=tmp_path).check_git_installed() is False
        assert fake_run.calls == []

    def test_check_git_ok(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        assert setup_mgr.check_git_installed() is True
        assert fake_run.calls == [["git", "--version"]]

    def test_check_git_command_missing(self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(setup_precommit.subprocess, "run", FakeRun(raises=FileNotFoundError()))
        assert setup_mgr.check_git_installed() is False

    def test_check_pre_commit_ok(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        assert setup_mgr.check_pre_commit_installed() is True
        assert fake_run.calls == [["pre-commit", "--version"]]

    def test_check_pre_commit_missing(self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch) -> None:
        monkeypatch.setattr(setup_precommit.subprocess, "run", FakeRun(raises=FileNotFoundError()))
        assert setup_mgr.check_pre_commit_installed() is False


class TestSetupFlow:
    def test_full_flow_returns_zero(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        assert setup_mgr.setup() == 0
        assert fake_run.calls == [
            ["git", "--version"],
            ["pre-commit", "--version"],
            ["pre-commit", "validate-config"],
            ["pre-commit", "install"],
            ["pre-commit", "run", "--all-files"],
        ]

    def test_skip_full_run_omits_run_all_files(self, setup_mgr: PreCommitSetup, fake_run: FakeRun) -> None:
        assert setup_mgr.setup(skip_full_run=True) == 0
        assert ["pre-commit", "run", "--all-files"] not in fake_run.calls

    def test_missing_git_stops_early(self, tmp_path: Path, fake_run: FakeRun) -> None:
        assert PreCommitSetup(project_root=tmp_path).setup() == 1
        assert fake_run.calls == []

    def test_missing_pre_commit_stops_before_validate(
        self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        calls: list[list[str]] = []

        def run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            calls.append(cmd)
            if cmd == ["pre-commit", "--version"]:
                raise FileNotFoundError()
            return subprocess.CompletedProcess(cmd, 0, stdout="", stderr="")

        monkeypatch.setattr(setup_precommit.subprocess, "run", run)
        assert setup_mgr.setup() == 1
        assert ["pre-commit", "validate-config"] not in calls

    def test_validate_failure_returns_one(self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch) -> None:
        calls: list[list[str]] = []

        def run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            calls.append(cmd)
            code = 1 if cmd == ["pre-commit", "validate-config"] else 0
            return subprocess.CompletedProcess(cmd, code, stdout="", stderr="")

        monkeypatch.setattr(setup_precommit.subprocess, "run", run)
        assert setup_mgr.setup(skip_full_run=True) == 1
        assert ["pre-commit", "install"] not in calls

    def test_install_failure_returns_one(self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch) -> None:
        calls: list[list[str]] = []

        def run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            calls.append(cmd)
            code = 1 if cmd == ["pre-commit", "install"] else 0
            return subprocess.CompletedProcess(cmd, code, stdout="", stderr="")

        monkeypatch.setattr(setup_precommit.subprocess, "run", run)
        assert setup_mgr.setup() == 1
        assert ["pre-commit", "run", "--all-files"] not in calls

    def test_hook_run_failure_still_returns_zero(
        self, setup_mgr: PreCommitSetup, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        def run(cmd: list[str], **kwargs: Any) -> subprocess.CompletedProcess[str]:
            code = 1 if cmd[:2] == ["pre-commit", "run"] else 0
            return subprocess.CompletedProcess(cmd, code, stdout="", stderr="")

        monkeypatch.setattr(setup_precommit.subprocess, "run", run)
        assert setup_mgr.setup() == 0


class TestMain:
    def test_skip_full_run_flag_and_project_root(
        self, project: Path, fake_run: FakeRun, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        monkeypatch.setattr("sys.argv", ["setup_precommit", "--skip-full-run", "--project-root", str(project)])
        assert setup_precommit.main() == 0
        assert ["pre-commit", "run", "--all-files"] not in fake_run.calls
        assert ["pre-commit", "install"] in fake_run.calls

    def test_failure_exit_code_propagates(
        self, project: Path, fake_run: FakeRun, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        fake_run.returncode = 1
        monkeypatch.setattr("sys.argv", ["setup_precommit", "--project-root", str(project)])
        assert setup_precommit.main() == 1

    def test_help_exits_zero(self, monkeypatch: pytest.MonkeyPatch, capsys: pytest.CaptureFixture[str]) -> None:
        monkeypatch.setattr("sys.argv", ["setup_precommit", "--help"])
        with pytest.raises(SystemExit) as exc:
            setup_precommit.main()
        assert exc.value.code == 0
        assert "--skip-full-run" in capsys.readouterr().out
