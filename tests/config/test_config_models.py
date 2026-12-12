"""Tests for LLM model configuration."""

import pytest

from src.config.models import (
    DEFAULT_MODEL,
    MODEL_ALIASES,
    SUPPORTED_MODELS,
    calculate_haiku_5_5_cost,
    calculate_model_cost,
    get_model_display_name,
    get_model_pricing,
    get_supported_models_list,
    resolve_model_alias,
    validate_model,
)
from src.storage.assessment_store import AssessmentStore
from src.storage.job_store import JobStore


class TestModelConfiguration:
    """Test model registry and validation."""

    def test_default_model(self):
        """Default model is Sonnet."""
        assert DEFAULT_MODEL == "claude-sonnet-5"

    def test_supported_models_exist(self):
        """Verify all required models are registered."""
        required = {"claude-haiku-5-5", "claude-sonnet-5", "claude-opus-4-8"}
        assert required.issubset(SUPPORTED_MODELS.keys())

    def test_validate_model_accepts_valid(self):
        """validate_model accepts supported model IDs."""
        validate_model("claude-sonnet-5")
        validate_model("claude-haiku-5-5")
        validate_model("claude-opus-4-8")

    def test_validate_model_rejects_invalid(self):
        """validate_model raises ValueError for unsupported models."""
        with pytest.raises(ValueError, match="Invalid model"):
            validate_model("claude-invalid-1.0")

    def test_get_model_pricing_sonnet(self):
        """Sonnet pricing: $3/$15 per 1M."""
        input_price, output_price = get_model_pricing("claude-sonnet-5")
        assert input_price == 3.0
        assert output_price == 15.0

    def test_get_model_pricing_haiku(self):
        """Haiku 5.5 pricing: $0.10/$0.50 per 1M."""
        input_price, output_price = get_model_pricing("claude-haiku-5-5")
        assert input_price == 0.10
        assert output_price == 0.50

    def test_get_model_pricing_opus(self):
        """Opus pricing: $15/$75 per 1M."""
        input_price, output_price = get_model_pricing("claude-opus-4-8")
        assert input_price == 15.0
        assert output_price == 75.0

    def test_get_model_pricing_invalid(self):
        """get_model_pricing raises ValueError for invalid model."""
        with pytest.raises(ValueError):
            get_model_pricing("claude-invalid-1.0")

    def test_get_model_display_name(self):
        """Display names are correct."""
        assert get_model_display_name("claude-haiku-5-5") == "Haiku"
        assert get_model_display_name("claude-sonnet-5") == "Sonnet"
        assert get_model_display_name("claude-opus-4-8") == "Opus"

    def test_get_supported_models_list(self):
        """Supported models list is formatted correctly."""
        models_list = get_supported_models_list()
        assert "claude-haiku-5-5" in models_list
        assert "claude-sonnet-5" in models_list
        assert "claude-opus-4-8" in models_list
        assert "," in models_list

    def test_model_aliases_exist(self):
        """Model aliases are defined."""
        assert "haiku" in MODEL_ALIASES
        assert "sonnet" in MODEL_ALIASES
        assert "opus" in MODEL_ALIASES

    def test_resolve_model_alias_haiku(self):
        """Haiku alias resolves to full ID."""
        assert resolve_model_alias("haiku") == "claude-haiku-5-5"
        assert resolve_model_alias("Haiku") == "claude-haiku-5-5"
        assert resolve_model_alias("HAIKU") == "claude-haiku-5-5"

    def test_resolve_model_alias_sonnet(self):
        """Sonnet alias resolves to full ID."""
        assert resolve_model_alias("sonnet") == "claude-sonnet-5"
        assert resolve_model_alias("Sonnet") == "claude-sonnet-5"
        assert resolve_model_alias("SONNET") == "claude-sonnet-5"

    def test_resolve_model_alias_opus(self):
        """Opus alias resolves to full ID."""
        assert resolve_model_alias("opus") == "claude-opus-4-8"
        assert resolve_model_alias("Opus") == "claude-opus-4-8"
        assert resolve_model_alias("OPUS") == "claude-opus-4-8"

    def test_resolve_model_alias_full_id(self):
        """Full model IDs resolve to themselves."""
        assert resolve_model_alias("claude-sonnet-5") == "claude-sonnet-5"
        assert resolve_model_alias("claude-haiku-5-5") == "claude-haiku-5-5"
        assert resolve_model_alias("claude-opus-4-8") == "claude-opus-4-8"

    def test_validate_model_accepts_aliases(self):
        """validate_model accepts aliases."""
        validate_model("haiku")
        validate_model("sonnet")
        validate_model("opus")

    def test_get_model_pricing_with_alias(self):
        """get_model_pricing works with aliases."""
        input_price, output_price = get_model_pricing("haiku")
        assert input_price == 0.10
        assert output_price == 0.50

        input_price, output_price = get_model_pricing("Sonnet")
        assert input_price == 3.0
        assert output_price == 15.0

        input_price, output_price = get_model_pricing("OPUS")
        assert input_price == 15.0
        assert output_price == 75.0


