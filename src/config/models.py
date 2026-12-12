"""LLM model configuration and validation."""

from typing import Dict, Tuple

DEFAULT_MODEL = "claude-sonnet-5"
HAIKU_5_5_MODEL = "claude-haiku-5-5"

SUPPORTED_MODELS: Dict[str, Tuple[str, float, float]] = {
    "claude-haiku-5-5": (
        "claude-haiku-5-5",
        0.10,
        0.50,
    ),
    # Stored job_assessments rows reference this ID; do not drop it.
    "claude-haiku-4-5-20251001": (
        "claude-haiku-4-5-20251001",
        0.80,
        4.00,
    ),
    "claude-sonnet-5": (
        "claude-sonnet-5",
        3.0,
        15.0,
    ),
    "claude-opus-4-8": (
        "claude-opus-4-8",
        15.0,
        75.0,
    ),
}

MODEL_ALIASES: Dict[str, str] = {
    "haiku": "claude-haiku-5-5",
    "sonnet": "claude-sonnet-5",
    "opus": "claude-opus-4-8",
}


def resolve_model_alias(model_input: str) -> str:
    """Resolve model alias to full model ID.

    Args:
        model_input: Model ID or alias (e.g., "sonnet" or "claude-sonnet-5")

    Returns:
        Full model ID
    """
    lower_input = model_input.lower()
    if lower_input in MODEL_ALIASES:
        return MODEL_ALIASES[lower_input]
    return model_input


def validate_model(model_id: str) -> None:
    """Validate model ID is supported.

    Args:
        model_id: Claude model ID or alias

    Raises:
        ValueError: If model not in SUPPORTED_MODELS
    """
    resolved_id = resolve_model_alias(model_id)

    if resolved_id not in SUPPORTED_MODELS:
        aliases = ", ".join(MODEL_ALIASES.keys())
        supported = ", ".join(SUPPORTED_MODELS.keys())
        raise ValueError(f"Invalid model: {model_id}\n  Aliases: {aliases}\n  Full IDs: {supported}")


def get_model_pricing(model_id: str) -> Tuple[float, float]:
    """Get pricing for model (input, output per 1M tokens).

    Args:
        model_id: Claude model ID or alias

    Returns:
        (input_price, output_price) per 1M tokens

    Raises:
        ValueError: If model not supported
    """
    validate_model(model_id)
    resolved_id = resolve_model_alias(model_id)
    _, input_price, output_price = SUPPORTED_MODELS[resolved_id]
    return input_price, output_price


def calculate_haiku_5_5_cost(
    input_tokens: int,
    output_tokens: int,
    cache_read_tokens: int = 0,
    cache_write_5m_tokens: int = 0,
    cache_write_1h_tokens: int = 0,
    is_batch: bool = False,
    us_only_geo: bool = False,
) -> float:
    """Estimate Haiku 5.5 cost in USD for a request."""
    total_prompt_tokens = input_tokens + cache_read_tokens + cache_write_5m_tokens + cache_write_1h_tokens

    if total_prompt_tokens <= 100_000:
        rates = {"in": 0.10, "out": 0.50, "cache_read": 0.01, "cache_write_5m": 0.125, "cache_write_1h": 0.20}
    else:
        rates = {"in": 0.50, "out": 2.50, "cache_read": 0.05, "cache_write_5m": 0.625, "cache_write_1h": 1.00}

    cost = (
        (input_tokens * rates["in"])
        + (output_tokens * rates["out"])
        + (cache_read_tokens * rates["cache_read"])
        + (cache_write_5m_tokens * rates["cache_write_5m"])
        + (cache_write_1h_tokens * rates["cache_write_1h"])
    ) / 1_000_000

    if is_batch:
        cost *= 0.5
    if us_only_geo:
        cost *= 1.1

    return cost


def calculate_model_cost(
    model_id: str,
    input_tokens: int,
    output_tokens: int,
    cache_read_tokens: int = 0,
    cache_write_5m_tokens: int = 0,
    cache_write_1h_tokens: int = 0,
    is_batch: bool = False,
    us_only_geo: bool = False,
) -> float:
    """Estimate request cost in USD for any supported model.

    Cache, batch and geo modifiers are only priced for claude-haiku-5-5; other models reject them.
    """
    resolved_id = resolve_model_alias(model_id)
    if resolved_id == HAIKU_5_5_MODEL:
        return calculate_haiku_5_5_cost(
            input_tokens,
            output_tokens,
            cache_read_tokens=cache_read_tokens,
            cache_write_5m_tokens=cache_write_5m_tokens,
            cache_write_1h_tokens=cache_write_1h_tokens,
            is_batch=is_batch,
            us_only_geo=us_only_geo,
        )
    if cache_read_tokens or cache_write_5m_tokens or cache_write_1h_tokens or is_batch or us_only_geo:
        raise ValueError(f"Cache, batch and geo pricing are only modeled for {HAIKU_5_5_MODEL}, not {resolved_id}")
    input_price, output_price = get_model_pricing(resolved_id)
    return (input_tokens / 1_000_000) * input_price + (output_tokens / 1_000_000) * output_price


def get_model_display_name(model_id: str) -> str:
    """Get short display name for model.

    Args:
        model_id: Full model ID (e.g. claude-haiku-5-5)

    Returns:
        Short name (e.g. Haiku, Sonnet, Opus)
    """
    if "haiku" in model_id.lower():
        return "Haiku"
    elif "sonnet" in model_id.lower():
        return "Sonnet"
    elif "opus" in model_id.lower():
        return "Opus"
    else:
        return model_id


def get_supported_models_list() -> str:
    """Get formatted list of supported models for help text.

    Returns:
        Comma-separated list of model IDs
    """
    return ", ".join(SUPPORTED_MODELS.keys())
