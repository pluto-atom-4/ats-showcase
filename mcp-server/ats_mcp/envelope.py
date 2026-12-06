from datetime import datetime, timedelta
from typing import Literal, Self

from pydantic import BaseModel, ConfigDict, Field, field_validator, model_validator

LogLevel = Literal["error", "warn", "info", "debug", "trace"]
ErrorCode = Literal["bad_arguments", "timeout", "command_failed", "internal"]


class Result(BaseModel):
    model_config = ConfigDict(extra="allow")

    summary: str
    counts: dict[str, int] = Field(default_factory=dict)
    output_path: str | None = None


class ErrorInfo(BaseModel):
    code: ErrorCode
    message: str


class LogRecord(BaseModel):
    ts: datetime
    level: LogLevel
    target: str
    message: str
    fields: dict[str, str | int] | None = None

    @field_validator("ts")
    @classmethod
    def _ts_is_utc(cls, value: datetime) -> datetime:
        if value.utcoffset() != timedelta(0):
            raise ValueError("ts must be RFC 3339 UTC")
        return value


class Meta(BaseModel):
    model_config = ConfigDict(extra="allow")

    duration_ms: int
    exit_code: int | None


class Envelope(BaseModel):
    schema_version: Literal[1] = 1
    tool: str
    ok: bool
    result: Result | None
    error: ErrorInfo | None
    log: list[LogRecord]
    meta: Meta

    @model_validator(mode="after")
    def _check_invariants(self) -> Self:
        if self.ok != (self.error is None):
            raise ValueError("ok must equal (error is None)")
        if self.ok and self.result is None:
            raise ValueError("ok envelope requires a result")
        if self.ok and self.meta.exit_code != 0:
            raise ValueError("ok envelope requires meta.exit_code == 0")
        if not self.ok and self.result is not None:
            raise ValueError("error envelope requires result to be null")
        return self
