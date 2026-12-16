import asyncio
import inspect
import json
import sys
from collections.abc import Iterator, Mapping
from pathlib import Path
from typing import Any

import pytest
from mcp_types import CallToolResult

import ats_mcp.tools as tools
import ats_mcp.wrapper as wrapper
from ats_mcp import server
from ats_mcp.envelope import Envelope
from ats_mcp.wrapper import FlagKind, Runner, run_tool


def write_company_jobs(work: Path, company: str, jobs: list[dict[str, Any]]) -> Path:
    path = work / f"{company}_jobs.json"
    path.write_text(json.dumps(jobs))
    return path


def _writer(output_flag: str, payload: object) -> str:
    text = json.dumps(payload)
    return (
        "import sys, pathlib; a = sys.argv[1:]; "
        f"pathlib.Path(a[a.index({output_flag!r}) + 1]).write_text({text!r}); print('wrote output')"
    )


def _dir_writer(payload: object) -> str:
    text = json.dumps(payload)
    return (
        "import sys, pathlib; a = sys.argv[1:]; "
        f"d = pathlib.Path(a[a.index('--output-dir') + 1]); "
        f"(d / 'Acme_jobs.json').write_text({text!r}); print('wrote output')"
    )


def _child(script: str, argvs: list[list[str]]) -> Runner:
    async def spawn(argv: list[str]) -> asyncio.subprocess.Process:
        argvs.append(argv)
        return await asyncio.create_subprocess_exec(
            sys.executable,
            "-c",
            script,
            *argv,
            stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
        )

    return spawn


class Harness:
    def __init__(self, root: Path, monkeypatch: pytest.MonkeyPatch) -> None:
        self.root = root
        self.monkeypatch = monkeypatch
        self.argvs: list[list[str]] = []
        self.kwargs: list[dict[str, Any]] = []

    def install(self, script: str) -> None:
        runner = _child(script, self.argvs)
        real = run_tool

        async def spy(
            tool: str,
            module: str,
            args: Mapping[str, str],
            *,
            allowed: Mapping[str, FlagKind],
            **kwargs: Any,
        ) -> Envelope:
            self.kwargs.append(kwargs)
            return await real(tool, module, args, allowed=allowed, runner=runner, **kwargs)

        self.monkeypatch.setattr(tools, "run_tool", spy)


