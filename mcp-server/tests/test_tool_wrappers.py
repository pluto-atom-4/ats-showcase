import asyncio
import inspect
import json
import sys
from collections.abc import Awaitable, Callable, Iterator, Mapping
from pathlib import Path
from typing import Any

import pytest
from mcp_types import CallToolResult

import ats_mcp.tools as tools
import ats_mcp.wrapper as wrapper
from ats_mcp import jobs, server
from ats_mcp.envelope import Envelope, Meta, Result
from ats_mcp.jobs import JobRegistry, Recorder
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


@pytest.mark.parametrize(("force", "present"), [(False, False), (True, True)])
def test_crawl_list_force_flag_single_company(harness: Harness, force: bool, present: bool) -> None:
    harness.install(_dir_writer([]))

    asyncio.run(tools.crawl_list("Acme", force=force))

    argv = harness.argvs[0]
    assert argv.count("--force") == (1 if present else 0)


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


def _write_companies(harness: Harness, companies: dict[str, dict[str, Any]]) -> Path:
    config = harness.root.parent / "repo" / "config"
    config.mkdir(parents=True, exist_ok=True)
    (config / "companies.json").write_text(json.dumps({"companies": companies}))
    return config


def _company_writer(payloads: dict[str, list[dict[str, Any]] | None]) -> str:
    text = json.dumps(payloads)
    lines = [
        "import sys, pathlib, json",
        "a = sys.argv[1:]",
        f"p = json.loads({text!r})",
        "c = a[a.index('--company') + 1]",
        "if p[c] is None:",
        "    sys.exit(2)",
        "d = pathlib.Path(a[a.index('--output-dir') + 1])",
        "(d / f'{c}_jobs.json').write_text(json.dumps(p[c]))",
        "print('wrote output')",
    ]
    return "\n".join(lines)


def _warn_messages(env: Envelope) -> list[str]:
    return [record.message for record in env.log if record.level == "warn"]


def _body(env: Envelope) -> dict[str, Any]:
    assert env.result is not None
    body: dict[str, Any] = env.result.model_dump()
    return body


def _ok_list_env() -> Envelope:
    return Envelope(
        tool="crawl_list",
        ok=True,
        result=Result(summary="crawl_list: jobs=0", counts={"jobs": 0}),
        error=None,
        log=[],
        meta=Meta(duration_ms=1, exit_code=0),
    )


@pytest.fixture(autouse=True)
def fresh_job_registry(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(tools, "_REGISTRY", JobRegistry())
    monkeypatch.setattr(tools, "_JOB_OUT_DIRS", {})


POLL_LIMIT = 200_000


def _finished(state: dict[str, Any]) -> bool:
    return bool(state["status"] != "running")


async def _poll(job_id: str, reached: Callable[[dict[str, Any]], bool]) -> Envelope:
    for _ in range(POLL_LIMIT):
        env = await tools.crawl_list_status(job_id)
        if reached(_body(env)):
            return env
        await asyncio.sleep(0)
    raise AssertionError(f"job {job_id} did not reach the expected state")


async def _crawl_all(**kwargs: Any) -> Envelope:
    started = await tools.crawl_list(**kwargs)
    return await _poll(_body(started)["job_id"], _finished)


def _gated_crawl_one(gate: asyncio.Event, blocked: str) -> Callable[..., Awaitable[Envelope]]:
    async def crawl_one(key: str, out_dir: str, cfg_dir: Path, **_: Any) -> Envelope:
        if key == blocked:
            await gate.wait()
        return _ok_list_env()

    return crawl_one


def test_crawl_list_without_company_crawls_all_enabled(harness: Harness) -> None:
    _write_companies(
        harness,
        {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}, "Gamma": {"enabled": False}},
    )
    harness.install(_company_writer({"Acme": [{"title": "a"}, {"title": "b"}], "Beta": [{"title": "c"}]}))

    env = asyncio.run(_crawl_all())

    assert env.ok is True
    assert env.error is None
    assert env.meta.exit_code == 0
    assert env.result is not None
    assert env.result.summary == "crawl_list: companies=2, jobs=3"
    assert env.result.counts == {"companies": 2, "done": 2, "jobs": 3, "failed": 0}
    assert env.result.output_path == str(harness.root)
    assert env.result.model_dump()["files"] == [
        str(harness.root / "Acme_jobs.json"),
        str(harness.root / "Beta_jobs.json"),
    ]
    assert sorted(argv[argv.index("--company") + 1] for argv in harness.argvs) == ["Acme", "Beta"]
    for argv in harness.argvs:
        assert argv[argv.index("--output-dir") + 1] == str(harness.root)


