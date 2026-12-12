"""TokenCounter.estimate_cost prices claude-haiku-5-5 with the tiered calculator."""

import pytest

from src.tokenization.counter import TokenCounter


def test_haiku_estimate_uses_second_tier() -> None:
    """200k input at $0.50 + 1k output at $2.50 = $0.1025."""
    assert TokenCounter(model="claude-haiku-5-5").estimate_cost(200_000, 1_000) == pytest.approx(0.1025)


def test_sonnet_estimate_unchanged() -> None:
    """200k input at $3.00 + 1k output at $15.00 = $0.615."""
    assert TokenCounter(model="claude-sonnet-5").estimate_cost(200_000, 1_000) == pytest.approx(0.615)
