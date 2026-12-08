"""Tests for retry_goto Cloudflare challenge and 429 handling (Issue #1275)."""

from datetime import datetime, timedelta, timezone
from email.utils import format_datetime
from unittest.mock import AsyncMock, MagicMock, patch

import pytest

from src.poc.tweak.common import _retry_after_s, retry_goto

SLEEP_PATH = "src.poc.tweak.common.asyncio.sleep"


def _resp(status: int, headers: dict | None = None) -> MagicMock:
    resp = MagicMock()
    resp.status = status
    resp.headers = headers or {}
    return resp


def _page(goto_result, title: str = "Boeing Careers") -> MagicMock:
    page = MagicMock()
    page.set_default_timeout = MagicMock()
    page.title = AsyncMock(return_value=title)
    if isinstance(goto_result, list):
        page.goto = AsyncMock(side_effect=goto_result)
    else:
        page.goto = AsyncMock(return_value=goto_result)
    return page


class TestRetryGoto:
    """Behaviour of retry_goto for status codes, challenges and exceptions."""

    @pytest.mark.asyncio
    async def test_200_returns_true_with_single_goto(self):
        page = _page(_resp(200))
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com") is True
        assert page.goto.await_count == 1
        sleep.assert_not_awaited()

    @pytest.mark.asyncio
    async def test_challenge_title_with_429_returns_false_without_retry(self):
        page = _page(_resp(429), title="Just a moment...")
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com", max_attempts=3) is False
        assert page.goto.await_count == 1
        sleep.assert_not_awaited()

    @pytest.mark.asyncio
    async def test_challenge_title_on_200_returns_false_without_retry(self):
        page = _page(_resp(200), title="Just a moment...")
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com", max_attempts=3) is False
        assert page.goto.await_count == 1
        sleep.assert_not_awaited()

    @pytest.mark.asyncio
    async def test_429_then_200_sleeps_minimum_and_returns_true(self):
        page = _page([_resp(429), _resp(200)])
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com") is True
        assert page.goto.await_count == 2
        sleep.assert_awaited_once_with(60.0)

    @pytest.mark.asyncio
    async def test_429_with_retry_after_seconds_uses_header_value(self):
        page = _page([_resp(429, {"retry-after": "90"}), _resp(200)])
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com") is True
        sleep.assert_awaited_once_with(90.0)

    @pytest.mark.asyncio
    async def test_429_with_large_retry_after_is_capped(self):
        page = _page([_resp(429, {"retry-after": "500"}), _resp(200)])
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com") is True
        sleep.assert_awaited_once_with(120.0)

    @pytest.mark.asyncio
    async def test_429_twice_returns_false_after_two_gotos(self):
        page = _page([_resp(429), _resp(429), _resp(200)])
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com", max_attempts=3) is False
        assert page.goto.await_count == 2
        assert sleep.await_count == 1

    @pytest.mark.asyncio
    async def test_503_then_200_backs_off_one_second(self):
        page = _page([_resp(503), _resp(200)])
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com") is True
        assert page.goto.await_count == 2
        sleep.assert_awaited_once_with(1)

    @pytest.mark.asyncio
    async def test_persistent_503_exhausts_attempts(self):
        page = _page([_resp(503), _resp(503), _resp(503)])
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com", max_attempts=3) is False
        assert page.goto.await_count == 3
        assert [c.args[0] for c in sleep.await_args_list] == [1, 2]

    @pytest.mark.asyncio
    async def test_exception_then_200_retries_with_backoff(self):
        page = _page([RuntimeError("boom"), _resp(200)])
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com") is True
        assert page.goto.await_count == 2
        sleep.assert_awaited_once_with(1)

    @pytest.mark.asyncio
    async def test_persistent_exception_returns_false_after_max_attempts(self):
        page = _page(RuntimeError("boom"))
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com", max_attempts=3) is False
        assert page.goto.await_count == 3
        assert [c.args[0] for c in sleep.await_args_list] == [1, 2]

    @pytest.mark.asyncio
    async def test_none_response_returns_true(self):
        page = _page(None)
        with patch(SLEEP_PATH, new_callable=AsyncMock) as sleep:
            assert await retry_goto(page, "https://example.com") is True
        sleep.assert_not_awaited()


class TestRetryAfterSeconds:
    """Parsing of the Retry-After header value."""

    def test_seconds_value(self):
        assert _retry_after_s("90") == 90.0

    def test_http_date_in_future_returns_positive_delay(self):
        when = datetime.now(timezone.utc) + timedelta(seconds=100)
        result = _retry_after_s(format_datetime(when, usegmt=True))
        assert result is not None
        assert 95.0 <= result <= 100.0

    def test_http_date_in_past_returns_zero(self):
        assert _retry_after_s("Wed, 21 Oct 2015 07:28:00 GMT") == 0.0

    def test_garbage_returns_none(self):
        assert _retry_after_s("soon, maybe") is None

    def test_missing_returns_none(self):
        assert _retry_after_s(None) is None

    def test_negative_seconds_clamped_to_zero(self):
        assert _retry_after_s("-5") == 0.0