@pytest.mark.parametrize("force", [False, True])
def test_crawl_list_force_reaches_all_companies_job(harness: Harness, force: bool) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})
    harness.install(_company_writer({"Acme": [], "Beta": []}))

    asyncio.run(_crawl_all(force=force))

    assert len(harness.argvs) == 2
    for argv in harness.argvs:
        assert ("--force" in argv) is force


def test_crawl_list_all_start_returns_job_handle_running(harness: Harness) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})
    harness.install(_company_writer({"Acme": [], "Beta": []}))

    async def scenario() -> None:
        started = await tools.crawl_list()
        body = _body(started)
        assert started.ok is True
        assert started.error is None
        assert body["summary"] == f"crawl_list: started job {body['job_id']}"
        assert body["status"] == "running"
        assert body["counts"] == {"companies": 2, "done": 0, "jobs": 0, "failed": 0}
        await _poll(body["job_id"], _finished)

    asyncio.run(scenario())


def test_crawl_list_status_reports_partial_progress_while_running(
    harness: Harness, monkeypatch: pytest.MonkeyPatch
) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})

    async def scenario() -> None:
        gate = asyncio.Event()
        monkeypatch.setattr(tools, "_crawl_one", _gated_crawl_one(gate, blocked="Beta"))
        job_id = _body(await tools.crawl_list())["job_id"]

        partial = await _poll(job_id, lambda s: s["counts"]["done"] == 1)
        body = _body(partial)
        assert partial.ok is True
        assert body["status"] == "running"
        assert body["counts"] == {"companies": 2, "done": 1, "jobs": 0, "failed": 0}
        assert body["failed"] == []

        gate.set()
        final = _body(await _poll(job_id, _finished))
        assert final["status"] == "done"
        assert final["counts"] == {"companies": 2, "done": 2, "jobs": 0, "failed": 0}

    asyncio.run(scenario())


def test_crawl_list_status_and_cancel_unknown_id_is_bad_arguments() -> None:
    for env in (asyncio.run(tools.crawl_list_status("nope")), asyncio.run(tools.crawl_list_cancel("nope"))):
        assert env.ok is False
        assert env.result is None
        assert env.error is not None
        assert env.error.code == "bad_arguments"
        assert env.error.message == "unknown job_id: nope"


def test_cancel_stops_running_job_and_second_cancel_is_idempotent(
    harness: Harness, monkeypatch: pytest.MonkeyPatch
) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})

    async def scenario() -> None:
        gate = asyncio.Event()
        monkeypatch.setattr(tools, "_crawl_one", _gated_crawl_one(gate, blocked="Beta"))
        job_id = _body(await tools.crawl_list())["job_id"]
        await _poll(job_id, lambda s: s["counts"]["done"] == 1)

        for _ in range(2):
            env = await tools.crawl_list_cancel(job_id)
            assert env.ok is True
            assert env.error is None
            assert _body(env)["status"] == "cancelled"
            assert _body(env)["counts"] == {"companies": 2, "done": 1, "jobs": 0, "failed": 0}

        for _ in range(3):
            await asyncio.sleep(0)
        assert _body(await tools.crawl_list_status(job_id))["status"] == "cancelled"

    asyncio.run(scenario())


def test_cancel_finished_job_returns_terminal_status(harness: Harness) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}})
    harness.install(_company_writer({"Acme": []}))

    async def scenario() -> None:
        job_id = _body(await tools.crawl_list())["job_id"]
        await _poll(job_id, _finished)
        env = await tools.crawl_list_cancel(job_id)
        assert env.ok is True
        assert _body(env)["status"] == "done"

    asyncio.run(scenario())