class TestCalculateHaiku55Cost:
    """Test calculate_haiku_5_5_cost tiers, cache pricing, and multipliers."""

    def test_base_input_output_cost(self):
        """Base tier: $0.10 in / $0.50 out per 1M tokens."""
        assert calculate_haiku_5_5_cost(1000, 500) == pytest.approx(1000 * 0.10 / 1e6 + 500 * 0.50 / 1e6)
        assert calculate_haiku_5_5_cost(1000, 500) == pytest.approx(0.00035)

    def test_tier_switch_above_100k_prompt_tokens(self):
        """Prompt tokens above 100k switch to the $0.50 in / $2.50 out tier."""
        assert calculate_haiku_5_5_cost(100_000, 0) == pytest.approx(0.01)
        assert calculate_haiku_5_5_cost(200_000, 0) == pytest.approx(0.10)

    def test_cache_read_counts_toward_tier_threshold(self):
        """Cache reads count toward the 100k threshold and use the cache_read rate."""
        cost = calculate_haiku_5_5_cost(60_000, 0, cache_read_tokens=50_000)
        assert cost == pytest.approx(60_000 * 0.50 / 1e6 + 50_000 * 0.05 / 1e6)
        assert cost == pytest.approx(0.0325)

    def test_cache_write_pricing(self):
        """Cache writes: $0.125 per 1M for 5m, $0.20 per 1M for 1h."""
        cost = calculate_haiku_5_5_cost(0, 0, cache_write_5m_tokens=10_000, cache_write_1h_tokens=10_000)
        assert cost == pytest.approx(0.00125 + 0.002)

    def test_batch_halves_cost(self):
        """Batch requests cost half of the standard price."""
        assert calculate_haiku_5_5_cost(1000, 500, is_batch=True) == pytest.approx(0.00035 * 0.5)

    def test_us_only_geo_adds_ten_percent(self):
        """US-only geo multiplies cost by 1.1."""
        assert calculate_haiku_5_5_cost(1000, 500, us_only_geo=True) == pytest.approx(0.00035 * 1.1)


LEGACY_HAIKU_MODEL = "claude-haiku-4-5-20251001"


class TestLegacyHaikuPricing:
    """Stored rows from the legacy Haiku ID keep their original flat $0.80/$4.00 cost."""

    def test_legacy_pricing_is_flat_and_not_an_alias(self):
        """Legacy ID prices at $0.80/$4.00 per 1M and is not reachable via haiku-5-5."""
        assert get_model_pricing(LEGACY_HAIKU_MODEL) == (0.80, 4.00)
        assert LEGACY_HAIKU_MODEL not in MODEL_ALIASES.values()
        assert resolve_model_alias("haiku") == "claude-haiku-5-5"

    def test_legacy_cost_uses_flat_rate_not_tiered(self):
        """200k in at $0.80 + 1k out at $4.00 = $0.164, not the 5.5 tiered $0.1025."""
        assert calculate_model_cost(LEGACY_HAIKU_MODEL, 200_000, 1_000) == pytest.approx(0.164)

    def test_haiku_5_5_base_rate_unchanged(self):
        """claude-haiku-5-5 still prices at $0.10/$0.50 base tier."""
        assert get_model_pricing("claude-haiku-5-5") == (0.10, 0.50)
        assert calculate_model_cost("claude-haiku-5-5", 1_000, 500) == pytest.approx(0.00035)

    def test_cost_comparison_report_accepts_legacy_row(self, tmp_path):
        """A job_assessments row with the legacy model ID does not raise in the cost report."""
        db_path = str(tmp_path / "legacy.db")
        assessments = AssessmentStore(db_path)
        store = JobStore(db_path)
        try:
            store.add_job(job_id="job_legacy", title="Job", company="Co", preprocessing_version="v1.0", tokens=1000)
            conn = store.conn
            assert conn is not None
            conn.execute(
                "INSERT INTO job_assessments (job_id, model) VALUES (?, ?)",
                ("job_legacy", LEGACY_HAIKU_MODEL),
            )
            conn.commit()

            report = store.get_cost_comparison_report()

            assert report.weighted_token_rate_v1_0_usd_per_1m == pytest.approx(0.80)
        finally:
            assessments.close()
            store.close()


class TestCalculateModelCost:
    """Dispatch: claude-haiku-5-5 uses the tiered calculator, other models keep flat pricing."""

    def test_haiku_prompt_above_100k_uses_second_tier(self):
        """200k input at $0.50 + 1k output at $2.50 = $0.1025."""
        assert calculate_model_cost("claude-haiku-5-5", 200_000, 1_000) == pytest.approx(0.1025)

    def test_haiku_alias_uses_second_tier(self):
        """Alias 'haiku' resolves to the tiered calculator."""
        assert calculate_model_cost("haiku", 200_000, 1_000) == pytest.approx(0.1025)

    def test_sonnet_stays_flat(self):
        """200k input at $3.00 + 1k output at $15.00 = $0.615."""
        assert calculate_model_cost("claude-sonnet-5", 200_000, 1_000) == pytest.approx(0.615)

    def test_non_haiku_rejects_cache_batch_geo(self):
        """Flat-priced models cannot price cache, batch or geo modifiers."""
        with pytest.raises(ValueError):
            calculate_model_cost("claude-sonnet-5", 1_000, 0, cache_read_tokens=1)
        with pytest.raises(ValueError):
            calculate_model_cost("claude-sonnet-5", 1_000, 0, is_batch=True)
