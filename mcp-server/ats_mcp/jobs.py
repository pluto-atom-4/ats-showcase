"""In-memory registry of background crawl jobs."""

from __future__ import annotations

import asyncio
import time
import uuid
from collections.abc import Awaitable, Callable
from dataclasses import dataclass
from typing import Any, Literal

JobStatus = Literal["running", "done", "failed", "cancelled"]
Recorder = Callable[[Any], None]
Work = Callable[[Recorder], Awaitable[None]]

MAX_JOBS = 10
JOB_TIMEOUT_S = 3600.0
RETENTION_S = 1800.0


class JobLimitError(RuntimeError):
    """Raised when the registry is full and every retained job is still running."""


@dataclass
class JobState:
    status: JobStatus
    total: int
    done: int
    results: list[Any]
    started: float
    task: asyncio.Task[None] | None = None
    finished: float | None = None
    reason: str | None = None


class JobRegistry:
    """Tracks crawl jobs; finished jobs expire after RETENTION_S, running jobs are never pruned."""

    def __init__(
        self,
        *,
        clock: Callable[[], float] = time.monotonic,
        timeout_s: float = JOB_TIMEOUT_S,
    ) -> None:
        self._clock = clock
        self._timeout_s = timeout_s
        self._jobs: dict[str, JobState] = {}

    def start(self, total: int, work: Work) -> str:
        """Start `work` as a task; it reports each finished company via the recorder it receives."""
        self._prune()
        self._make_room()
        job_id = uuid.uuid4().hex
        job = JobState(status="running", total=total, done=0, results=[], started=self._clock())
        self._jobs[job_id] = job
        job.task = asyncio.create_task(self._run(job, work))
        return job_id

    def get(self, job_id: str) -> JobState | None:
        self._prune()
        return self._jobs.get(job_id)

    def cancel(self, job_id: str) -> bool:
        job = self._jobs.get(job_id)
        if job is None or job.status != "running" or job.task is None:
            return False
        job.task.cancel()
        self._finish(job, "cancelled")
        return True

    async def _run(self, job: JobState, work: Work) -> None:
        def record(result: Any) -> None:
            job.results.append(result)
            job.done += 1

        try:
            await asyncio.wait_for(self._guard(job, work, record), timeout=self._timeout_s)
        except TimeoutError:
            self._finish(job, "failed", f"timeout after {self._timeout_s:g}s")
        except asyncio.CancelledError:
            self._finish(job, "cancelled")
            raise
        else:
            self._finish(job, "done")

    async def _guard(self, job: JobState, work: Work, record: Recorder) -> None:
        try:
            await work(record)
        except Exception as exc:
            self._finish(job, "failed", repr(exc))

    def _finish(self, job: JobState, status: JobStatus, reason: str | None = None) -> None:
        if job.status != "running":
            return
        job.status = status
        job.reason = reason
        job.finished = self._clock()

    def _prune(self) -> None:
        now = self._clock()
        expired = [
            job_id
            for job_id, job in self._jobs.items()
            if job.finished is not None and now - job.finished >= RETENTION_S
        ]
        for job_id in expired:
            del self._jobs[job_id]

    def _make_room(self) -> None:
        while len(self._jobs) >= MAX_JOBS:
            finished = [(job.finished, job_id) for job_id, job in self._jobs.items() if job.finished is not None]
            if not finished:
                raise JobLimitError(f"{MAX_JOBS} crawl jobs are running; retry after one finishes")
            _, oldest = min(finished)
            del self._jobs[oldest]