def test_job_level_failure_is_ok_with_failed_status(harness: Harness, monkeypatch: pytest.MonkeyPatch) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})

    async def boom(*_: Any, **__: Any) -> Envelope:
        raise RuntimeError("boom")

    monkeypatch.setattr(tools, "_crawl_one", boom)

    async def scenario() -> None:
        job_id = _body(await tools.crawl_list())["job_id"]
        env = await _poll(job_id, _finished)
        body = _body(env)
        assert env.ok is True
        assert env.error is None
        assert body["status"] == "failed"
        assert "boom" in body["summary"]
        assert body["counts"] == {"companies": 2, "done": 0, "jobs": 0, "failed": 0}
        assert body["files"] == []

    asyncio.run(scenario())


def test_second_crawl_all_while_running_is_rejected(harness: Harness, monkeypatch: pytest.MonkeyPatch) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})

    async def scenario() -> None:
        gate = asyncio.Event()
        monkeypatch.setattr(tools, "_crawl_one", _gated_crawl_one(gate, blocked="Beta"))
        job_id = _body(await tools.crawl_list())["job_id"]

        second = await tools.crawl_list()
        assert second.ok is False
        assert second.result is None
        assert second.error is not None
        assert second.error.code == "bad_arguments"
        assert second.error.message == f"crawl already running (job {job_id})"

        gate.set()
        await _poll(job_id, _finished)
        third = await tools.crawl_list()
        assert third.ok is True
        await _poll(_body(third)["job_id"], _finished)

    asyncio.run(scenario())


def test_registry_full_is_bad_arguments(harness: Harness, monkeypatch: pytest.MonkeyPatch) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}})
    monkeypatch.setattr(jobs, "MAX_JOBS", 1)

    async def blocked(record: Recorder) -> None:
        await asyncio.Event().wait()

    async def scenario() -> None:
        tools._REGISTRY.start(1, blocked)
        env = await tools.crawl_list()
        assert env.ok is False
        assert env.result is None
        assert env.error is not None
        assert env.error.code == "bad_arguments"
        assert "crawl jobs are running" in env.error.message

    asyncio.run(scenario())
    assert harness.argvs == []


def test_crawl_list_all_partial_failure_is_ok_with_failed_count(harness: Harness) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})
    harness.install(_company_writer({"Acme": None, "Beta": [{"title": "c"}]}))

    env = asyncio.run(_crawl_all())

    assert env.ok is True
    assert env.error is None
    assert _body(env)["status"] == "done"
    assert env.result is not None
    assert env.result.counts == {"companies": 2, "done": 2, "jobs": 1, "failed": 1}
    assert env.result.model_dump()["files"] == [str(harness.root / "Beta_jobs.json")]
    assert env.meta.exit_code == 0
    assert [argv[argv.index("--company") + 1] for argv in harness.argvs] == ["Acme", "Beta"]
    assert (harness.root / "Beta_jobs.json").exists()
    assert _warn_messages(env) == ["1 of 2 companies failed: Acme: exit 2"]


def test_crawl_list_all_two_failures_of_three_counts_both(harness: Harness) -> None:
    _write_companies(
        harness,
        {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}, "Gamma": {"name": "Gamma Inc"}},
    )
    harness.install(_company_writer({"Acme": None, "Beta": None, "Gamma": [{"title": "g"}]}))

    env = asyncio.run(_crawl_all())

    assert env.ok is True
    assert _body(env)["status"] == "done"
    assert env.result is not None
    assert env.result.counts == {"companies": 3, "done": 3, "jobs": 1, "failed": 2}
    assert env.result.model_dump()["files"] == [str(harness.root / "Gamma_jobs.json")]
    assert _warn_messages(env) == ["2 of 3 companies failed: Acme: exit 2, Beta: exit 2"]


def test_crawl_list_all_every_company_failing_is_done_with_failed_counts(harness: Harness) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})
    harness.install(_company_writer({"Acme": None, "Beta": None}))

    env = asyncio.run(_crawl_all())

    assert env.ok is True
    assert env.error is None
    assert _body(env)["status"] == "done"
    assert env.result is not None
    assert env.result.counts == {"companies": 2, "done": 2, "jobs": 0, "failed": 2}
    assert [(f["company"], f["exit_code"]) for f in _body(env)["failed"]] == [("Acme", 2), ("Beta", 2)]
    assert _warn_messages(env) == ["2 of 2 companies failed: Acme: exit 2, Beta: exit 2"]
    assert len(harness.argvs) == 2


