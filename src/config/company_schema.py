"""Pydantic schema for the companies source config."""

from typing import Any

from pydantic import BaseModel, ConfigDict, TypeAdapter, ValidationError


class CompanyConfig(BaseModel):
    """One company entry; unknown keys are kept, unset keys stay unset."""

    model_config = ConfigDict(extra="allow")

    enabled: bool = True
    name: str | None = None
    description: str | None = None
    evaluation_script: str | None = None
    url: str | None = None
    notes: str | list[str] | None = None
    metadata: dict[str, Any] | None = None
    crawler: dict[str, Any] | None = None
    selectors: dict[str, str] | None = None
    fallback_selectors: dict[str, str] | None = None


COMPANIES_ADAPTER = TypeAdapter(dict[str, CompanyConfig])


def validate_companies(raw: Any, source: str) -> dict[str, Any]:
    try:
        parsed = COMPANIES_ADAPTER.validate_python(raw)
    except ValidationError as exc:
        details = "; ".join(
            f"{'.'.join(str(part) for part in err['loc']) or '<root>'}: {err['msg']}" for err in exc.errors()
        )
        raise ValueError(f"{source}: invalid companies config: {details}") from exc
    return {key: company.model_dump(exclude_unset=True) for key, company in parsed.items()}
