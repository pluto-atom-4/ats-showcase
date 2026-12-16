import asyncio
import contextlib

import pytest

from ats_mcp.jobs import MAX_JOBS, RETENTION_S, JobLimitError, JobRegistry, JobState, Recorder, Work


class FakeClock:
    def __init__(self) -> None:
        self.now = 0.0

    def __call__(self) -> float:
        return self.now


def _finishing(*results: str) -> Work:
    async def work(record: Recorder) -> None:
        for result in results:
            record(result)

    return work


def _blocked(*results: str) -> Work:
    async def work(record: Recorder) -> None:
        for result in results:
            record(result)
        await asyncio.Event().wait()

    return work


def _failing(exc: Exception) -> Work:
    async def work(record: Recorder) -> None:
        raise exc

    return work


async def _settle(registry: JobRegistry, job_id: str) -> JobState:
    job = registry.get(job_id)
    assert job is not None and job.task is not None
    with contextlib.suppress(asyncio.CancelledError):
        await job.task
    return job


def test_start_runs_to_done() -> None:
    async def main() -> None:
        registry = JobRegistry(clock=FakeClock())
        job_id = registry.start(2, _finishing("a", "b"))
        job = await _settle(registry, job_id)
        assert job.status == "done"
        assert job.total == 2
        assert job.done == 2
        assert job.results == ["a", "b"]
        assert job.reason is None

    asyncio.run(main())


def test_records_each_company_as_it_finishes() -> None:
    async def main() -> None:
        gate = asyncio.Event()

        async def work(record: Recorder) -> None:
            record("first")
            await gate.wait()
            record("second")

        registry = JobRegistry(clock=FakeClock())
        job_id = registry.start(2, work)
        await asyncio.sleep(0)
        job = registry.get(job_id)
        assert job is not None
        assert job.status == "running"
        assert job.done == 1
        assert job.results == ["first"]

        gate.set()
        job = await _settle(registry, job_id)
        assert job.status == "done"
        assert job.results == ["first", "second"]

    asyncio.run(main())


def test_failure_records_reason() -> None:
    async def main() -> None:
        registry = JobRegistry(clock=FakeClock())
        job_id = registry.start(1, _failing(RuntimeError("boom")))
        job = await _settle(registry, job_id)
        assert job.status == "failed"
        assert job.reason is not None and "boom" in job.reason

    asyncio.run(main())


def test_inner_timeout_error_is_reported_as_failure_not_overall_timeout() -> None:
    async def work(record: Recorder) -> None:
        record("partial")
        raise TimeoutError("upstream http timeout")

    async def main() -> None:
        registry = JobRegistry(clock=FakeClock())
        job_id = registry.start(2, work)
        job = await _settle(registry, job_id)
        assert job.status == "failed"
        assert job.reason is not None and "upstream http timeout" in job.reason
        assert "timeout after" not in job.reason
        assert job.results == ["partial"]

    asyncio.run(main())


def test_timeout_marks_failed_and_keeps_partial_results() -> None:
    async def main() -> None:
        registry = JobRegistry(clock=FakeClock(), timeout_s=0.05)
        job_id = registry.start(3, _blocked("partial"))
        job = await _settle(registry, job_id)
        assert job.status == "failed"
        assert job.reason is not None and "timeout" in job.reason
        assert job.results == ["partial"]
        assert job.done == 1

    asyncio.run(main())


def test_cancel_marks_cancelled_and_keeps_results() -> None:
    async def main() -> None:
        registry = JobRegistry(clock=FakeClock())
        job_id = registry.start(2, _blocked("kept"))
        await asyncio.sleep(0)
        assert registry.cancel(job_id) is True
        job = registry.get(job_id)
        assert job is not None and job.status == "cancelled"
        job = await _settle(registry, job_id)
        assert job.status == "cancelled"
        assert job.results == ["kept"]

    asyncio.run(main())


def test_cancel_finished_or_unknown_job_is_noop() -> None:
    async def main() -> None:
        registry = JobRegistry(clock=FakeClock())
        job_id = registry.start(1, _finishing("a"))
        job = await _settle(registry, job_id)
        assert registry.cancel(job_id) is False
        assert job.status == "done"
        assert registry.cancel("missing") is False

    asyncio.run(main())


def test_cap_evicts_oldest_finished_and_never_running() -> None:
    async def main() -> None:
        clock = FakeClock()
        registry = JobRegistry(clock=clock)
        running_id = registry.start(1, _blocked())
        finished_ids: list[str] = []
        for i in range(MAX_JOBS - 1):
            clock.now = float(i + 1)
            finished_ids.append(await _settle_started(registry, _finishing("x")))

        clock.now = 100.0
        new_id = await _settle_started(registry, _finishing("x"))
        assert registry.get(finished_ids[0]) is None
        assert registry.get(running_id) is not None
        assert registry.get(finished_ids[1]) is not None
        assert registry.get(new_id) is not None

        await _settle_started(registry, _finishing("x"))
        assert registry.get(finished_ids[1]) is None
        assert registry.get(running_id) is not None

    asyncio.run(main())


def test_cap_raises_when_all_retained_jobs_are_running() -> None:
    async def main() -> None:
        registry = JobRegistry(clock=FakeClock())
        running_ids = [registry.start(1, _blocked()) for _ in range(MAX_JOBS)]
        with pytest.raises(JobLimitError):
            registry.start(1, _finishing("x"))
        for job_id in running_ids:
            assert registry.get(job_id) is not None
            assert registry.cancel(job_id)
            job = await _settle(registry, job_id)
            assert job.status == "cancelled"

    asyncio.run(main())


def test_finished_job_expires_after_retention_window() -> None:
    async def main() -> None:
        clock = FakeClock()
        registry = JobRegistry(clock=clock)
        job_id = registry.start(1, _finishing("a"))
        await _settle(registry, job_id)

        clock.now = RETENTION_S - 1
        assert registry.get(job_id) is not None
        clock.now = RETENTION_S
        assert registry.get(job_id) is None

    asyncio.run(main())


def test_running_job_never_expires() -> None:
    async def main() -> None:
        clock = FakeClock()
        registry = JobRegistry(clock=clock)
        job_id = registry.start(1, _blocked())
        await asyncio.sleep(0)
        clock.now = RETENTION_S * 10
        job = registry.get(job_id)
        assert job is not None and job.status == "running"
        registry.cancel(job_id)

    asyncio.run(main())


async def _settle_started(registry: JobRegistry, work: Work) -> str:
    job_id = registry.start(1, work)
    await _settle(registry, job_id)
    return job_id