def test_crawl_list_all_part_way_failure_is_failed_with_partial_files(
    harness: Harness, monkeypatch: pytest.MonkeyPatch
) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}, "Beta": {"name": "Beta Ltd"}})
    harness.install(_company_writer({"Acme": [{"title": "a"}], "Beta": [{"title": "b"}]}))
    real_crawl_one = tools._crawl_one

    async def crawl_one(key: str, *args: Any, **kwargs: Any) -> Envelope:
        if key == "Beta":
            raise RuntimeError("boom")
        return await real_crawl_one(key, *args, **kwargs)

    monkeypatch.setattr(tools, "_crawl_one", crawl_one)

    env = asyncio.run(_crawl_all())

    assert env.ok is True
    assert env.error is None
    assert _body(env)["status"] == "failed"
    assert env.result is not None
    assert env.result.counts["done"] == 1
    assert env.result.model_dump()["files"] == [str(harness.root / "Acme_jobs.json")]


def test_crawl_list_all_respects_alt_config_and_output_dirs(harness: Harness) -> None:
    alt = harness.root.parent / "repo" / "alt"
    alt.mkdir()
    (alt / "companies.json").write_text(json.dumps({"companies": {"Beta": {"name": "Beta Ltd"}}}))
    out = harness.root / "sub"
    out.mkdir()
    harness.install(_company_writer({"Beta": [{"title": "c"}]}))

    env = asyncio.run(_crawl_all(config_dir=str(alt), output_dir=str(out)))

    assert env.ok is True
    assert env.result is not None
    assert env.result.output_path == str(out)
    assert json.loads((out / "Beta_jobs.json").read_text()) == [{"title": "c"}]
    argv = harness.argvs[0]
    assert argv[argv.index("--config-dir") + 1] == str(alt.resolve())
    assert argv[argv.index("--output-dir") + 1] == str(out.resolve())


def test_crawl_list_all_bad_output_dir_fails_before_any_run(harness: Harness) -> None:
    _write_companies(harness, {"Acme": {"name": "Acme Corp"}})
    outside = harness.root.parent / "elsewhere"
    outside.mkdir()
    harness.install(_company_writer({"Acme": []}))

    env = asyncio.run(tools.crawl_list(output_dir=str(outside)))

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message.startswith("path outside work root")
    assert harness.argvs == []


def test_crawl_list_all_no_enabled_companies_is_bad_arguments(harness: Harness) -> None:
    _write_companies(harness, {"Gamma": {"enabled": False}})
    harness.install(_company_writer({}))

    env = asyncio.run(tools.crawl_list())

    assert env.ok is False
    assert env.error is not None
    assert env.error.code == "bad_arguments"
    assert env.error.message == "no enabled companies in config"
    assert harness.argvs == []


def test_crawl_list_fastmcp_call_without_company_returns_envelope(harness: Harness) -> None:
    harness.install(_company_writer({"Acme": []}))
    config_dir = str(harness.root.parent / "repo" / "config")

    async def scenario() -> None:
        result = await server.mcp.call_tool("crawl_list", {"config_dir": config_dir, "output_dir": str(harness.root)})
        assert isinstance(result, CallToolResult)
        assert result.structured_content is not None
        assert result.structured_content["ok"] is True
        started = result.structured_content["result"]
        assert started["status"] == "running"
        assert started["counts"] == {"companies": 1, "done": 0, "jobs": 0, "failed": 0}
        await _poll(started["job_id"], _finished)

    asyncio.run(scenario())
    assert len(harness.argvs) == 1


def test_crawl_list_company_not_required_in_input_schema() -> None:
    tools_by_name = {t.name: t for t in asyncio.run(server.mcp.list_tools())}

    schema = tools_by_name["crawl_list"].input_schema
    assert "company" in schema["properties"]
    assert "company" not in schema.get("required", [])