@pytest.fixture
def harness(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Iterator[Harness]:
    root = tmp_path / "work"
    root.mkdir()
    repo = tmp_path / "repo"
    config = repo / "config"
    config.mkdir(parents=True)
    (config / "companies.json").write_text(json.dumps({"companies": {"Acme": {"name": "Acme Corp"}}}))
    monkeypatch.setattr(wrapper, "REPO_ROOT", repo)
    monkeypatch.setattr(tools, "WORK_ROOT", root)
    monkeypatch.setattr(tools, "CONFIG_DIR", config)
    yield Harness(root, monkeypatch)


def test_crawl_details_round_trip_summarises_and_returns_path(harness: Harness) -> None:
    listing = harness.root / "listing.json"
    listing.write_text("[]")
    payload = [{"id": "1", "description": "text"}, {"id": "2", "description": ""}]
    harness.install(_writer("--output", payload))

    env = asyncio.run(tools.crawl_details(str(listing), max_jobs=5))

    assert env.ok is True
    assert env.result is not None
    assert env.result.summary == "crawl_details: jobs=2, enriched=1"
    assert env.result.counts == {"jobs": 2, "enriched": 1}
    assert env.result.output_path == str(harness.root / "listing_details.json")
    assert json.loads((harness.root / "listing_details.json").read_text()) == payload
    argv = harness.argvs[0]
    assert argv[argv.index("--max-jobs") + 1] == "5"


def test_batch_processor_round_trip_sums_counts(harness: Harness) -> None:
    source = harness.root / "details.json"
    source.write_text("[]")
    payload = [
        {"sections_detected": 3, "requirements": [{}, {}], "skills": [{}], "technologies": []},
        {"sections_detected": 2, "requirements": [], "skills": [], "technologies": [{}]},
    ]
    harness.install(_writer("--output-json", payload))

    env = asyncio.run(tools.batch_processor(str(source)))

    assert env.ok is True
    assert env.result is not None
    assert env.result.counts == {"jobs": 2, "sections": 5, "requirements": 2, "skills": 1, "technologies": 1}
    assert env.result.summary == "batch_processor: jobs=2, sections=5, requirements=2, skills=1, technologies=1"
    assert env.result.output_path == str(harness.root / "details_results.json")


@pytest.mark.parametrize("company", ["Acme", "acme corp"])
def test_batch_processor_accepts_company_key_or_name(harness: Harness, company: str) -> None:
    source = harness.root / "details.json"
    source.write_text("[]")
    harness.install(_writer("--output-json", []))

    env = asyncio.run(tools.batch_processor(str(source), company=company))

    assert env.ok is True
    assert "--company" in harness.argvs[0]


def test_batch_processor_unknown_company_is_bad_arguments(harness: Harness) -> None:
    source = harness.root / "details.json"
    source.write_text("[]")
    harness.install(_writer("--output-json", []))

    env = asyncio.run(tools.batch_processor(str(source), company="Nobody"))

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert harness.argvs == []


@pytest.mark.parametrize(
    ("allowed_name", "flag"),
    [
        ("ALLOWED_DETAILS", "--company"),
        ("ALLOWED_DETAILS", "--headless"),
        ("ALLOWED_BATCH", "--max-jobs"),
        ("ALLOWED_BATCH", "--timeout-ms"),
    ],
)
def test_flag_outside_tool_allow_list_is_bad_arguments(harness: Harness, allowed_name: str, flag: str) -> None:
    argvs: list[list[str]] = []
    args = {"--output": str(harness.root / "out.json"), flag: "x"}
    env = asyncio.run(
        run_tool(
            "probe",
            tools.DETAILS_MODULE,
            args,
            allowed=getattr(tools, allowed_name),
            runner=_child(_writer("--output", []), argvs),
            work_root=harness.root,
        )
    )
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert argvs == []


@pytest.mark.parametrize("log_level", ["debug", "error"])
def test_each_tool_passes_log_level_to_wrapper(harness: Harness, log_level: str) -> None:
    source = harness.root / "in.json"
    source.write_text("[]")
    harness.install(_writer("--output", []))
    asyncio.run(tools.crawl_details(str(source), log_level=log_level))
    asyncio.run(tools.batch_processor(str(source), log_level=log_level))
    assert [k["log_level"] for k in harness.kwargs] == [log_level, log_level]


def test_crawl_list_ok_summarises_jobs_count(harness: Harness) -> None:
    payload = [{"title": "a"}, {"title": "b"}, {"title": "c"}]
    harness.install(_dir_writer(payload))

    env = asyncio.run(tools.crawl_list("Acme"))

    assert env.ok is True
    assert env.result is not None
    assert env.result.summary == "crawl_list: jobs=3"
    assert env.result.counts == {"jobs": 3}
    assert env.result.output_path == str(harness.root / "Acme_jobs.json")
    argv = harness.argvs[0]
    assert argv[argv.index("--company") + 1] == "Acme"


def test_crawl_list_unknown_company_is_bad_arguments(harness: Harness) -> None:
    harness.install(_dir_writer([]))

    env = asyncio.run(tools.crawl_list("Nobody"))

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert harness.argvs == []


@pytest.mark.parametrize(
    ("headless", "emitted", "absent"),
    [(True, "--headless", "--no-headless"), (False, "--no-headless", "--headless")],
)
def test_crawl_list_headless_emits_exactly_one_flag(
    harness: Harness, headless: bool, emitted: str, absent: str
) -> None:
    harness.install(_dir_writer([]))

    asyncio.run(tools.crawl_list("Acme", headless=headless))

    argv = harness.argvs[0]
    assert emitted in argv
    assert absent not in argv


def test_crawl_list_passes_timeout_ms(harness: Harness) -> None:
    harness.install(_dir_writer([]))

    asyncio.run(tools.crawl_list("Acme", timeout_ms=1234))

    argv = harness.argvs[0]
    assert argv[argv.index("--timeout-ms") + 1] == "1234"


def test_crawl_list_default_dirs_unchanged(harness: Harness) -> None:
    harness.install(_dir_writer([]))

    asyncio.run(tools.crawl_list("Acme"))

    argv = harness.argvs[0]
    assert argv[argv.index("--output-dir") + 1] == str(harness.root)
    assert argv[argv.index("--config-dir") + 1] == str(tools.CONFIG_DIR)


def test_crawl_list_custom_output_dir_under_work_root_is_used(harness: Harness) -> None:
    out = harness.root / "sub"
    out.mkdir()
    payload = [{"title": "a"}]
    harness.install(_dir_writer(payload))

    env = asyncio.run(tools.crawl_list("Acme", output_dir=str(out)))

    assert env.ok is True
    assert env.result is not None
    assert env.result.output_path == str(out / "Acme_jobs.json")
    assert json.loads((out / "Acme_jobs.json").read_text()) == payload
    argv = harness.argvs[0]
    assert argv[argv.index("--output-dir") + 1] == str(out.resolve())


def test_crawl_list_output_dir_outside_work_root_is_bad_arguments(harness: Harness) -> None:
    outside = harness.root.parent / "elsewhere"
    outside.mkdir()
    harness.install(_dir_writer([]))

    env = asyncio.run(tools.crawl_list("Acme", output_dir=str(outside)))

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message.startswith("path outside work root")
    assert harness.argvs == []


@pytest.mark.parametrize(
    ("setup", "message"),
    [
        (lambda h: h.root, "config dir outside repo root"),
        (lambda h: h.root.parent / "repo" / "nope", "config dir missing or not a directory"),
        (lambda h: h.root.parent / "repo" / "config" / "companies.json", "config dir missing or not a directory"),
    ],
    ids=["outside_repo", "missing", "plain_file"],
)
def test_crawl_list_bad_config_dir_is_bad_arguments(harness: Harness, setup: Any, message: str) -> None:
    harness.install(_dir_writer([]))

    env = asyncio.run(tools.crawl_list("Nobody", config_dir=str(setup(harness))))

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == message
    assert harness.argvs == []


def test_crawl_list_company_lookup_uses_client_config_dir(harness: Harness) -> None:
    alt = harness.root.parent / "repo" / "alt"
    alt.mkdir()
    (alt / "companies.json").write_text(json.dumps({"companies": {"Beta": {"name": "Beta Ltd"}}}))
    beta_writer = (
        "import sys, pathlib; a = sys.argv[1:]; "
        "d = pathlib.Path(a[a.index('--output-dir') + 1]); "
        "(d / 'Beta_jobs.json').write_text('[]'); print('wrote output')"
    )
    harness.install(beta_writer)

    env = asyncio.run(tools.crawl_list("Beta", config_dir=str(alt)))
    assert env.ok is True
    argv = harness.argvs[0]
    assert argv[argv.index("--config-dir") + 1] == str(alt.resolve())
    assert argv[argv.index("--company") + 1] == "Beta"

    harness.argvs.clear()
    env = asyncio.run(tools.crawl_list("Acme", config_dir=str(alt)))
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert harness.argvs == []


def test_crawl_list_config_dir_validated_before_company_lookup(harness: Harness) -> None:
    harness.install(_dir_writer([]))

    env = asyncio.run(tools.crawl_list("Nobody", config_dir=str(harness.root.parent / "repo" / "nope")))

    assert env.error is not None
    assert env.error.message == "config dir missing or not a directory"


def test_crawl_list_allow_list_kinds_for_dir_flags() -> None:
    assert tools.ALLOWED_CRAWL_LIST["--config-dir"] == "config_dir"
    assert tools.ALLOWED_CRAWL_LIST["--output-dir"] == "output_dir"


def _source(harness: Harness, name: str) -> Path:
    path = harness.root / name
    path.write_text("[]")
    return path


def test_crawl_details_default_args_unchanged(harness: Harness) -> None:
    source = _source(harness, "listing.json")
    harness.install(_writer("--output", []))

    asyncio.run(tools.crawl_details(str(source)))

    argv = harness.argvs[0]
    assert argv[argv.index("--output") + 1] == str(harness.root / "listing_details.json")
    assert argv[argv.index("--config-dir") + 1] == str(tools.CONFIG_DIR)


def test_batch_processor_default_args_unchanged(harness: Harness) -> None:
    source = _source(harness, "details.json")
    harness.install(_writer("--output-json", []))

    asyncio.run(tools.batch_processor(str(source)))

    argv = harness.argvs[0]
    assert argv[argv.index("--output-json") + 1] == str(harness.root / "details_results.json")
    assert argv[argv.index("--config-dir") + 1] == str(tools.CONFIG_DIR)


def test_crawl_details_custom_output_dir_names_file_server_side(harness: Harness) -> None:
    source = _source(harness, "listing.json")
    out = harness.root / "sub"
    out.mkdir()
    payload = [{"id": "1", "description": "x"}]
    harness.install(_writer("--output", payload))

    env = asyncio.run(tools.crawl_details(str(source), output_dir=str(out)))

    assert env.ok is True
    assert env.result is not None
    assert env.result.output_path == str(out / "listing_details.json")
    assert json.loads((out / "listing_details.json").read_text()) == payload


def test_batch_processor_custom_output_dir_names_file_server_side(harness: Harness) -> None:
    source = _source(harness, "details.json")
    out = harness.root / "sub"
    out.mkdir()
    harness.install(_writer("--output-json", []))

    env = asyncio.run(tools.batch_processor(str(source), output_dir=str(out)))

    assert env.ok is True
    assert env.result is not None
    assert env.result.output_path == str(out / "details_results.json")


@pytest.mark.parametrize("tool", ["crawl_details", "batch_processor"])
def test_output_dir_outside_work_root_is_bad_arguments(harness: Harness, tool: str) -> None:
    source = _source(harness, "in.json")
    outside = harness.root.parent / "elsewhere"
    outside.mkdir()
    harness.install(_writer("--output", []))
    call = getattr(tools, tool)

    env = asyncio.run(call(str(source), output_dir=str(outside)))

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message.startswith("path outside work root")
    assert harness.argvs == []


@pytest.mark.parametrize("tool", ["crawl_details", "batch_processor"])
def test_file_name_is_not_client_controlled(tool: str) -> None:
    params = inspect.signature(getattr(tools, tool)).parameters
    assert not {"output", "output_name", "output_json", "output_path"} & set(params)


@pytest.mark.parametrize("tool", ["crawl_details", "batch_processor"])
@pytest.mark.parametrize(
    ("setup", "message"),
    [
        (lambda h: h.root, "config dir outside repo root"),
        (lambda h: h.root.parent / "repo" / "nope", "config dir missing or not a directory"),
        (lambda h: h.root.parent / "repo" / "config" / "companies.json", "config dir missing or not a directory"),
    ],
    ids=["outside_repo", "missing", "plain_file"],
)
def test_bad_config_dir_rejected_before_company_lookup(harness: Harness, tool: str, setup: Any, message: str) -> None:
    source = _source(harness, "in.json")
    harness.install(_writer("--output", []))
    call = getattr(tools, tool)
    kwargs: dict[str, Any] = {"config_dir": str(setup(harness))}
    if tool == "batch_processor":
        kwargs["company"] = "Nobody"

    env = asyncio.run(call(str(source), **kwargs))

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == message
    assert harness.argvs == []


def test_batch_company_lookup_uses_client_config_dir(harness: Harness) -> None:
    source = _source(harness, "details.json")
    alt = harness.root.parent / "repo" / "alt"
    alt.mkdir()
    (alt / "companies.json").write_text(json.dumps({"companies": {"Beta": {"name": "Beta Ltd"}}}))
    harness.install(_writer("--output-json", []))

    env = asyncio.run(tools.batch_processor(str(source), company="Beta", config_dir=str(alt)))
    assert env.ok is True
    argv = harness.argvs[0]
    assert argv[argv.index("--config-dir") + 1] == str(alt.resolve())
    assert argv[argv.index("--company") + 1] == "Beta"

    harness.argvs.clear()
    env = asyncio.run(tools.batch_processor(str(source), company="Acme", config_dir=str(alt)))
    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert harness.argvs == []


def test_details_and_batch_allow_list_kinds_for_config_dir() -> None:
    assert tools.ALLOWED_DETAILS["--config-dir"] == "config_dir"
    assert tools.ALLOWED_BATCH["--config-dir"] == "config_dir"


def test_crawl_list_without_company_is_bad_arguments(harness: Harness) -> None:
    harness.install(_dir_writer([]))

    env = asyncio.run(tools.crawl_list())

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert "company" in env.error.message
    assert harness.argvs == []


def test_crawl_list_fastmcp_call_without_company_returns_envelope(harness: Harness) -> None:
    harness.install(_dir_writer([]))
    config_dir = str(harness.root.parent / "repo" / "config")

    result = asyncio.run(
        server.mcp.call_tool("crawl_list", {"config_dir": config_dir, "output_dir": str(harness.root)})
    )

    assert isinstance(result, CallToolResult)
    assert result.structured_content is not None
    assert result.structured_content["ok"] is False
    assert result.structured_content["error"]["code"] == "bad_arguments"
    assert "company" in result.structured_content["error"]["message"]
    assert harness.argvs == []


def test_crawl_list_company_not_required_in_input_schema() -> None:
    tools_by_name = {t.name: t for t in asyncio.run(server.mcp.list_tools())}

    schema = tools_by_name["crawl_list"].input_schema
    assert "company" in schema["properties"]
    assert "company" not in schema.get("required", [])
