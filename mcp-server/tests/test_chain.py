import asyncio
from typing import Any

from test_tool_wrappers import Harness, _dir_writer, _writer, harness

import ats_mcp.tools as tools
from ats_mcp.envelope import Envelope, Meta, Result

# duration_ms and log timestamps vary per run; they are excluded from comparison.
VOLATILE: dict[str, Any] = {"log": True, "meta": {"duration_ms": True}}


def _expected(tool: str, summary: str, counts: dict[str, int], output_path: str) -> Envelope:
    return Envelope(
        tool=tool,
        ok=True,
        result=Result(summary=summary, counts=counts, output_path=output_path),
        error=None,
        log=[],
        meta=Meta(duration_ms=0, exit_code=0),
    )


def test_crawl_list_crawl_details_batch_processor_chain_through_files(harness: Harness) -> None:  # noqa: F811
    harness.install(_dir_writer([{"title": "a"}, {"title": "b"}]))
    env1 = asyncio.run(tools.crawl_list("Acme"))
    assert env1.ok is True
    assert env1.result is not None
    assert env1.result.output_path == str(harness.root / "Acme_jobs.json")

    # The faked runner ignores its input; only the path handoff between stages is proven.
    harness.install(_writer("--output", [{"id": "1", "description": "x"}, {"id": "2", "description": ""}]))
    env2 = asyncio.run(tools.crawl_details(env1.result.output_path))
    assert env2.ok is True
    assert env2.result is not None
    assert env2.result.output_path == str(harness.root / "Acme_jobs_details.json")

    harness.install(
        _writer(
            "--output-json",
            [
                {"sections_detected": 3, "requirements": [{}, {}], "skills": [{}], "technologies": []},
                {"sections_detected": 2, "requirements": [], "skills": [], "technologies": [{}]},
            ],
        )
    )
    env3 = asyncio.run(tools.batch_processor(env2.result.output_path))
    assert env3.ok is True
    assert env3.result is not None
    assert env3.result.counts == {"jobs": 2, "sections": 5, "requirements": 2, "skills": 1, "technologies": 1}

    expected1 = _expected("crawl_list", "crawl_list: jobs=2", {"jobs": 2}, str(harness.root / "Acme_jobs.json"))
    expected2 = _expected(
        "crawl_details",
        "crawl_details: jobs=2, enriched=1",
        {"jobs": 2, "enriched": 1},
        str(harness.root / "Acme_jobs_details.json"),
    )
    expected3 = _expected(
        "batch_processor",
        "batch_processor: jobs=2, sections=5, requirements=2, skills=1, technologies=1",
        {"jobs": 2, "sections": 5, "requirements": 2, "skills": 1, "technologies": 1},
        str(harness.root / "Acme_jobs_details_results.json"),
    )
    for actual, expected in ((env1, expected1), (env2, expected2), (env3, expected3)):
        assert actual.meta.exit_code == 0
        assert actual.log
        assert actual.model_dump(exclude=VOLATILE) == expected.model_dump(exclude=VOLATILE)
