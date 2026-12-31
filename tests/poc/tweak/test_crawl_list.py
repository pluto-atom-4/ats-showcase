"""Tests for crawl_list.py job extraction and company crawling."""

import json
import logging
from datetime import datetime
from typing import Any, Dict, cast
from unittest.mock import AsyncMock, MagicMock, patch

import pytest

from src.poc.tweak.crawl_list import (
    _crawl_company_with_status,
    crawl_all_companies,
    crawl_companies,
    crawl_company_jobs,
    extract_detail_page_fields,
    extract_job_from_container,
    extract_url_param,
    parse_field,
    parse_posted_date,
)


class TestExtractUrlParam:
    """Test suite for extract_url_param helper function."""

    def test_extract_url_param_single_param(self):
        """Test extracting a single parameter from URL."""
        url = "https://example.com/jobs?jobId=abc123xyz789"
        result = extract_url_param(url, "jobId")
        assert result == "abc123xyz789"

    def test_extract_url_param_multiple_params(self):
        """Test extracting one parameter when multiple exist."""
        url = "https://example.com/jobs?page=1&jobId=abc123xyz789&company=acme"
        result = extract_url_param(url, "jobId")
        assert result == "abc123xyz789"

    def test_extract_url_param_not_found(self):
        """Test that None is returned when parameter not found."""
        url = "https://example.com/jobs?page=1&company=acme"
        result = extract_url_param(url, "jobId")
        assert result is None

    def test_extract_url_param_no_query_string(self):
        """Test that None is returned when no query string exists."""
        url = "https://example.com/jobs"
        result = extract_url_param(url, "jobId")
        assert result is None

    def test_extract_url_param_malformed_url(self):
        """Test that None is returned for malformed URLs."""
        result = extract_url_param("not a url", "jobId")
        assert result is None

    def test_extract_url_param_empty_url(self):
        """Test that None is returned for empty URL."""
        result = extract_url_param("", "jobId")
        assert result is None

    def test_extract_url_param_workday_format(self):
        """Test extracting 18-char jobId from Workday-style URL."""
        url = "https://mycompany.myworkdayjobs.com/en-US/mycompany-jobs/job/abc123xyz789123456/Senior-Developer"
        result = extract_url_param(url, "jobId")
        assert result is None

    def test_extract_url_param_with_fragment(self):
        """Test extracting parameter when URL has fragment identifier."""
        url = "https://example.com/jobs?jobId=test123#section"
        result = extract_url_param(url, "jobId")
        assert result == "test123"


class TestParsePostedDate:
    """Test suite for parse_posted_date function."""

    def test_parse_posted_date_none_input(self):
        """Test that None input returns None."""
        result = parse_posted_date(None, datetime(2026, 9, 8, 10, 30))
        assert result is None

    def test_parse_posted_date_empty_string(self):
        """Test that empty string returns None."""
        result = parse_posted_date("", datetime(2026, 9, 8, 10, 30))
        assert result is None

    def test_parse_posted_date_today(self):
        """Test 'Posted Today' returns reference date."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("Posted Today", reference)
        assert result == "2026-09-08"

    def test_parse_posted_date_today_case_insensitive(self):
        """Test 'Posted Today' is case-insensitive."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("POSTED TODAY", reference)
        assert result == "2026-09-08"

    def test_parse_posted_date_yesterday(self):
        """Test 'Posted Yesterday' returns reference - 1 day."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("Posted Yesterday", reference)
        assert result == "2026-09-07"

    def test_parse_posted_date_yesterday_case_insensitive(self):
        """Test 'Posted Yesterday' is case-insensitive."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("posted yesterday", reference)
        assert result == "2026-09-07"

    def test_parse_posted_date_n_days_ago(self):
        """Test 'Posted N Days Ago' returns reference - N days."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("Posted 8 Days Ago", reference)
        assert result == "2026-08-31"

    def test_parse_posted_date_n_days_ago_single_day(self):
        """Test 'Posted 1 Days Ago' (singular 'day' variant)."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("Posted 1 Day Ago", reference)
        assert result == "2026-09-07"

    def test_parse_posted_date_n_days_ago_case_insensitive(self):
        """Test 'Posted N Days Ago' is case-insensitive."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("POSTED 5 DAYS AGO", reference)
        assert result == "2026-09-03"

    def test_parse_posted_date_30_plus_days_ago(self):
        """Test 'Posted 30+ Days Ago' returns reference - 30 days."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("Posted 30+ Days Ago", reference)
        assert result == "2026-08-09"

    def test_parse_posted_date_30_plus_days_ago_case_insensitive(self):
        """Test 'Posted 30+ Days Ago' is case-insensitive."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("posted 30+ days ago", reference)
        assert result == "2026-08-09"

    def test_parse_posted_date_garbage_text(self):
        """Test that garbage text returns None."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("Some random text", reference)
        assert result is None

    def test_parse_posted_date_whitespace_trimmed(self):
        """Test that leading/trailing whitespace is handled."""
        reference = datetime(2026, 9, 8, 10, 30)
        result = parse_posted_date("  Posted 3 Days Ago  ", reference)
        assert result == "2026-09-05"

    def test_parse_posted_date_month_boundary(self):
        """Test date calculation across month boundary."""
        reference = datetime(2026, 9, 5, 10, 30)
        result = parse_posted_date("Posted 10 Days Ago", reference)
        assert result == "2026-08-26"

    def test_parse_posted_date_year_boundary(self):
        """Test date calculation across year boundary."""
        reference = datetime(2026, 1, 5, 10, 30)
        result = parse_posted_date("Posted 10 Days Ago", reference)
        assert result == "2025-12-26"


class TestParseField:
    """Test suite for parse_field helper function."""

    def test_parse_field_basic_extraction(self):
        """Test extracting a field value after a label."""
        text = "Job types: Contract\nLocation type: Hybrid\nSkills: Python"
        result = parse_field(text, "Job types:", "Location type:")
        assert result == "Contract"

    def test_parse_field_with_next_field(self):
        """Test extracting between two labels."""
        text = "Job types: Full-Time\nLocation type: Hybrid\nSkills: Python, Java"
        result = parse_field(text, "Location type:", "Skills:")
        assert result == "Hybrid"

    def test_parse_field_without_next_field(self):
        """Test extracting to end of text when no next_field provided."""
        text = "Job types: Contract\nLocation type: Hybrid"
        result = parse_field(text, "Location type:")
        assert result is not None
        assert result.startswith("Hybrid")

    def test_parse_field_none_input(self):
        """Test that None input returns None."""
        result = parse_field(None, "Job types:", "Location type:")
        assert result is None

    def test_parse_field_label_not_found(self):
        """Test that None is returned when label not found."""
        text = "Job types: Contract\nLocation type: Hybrid"
        result = parse_field(text, "Compensation:", "Skills:")
        assert result is None

    def test_parse_field_empty_text(self):
        """Test that empty text returns None."""
        result = parse_field("", "Job types:", "Location type:")
        assert result is None

    def test_parse_field_with_whitespace(self):
        """Test that whitespace is stripped from extracted value."""
        text = "Job types:   Full-Time  \nLocation type: Hybrid"
        result = parse_field(text, "Job types:", "Location type:")
        assert result == "Full-Time"

    def test_parse_field_length_limit(self):
        """Test that extracted value is limited to 100 characters."""
        long_value = "a" * 150
        text = f"Job types: {long_value}\nLocation type: Hybrid"
        result = parse_field(text, "Job types:", "Location type:")
        assert result == "a" * 100

    def test_parse_field_multiline_value(self):
        """Test extracting multiline field values."""
        text = "Description: Senior role\nwith benefits\nLocation: Remote"
        result = parse_field(text, "Description:", "Location:")
        assert result is not None
        assert "Senior role" in result
        assert "with benefits" in result

    def test_parse_field_special_chars(self):
        """Test parsing fields with special characters."""
        text = "Salary: $120k - $150k/year\nBenefits: Healthcare, 401k"
        result = parse_field(text, "Salary:", "Benefits:")
        assert result is not None
        assert "$120k - $150k/year" in result


class TestExtractDetailPageFields:
    """Test suite for extract_detail_page_fields async function."""

    @pytest.mark.asyncio
    async def test_extract_detail_page_fields_successful(self):
        """Test successful extraction of all detail page fields."""
        page = AsyncMock()

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True

            description_elem = AsyncMock()
            description_elem.text_content = AsyncMock(return_value="Senior Python role with 5+ years experience")

            details_container = AsyncMock()
            details_container.text_content = AsyncMock(
                return_value="Job types: Contract\nLocation type: Hybrid\nSkills: Python"
            )

            compensation_elem = AsyncMock()
            compensation_elem.text_content = AsyncMock(return_value="$120k - $150k")

            async def query_selector_side_effect(sel):
                if sel == ".job-description":
                    return description_elem
                elif sel == "div.job-details":
                    return details_container
                elif sel == ".compensation":
                    return compensation_elem
                return None

            page.query_selector = AsyncMock(side_effect=query_selector_side_effect)
            page.wait_for_timeout = AsyncMock()

            selectors = {
                "detail_page_description": ".job-description",
                "detail_page_details_container": "div.job-details",
                "detail_page_compensation": ".compensation",
            }

            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=abc123", selectors)

        assert result["description"] == "Senior Python role with 5+ years experience"
        assert result["job_id"] == "abc123"
        assert result["job_type"] == "Contract"
        assert result["location_type"] == "Hybrid"
        assert result["compensation"] == "$120k - $150k"

    @pytest.mark.asyncio
    async def test_extract_detail_page_fields_navigation_failure(self):
        """Test graceful fallback when detail page navigation fails."""
        page = AsyncMock()

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = False

            selectors: dict[str, str] = {}
            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=abc123", selectors)

        assert result["description"] is None
        assert result["job_id"] == "abc123"
        assert result["job_type"] is None
        assert result["location_type"] is None
        assert result["compensation"] is None

    @pytest.mark.asyncio
    async def test_extract_detail_page_fields_partial_extraction(self):
        """Test extraction when only some fields are available."""
        page = AsyncMock()

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True

            description_elem = AsyncMock()
            description_elem.text_content = AsyncMock(return_value="Job description text")

            page.query_selector = AsyncMock(return_value=description_elem)
            page.wait_for_timeout = AsyncMock()

            selectors = {
                "detail_page_description": ".description",
            }

            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=xyz789", selectors)

        assert result["description"] == "Job description text"
        assert result["job_id"] == "xyz789"
        assert result["job_type"] is None
        assert result["location_type"] is None
        assert result["compensation"] is None

    @pytest.mark.asyncio
    async def test_extract_detail_page_fields_no_job_id_in_url(self):
        """Test extraction when jobId is not in URL."""
        page = AsyncMock()

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True

            page.query_selector = AsyncMock(return_value=None)
            page.wait_for_timeout = AsyncMock()

            selectors: dict[str, str] = {}

            result = await extract_detail_page_fields(
                page,
                "https://example.com/jobs/senior-role",
                selectors,
            )

        assert result["job_id"] is None

    @pytest.mark.asyncio
    async def test_extract_detail_page_fields_job_id_from_selector(self):
        """Test extraction of job_id from selector when URL param missing."""
        page = AsyncMock()

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True

            job_id_elem = AsyncMock()
            job_id_elem.text_content = AsyncMock(return_value="job-abc-123")

            page.query_selector = AsyncMock(return_value=job_id_elem)
            page.wait_for_timeout = AsyncMock()

            selectors = {
                "detail_page_job_id": ".job-id-field",
            }

            result = await extract_detail_page_fields(page, "https://example.com/jobs/senior-role", selectors)

        assert result["job_id"] == "job-abc-123"

    @pytest.mark.asyncio
    async def test_extract_detail_page_fields_exception_handling(self):
        """Test graceful exception handling during extraction."""
        page = AsyncMock()

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.side_effect = Exception("Navigation error")

            selectors: dict[str, str] = {}
            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=abc123", selectors)

        assert result["description"] is None
        assert result["job_type"] is None
        assert result["location_type"] is None
        assert result["compensation"] is None


class TestExtractJobFromContainer:
    """Test suite for extract_job_from_container function."""

    @pytest.mark.asyncio
    async def test_extract_job_from_container_full_schema(self):
        """Test that extract_job_from_container returns all 13 required fields."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Senior Python Developer")

        location_elem = AsyncMock()
        location_elem.text_content = AsyncMock(return_value="San Francisco, CA")

        link_elem = AsyncMock()
        link_elem.get_attribute = AsyncMock(return_value="https://example.com/jobs/123")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "location":
                return location_elem
            elif selector == "link":
                return link_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="Carbon Robotics",
            selectors={"title": "title", "location": "location", "link": "link"},
            base_url="https://example.com/",
        )

        assert result is not None
        expected_fields = {
            "id",
            "title",
            "company",
            "location",
            "url",
            "description",
            "requirements",
            "salary_min",
            "salary_max",
            "posted_date",
            "crawled_at",
            "status",
            "source_config",
        }
        assert set(result.keys()) == expected_fields

    @pytest.mark.asyncio
    async def test_extract_job_from_container_id_deterministic(self):
        """Test that same inputs produce identical job IDs (deterministic hashing)."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Python Engineer")

        location_elem = AsyncMock()
        location_elem.text_content = AsyncMock(return_value="Remote")

        link_elem = AsyncMock()
        link_elem.get_attribute = AsyncMock(return_value="https://example.com/jobs/456")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "location":
                return location_elem
            elif selector == "link":
                return link_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result1 = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TechCorp",
            selectors={"title": "title", "location": "location", "link": "link"},
            base_url="https://example.com/",
        )

        result2 = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TechCorp",
            selectors={"title": "title", "location": "location", "link": "link"},
            base_url="https://example.com/",
        )

        assert result1 is not None
        assert result2 is not None
        assert result1["id"] == result2["id"]
        assert result1["id"].startswith("workday:") or ":" in result1["id"]

    @pytest.mark.asyncio
    async def test_extract_job_from_container_no_title_returns_none(self):
        """Test that missing title returns None (existing behavior preserved)."""
        page = AsyncMock()
        container = AsyncMock()

        container.query_selector = AsyncMock(return_value=None)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TechCorp",
            selectors={"title": "title", "location": "location", "link": "link"},
            base_url="",
        )

        assert result is None

    @pytest.mark.asyncio
    async def test_extract_job_from_container_no_url_still_generates_id(self):
        """Test that missing URL doesn't prevent ID generation (fallback path works)."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Data Scientist")

        location_elem = AsyncMock()
        location_elem.text_content = AsyncMock(return_value="New York")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "location":
                return location_elem
            elif selector == "link":
                return None
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="DataCorp",
            selectors={"title": "title", "location": "location", "link": "link"},
            base_url="",
        )

        assert result is not None
        assert result["id"] is not None
        assert ":" in result["id"]
        assert result["url"] is None

    @pytest.mark.asyncio
    async def test_extract_job_from_container_defaults(self):
        """Test that description defaults to empty string; requirements, salary_* default to None."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Frontend Developer")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="WebCorp",
            selectors={"title": "title"},
            base_url="",
        )

        assert result is not None
        assert result["description"] == ""
        assert result["requirements"] is None
        assert result["salary_min"] is None
        assert result["salary_max"] is None
        assert result["posted_date"] is None

    @pytest.mark.asyncio
    async def test_extract_job_from_container_posted_date_extraction(self):
        """Test that posted_date is extracted and parsed from posted_on selector."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Backend Developer")

        posted_on_elem = AsyncMock()
        posted_on_elem.text_content = AsyncMock(return_value="Posted 5 Days Ago")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "posted_on":
                return posted_on_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TechCorp",
            selectors={"title": "title", "posted_on": "posted_on"},
            base_url="",
        )

        assert result is not None
        assert result["posted_date"] is not None
        assert len(result["posted_date"]) == 10
        assert result["posted_date"].count("-") == 2

    @pytest.mark.asyncio
    async def test_extract_job_from_container_posted_date_none_when_no_selector(self):
        """Test that posted_date is None when posted_on selector is not provided."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="DevOps Engineer")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="CloudCorp",
            selectors={"title": "title"},
            base_url="",
        )

        assert result is not None
        assert result["posted_date"] is None

    @pytest.mark.asyncio
    async def test_extract_job_from_container_posted_date_unparseable_text(self):
        """Test that posted_date is None for unparseable posted_on text."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="QA Engineer")

        posted_on_elem = AsyncMock()
        posted_on_elem.text_content = AsyncMock(return_value="Some random text")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "posted_on":
                return posted_on_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TestCorp",
            selectors={"title": "title", "posted_on": "posted_on"},
            base_url="",
        )

        assert result is not None
        assert result["posted_date"] is None

    @pytest.mark.asyncio
    async def test_extract_job_from_container_status_default(self):
        """Test that status defaults to 'pending_review'."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="DevOps Engineer")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="CloudCorp",
            selectors={"title": "title"},
            base_url="",
        )

        assert result is not None
        assert result["status"] == "pending_review"

    @pytest.mark.asyncio
    async def test_extract_job_from_container_crawled_at_format(self):
        """Test that crawled_at is in ISO 8601 format with aware UTC timezone."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="QA Engineer")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TestCorp",
            selectors={"title": "title"},
            base_url="",
        )

        assert result is not None
        crawled_at = result["crawled_at"]
        dt = datetime.fromisoformat(crawled_at)
        assert dt is not None
        assert crawled_at.endswith("+00:00")
        assert not crawled_at.endswith("Z")

    @pytest.mark.asyncio
    async def test_extract_job_from_container_field_types(self):
        """Test that returned fields have correct types."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="ML Engineer")

        location_elem = AsyncMock()
        location_elem.text_content = AsyncMock(return_value="Boston")

        link_elem = AsyncMock()
        link_elem.get_attribute = AsyncMock(return_value="/jobs/789")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "location":
                return location_elem
            elif selector == "link":
                return link_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="AILabs",
            selectors={"title": "title", "location": "location", "link": "link"},
            base_url="https://careers.ai.com/",
        )

        assert result is not None
        assert isinstance(result["id"], str)
        assert isinstance(result["title"], str)
        assert isinstance(result["company"], str)
        assert isinstance(result["location"], str)
        assert isinstance(result["url"], str)
        assert result["description"] == ""
        assert result["requirements"] is None
        assert isinstance(result["crawled_at"], str)
        assert isinstance(result["status"], str)

    @pytest.mark.asyncio
    async def test_extract_company_from_card(self):
        """Test that company is extracted from card when selector present, falling back to config name."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Senior Engineer")

        company_elem = AsyncMock()
        company_elem.text_content = AsyncMock(return_value="Microsoft")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == ".company":
                return company_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="WorkSource for Jobs",
            selectors=cast(dict[str, str], {"title": "title", "company": ".company", "location": None, "link": None}),
            base_url="",
        )

        assert result is not None
        assert result["company"] == "Microsoft"

    @pytest.mark.asyncio
    async def test_extract_company_from_card_shadow_dom(self):
        """Test that company is extracted from shadow DOM when direct selector fails."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Senior Engineer")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "p.company-name":
                return None
            return None

        async def evaluate_side_effect(js_code, *args):
            if args and args[0] == "p.company-name":
                return "Apple"
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(side_effect=evaluate_side_effect)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="WorkSource for Jobs",
            selectors=cast(
                dict[str, str], {"title": "title", "company": "p.company-name", "location": None, "link": None}
            ),
            base_url="",
        )

        assert result is not None
        assert result["company"] == "Apple"

    @pytest.mark.asyncio
    async def test_extract_company_fallback_to_config_name(self):
        """Test that company falls back to config display name when per-card extraction unavailable."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Senior Engineer")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="Google",
            selectors=cast(dict[str, str], {"title": "title", "location": None, "link": None}),
            base_url="",
        )

        assert result is not None
        assert result["company"] == "Google"

    @pytest.mark.asyncio
    async def test_extract_description_from_container(self):
        """Test that description is extracted when selector is configured (not None)."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Senior Python Developer")

        desc_elem = AsyncMock()
        desc_elem.text_content = AsyncMock(
            return_value="We are looking for an experienced Python developer with 5+ years of experience."
        )

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == ".job-description":
                return desc_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TechCorp",
            selectors={"title": "title", "description": ".job-description"},
            base_url="",
        )

        assert result is not None
        assert result["description"] is not None
        assert (
            result["description"] == "We are looking for an experienced Python developer with 5+ years of experience."
        )

    @pytest.mark.asyncio
    async def test_extract_description_shadow_dom(self):
        """Test that description is extracted from shadow DOM when direct selector fails."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Senior Engineer")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "div.description":
                return None
            return None

        async def evaluate_side_effect(js_code, *args):
            if args and args[0] == "div.description":
                return "This is a job description from shadow DOM"
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(side_effect=evaluate_side_effect)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="TechCorp",
            selectors={"title": "title", "description": "div.description"},
            base_url="",
        )

        assert result is not None
        assert result["description"] == "This is a job description from shadow DOM"

    @pytest.mark.asyncio
    async def test_extract_job_worksource_click_and_extract_jobid(self):
        """Test that WorkSource jobs click link and extract jobId from detail page URL."""
        page = AsyncMock()
        page.wait_for_timeout = AsyncMock()
        page.go_back = AsyncMock()
        page.url = "https://careers.worksource.com/en-US/jobs/job/abc123xyz789/?jobId=abc123xyz789"
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Senior Developer")

        link_elem = AsyncMock()
        link_elem.get_attribute = AsyncMock(return_value="/en-US/jobs/job/abc123xyz789/")
        link_elem.click = AsyncMock()

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "a.job-link":
                return link_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="WorkSource",
            company_key="WorkSource",
            selectors={"title": "title", "link": "a.job-link"},
            base_url="https://careers.worksource.com/",
        )

        assert result is not None
        assert "jobId=abc123xyz789" in result["url"]
        link_elem.click.assert_called()

    @pytest.mark.asyncio
    async def test_extract_job_non_worksource_skips_jobid_extraction(self):
        """Test that non-WorkSource companies skip jobId extraction logic."""
        page = AsyncMock()
        page.url = "https://careers.boeing.com/jobs/search"
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Aircraft Systems Engineer")

        link_elem = AsyncMock()
        link_elem.get_attribute = AsyncMock(return_value="/jobs/aircraft-systems-engineer")
        link_elem.click = AsyncMock()

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "a.job-link":
                return link_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        page.wait_for_timeout = AsyncMock()
        page.go_back = AsyncMock()

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="Boeing",
            selectors={"title": "title", "link": "a.job-link"},
            base_url="https://careers.boeing.com/jobs/search",
        )

        assert result is not None
        assert result["url"] == "https://careers.boeing.com/jobs/aircraft-systems-engineer"
        link_elem.click.assert_not_called()
        page.wait_for_timeout.assert_not_called()

    @pytest.mark.asyncio
    async def test_extract_job_records_source_config_key_not_extracted_company(self):
        """source_config is the config key even when the card's company differs from it."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Platform Engineer")

        company_elem = AsyncMock()
        company_elem.text_content = AsyncMock(return_value="Acme Robotics Ltd")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            if selector == ".company":
                return company_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="Carbon Robotics",
            selectors=cast(dict[str, str], {"title": "title", "company": ".company", "location": None, "link": None}),
            base_url="",
            company_key="CarbonRobotics",
        )

        assert result is not None
        assert result["company"] == "Acme Robotics Ltd"
        assert result["source_config"] == "CarbonRobotics"

    @pytest.mark.asyncio
    async def test_extract_job_source_config_defaults_to_empty_key(self):
        """Without company_key, source_config is the empty default, not the display name."""
        page = AsyncMock()
        container = AsyncMock()

        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="QA Analyst")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        result = await extract_job_from_container(
            page=page,
            container=container,
            company_name="Carbon Robotics",
            selectors=cast(dict[str, str], {"title": "title", "location": None, "link": None}),
            base_url="",
        )

        assert result is not None
        assert result["company"] == "Carbon Robotics"
        assert result["source_config"] == ""

    @pytest.mark.asyncio
    async def test_crawl_company_jobs_source_config_is_config_key(self):
        """crawl output records carry the config key in source_config, independent of extracted company."""
        browser = AsyncMock()
        page = MagicMock()
        browser.new_page = AsyncMock(return_value=page)

        container = AsyncMock()
        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Backend Developer")
        company_elem = AsyncMock()
        company_elem.text_content = AsyncMock(return_value="Acme Robotics Ltd")

        async def query_selector_side_effect(selector):
            if selector == ".job-title":
                return title_elem
            if selector == ".job-company":
                return company_elem
            return None

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        page.query_selector_all = AsyncMock(return_value=[container])
        page.wait_for_selector = AsyncMock()
        page.wait_for_timeout = AsyncMock()
        page.close = AsyncMock()
        page.set_default_timeout = MagicMock()

        company_config = {
            "enabled": True,
            "name": "Carbon Robotics",
            "url": "https://example.com/careers",
            "selectors": {
                "job_container": ".job-card",
                "job_card": ".job-card",
                "title": ".job-title",
                "company": ".job-company",
                "location": None,
                "link": None,
            },
            "crawler": {"delay_ms": 0, "max_jobs_debug": None},
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            jobs = await crawl_company_jobs(
                browser=browser,
                company_key="CarbonRobotics",
                company_config=company_config,
                timeout_ms=30000,
            )

        assert len(jobs) == 1
        assert jobs[0]["company"] == "Acme Robotics Ltd"
        assert jobs[0]["source_config"] == "CarbonRobotics"


class TestCrawlCompanyJobs:
    """Test suite for crawl_company_jobs function."""

    @pytest.mark.asyncio
    async def test_crawl_company_jobs_uses_display_name(self):
        """Test that company display name from config is used in extracted jobs (fallback path)."""
        browser = AsyncMock()
        page = MagicMock()
        browser.new_page = AsyncMock(return_value=page)

        container = AsyncMock()
        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value="Backend Developer")

        location_elem = AsyncMock()
        location_elem.text_content = AsyncMock(return_value="Remote")

        async def query_selector_side_effect(selector):
            if selector == "title":
                return title_elem
            elif selector == "location":
                return location_elem
            elif selector == "job_container":
                return [container]
            return None

        page.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        page.query_selector_all = AsyncMock(return_value=[container])
        page.wait_for_selector = AsyncMock()
        page.wait_for_timeout = AsyncMock()
        page.close = AsyncMock()

        container.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        container.evaluate = AsyncMock(return_value=None)

        company_config = {
            "enabled": True,
            "name": "Carbon Robotics",
            "url": "https://example.com/careers",
            "selectors": {
                "job_container": "job_container",
                "title": "title",
                "location": "location",
                "link": None,
            },
            "crawler": {},
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            jobs = await crawl_company_jobs(
                browser=browser,
                company_key="CarbonRobotics",
                company_config=company_config,
                timeout_ms=30000,
            )

        assert len(jobs) > 0
        assert jobs[0]["company"] == "Carbon Robotics"

    @pytest.mark.asyncio
    async def test_crawl_company_jobs_skip_disabled(self):
        """Test that disabled companies are skipped."""
        browser = AsyncMock()

        company_config = {
            "enabled": False,
            "name": "Test Company",
            "url": "https://example.com/careers",
        }

        jobs = await crawl_company_jobs(
            browser=browser,
            company_key="TestCompany",
            company_config=company_config,
            timeout_ms=30000,
        )

        assert jobs == []
        browser.new_page.assert_not_called()

    @pytest.mark.asyncio
    async def test_crawl_company_jobs_no_url(self):
        """Test that companies without URL are skipped."""
        browser = AsyncMock()

        company_config = {
            "enabled": True,
            "name": "Test Company",
        }

        jobs = await crawl_company_jobs(
            browser=browser,
            company_key="TestCompany",
            company_config=company_config,
            timeout_ms=30000,
        )

        assert jobs == []
        browser.new_page.assert_not_called()

    @pytest.mark.asyncio
    async def test_crawl_worksource_integration(self):
        """Test WorkSource config integration: mocked browser with multiple job containers.

        Validates that crawl_company_jobs:
        - Extracts 3 job containers with distinct titles and locations
        - Returns full 13-field schema per job
        - Preserves company name from config
        - Properly parses selector-based field extraction
        """
        browser = AsyncMock()
        page = MagicMock()
        browser.new_page = AsyncMock(return_value=page)

        containers = []
        job_data = [
            ("Senior Python Developer", "San Francisco, CA"),
            ("DevOps Engineer", "Remote"),
            ("Data Scientist", "New York, NY"),
        ]

        for title, location in job_data:
            container = AsyncMock()

            title_elem = AsyncMock()
            title_elem.text_content = AsyncMock(return_value=title)

            location_elem = AsyncMock()
            location_elem.text_content = AsyncMock(return_value=location)

            link_elem = AsyncMock()
            link_elem.get_attribute = AsyncMock(
                return_value=f"https://careers.worksource.com/jobs/{title.lower().replace(' ', '-')}"
            )

            posted_elem = AsyncMock()
            posted_elem.text_content = AsyncMock(return_value="Posted 2 Days Ago")

            element_map = {
                ".job-title": title_elem,
                ".job-location": location_elem,
                "a.job-link": link_elem,
                ".posted-date": posted_elem,
            }

            async def make_side_effect(elem_map):
                async def side_effect(sel):
                    return elem_map.get(sel)

                return side_effect

            container.query_selector = AsyncMock(side_effect=await make_side_effect(element_map))
            containers.append(container)

        page.query_selector_all = AsyncMock(return_value=containers)
        page.wait_for_selector = AsyncMock()
        page.wait_for_timeout = AsyncMock()
        page.close = AsyncMock()
        page.set_default_timeout = MagicMock()
        page.go_back = AsyncMock()
        page.url = "https://careers.worksource.com/jobs"
        page.goto = AsyncMock()

        company_config = {
            "enabled": True,
            "name": "WorkSource",
            "url": "https://careers.worksource.com/jobs",
            "selectors": {
                "job_container": ".job-card",
                "job_card": ".job-card",
                "title": ".job-title",
                "location": ".job-location",
                "link": "a.job-link",
                "posted_on": ".posted-date",
            },
            "crawler": {
                "delay_ms": 0,
                "max_jobs_debug": None,
            },
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            jobs = await crawl_company_jobs(
                browser=browser,
                company_key="WorkSource",
                company_config=company_config,
                timeout_ms=30000,
            )

        assert len(jobs) == 3, f"Expected 3 jobs, got {len(jobs)}"

        for job in jobs:
            expected_fields = {
                "id",
                "title",
                "company",
                "location",
                "url",
                "description",
                "requirements",
                "salary_min",
                "salary_max",
                "posted_date",
                "crawled_at",
                "status",
                "source_config",
            }
            assert set(job.keys()) == expected_fields

        titles = [job["title"] for job in jobs]
        assert "Senior Python Developer" in titles
        assert "DevOps Engineer" in titles
        assert "Data Scientist" in titles

        locations = [job["location"] for job in jobs]
        assert "San Francisco, CA" in locations
        assert "Remote" in locations
        assert "New York, NY" in locations

        for job in jobs:
            assert job["company"] == "WorkSource"

        for job in jobs:
            assert job["posted_date"] is not None
            assert len(job["posted_date"]) == 10


class TestExtractDetailPageDirectSelectors:
    """Test suite for detail page extraction using direct selectors (Issue coordinator update)."""

    @pytest.mark.asyncio
    async def test_extract_detail_page_with_all_direct_selectors(self):
        """Test extraction of all detail page fields using direct selectors (WorkSource config format)."""
        page = AsyncMock()

        description_elem = AsyncMock()
        description_elem.text_content = AsyncMock(return_value="Senior Python developer with 5+ years")

        job_id_elem = AsyncMock()
        job_id_elem.text_content = AsyncMock(return_value="abc123xyz789")

        job_type_elem = AsyncMock()
        job_type_elem.text_content = AsyncMock(return_value="Full-Time")

        compensation_elem = AsyncMock()
        compensation_elem.text_content = AsyncMock(return_value="$120,000 - $150,000")

        async def query_selector_side_effect(sel):
            if sel == "div.common-jobdetails-job-description":
                return description_elem
            elif sel == "p.wswa-h5:nth-child(5)":
                return job_id_elem
            elif sel == "p.detail-amount:nth-child(3) > span:nth-child(1)":
                return job_type_elem
            elif sel == "p.detail-amount:nth-child(2)":
                return compensation_elem
            return None

        page.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        page.wait_for_timeout = AsyncMock()

        selectors = {
            "detail_page_description": "div.common-jobdetails-job-description",
            "detail_page_job_id": "p.wswa-h5:nth-child(5)",
            "detail_page_job_type": "p.detail-amount:nth-child(3) > span:nth-child(1)",
            "detail_page_compensation": "p.detail-amount:nth-child(2)",
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            result = await extract_detail_page_fields(
                page,
                "https://example.com/jobs",
                selectors,
            )

        assert result["description"] == "Senior Python developer with 5+ years"
        assert result["job_id"] == "abc123xyz789"
        assert result["job_type"] == "Full-Time"
        assert result["compensation"] == "$120,000 - $150,000"

    @pytest.mark.asyncio
    async def test_extract_detail_page_job_type_direct_selector(self):
        """Test job_type extraction via direct selector (no text parsing needed)."""
        page = AsyncMock()

        job_type_elem = AsyncMock()
        job_type_elem.text_content = AsyncMock(return_value="Contract")

        page.query_selector = AsyncMock(return_value=job_type_elem)
        page.wait_for_timeout = AsyncMock()

        selectors = {
            "detail_page_job_type": "p.detail-amount:nth-child(3) > span:nth-child(1)",
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=test", selectors)

        assert result["job_type"] == "Contract"

    @pytest.mark.asyncio
    async def test_extract_detail_page_job_type_fallback_text_parsing(self):
        """Test that job_type falls back to text parsing if direct selector not configured."""
        page = AsyncMock()

        details_container = AsyncMock()
        details_container.text_content = AsyncMock(
            return_value="Job types: Part-Time\nLocation type: Remote\nSkills: Python"
        )

        async def query_selector_side_effect(sel):
            if sel == "div.job-details":
                return details_container
            return None

        page.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        page.wait_for_timeout = AsyncMock()

        selectors = {
            "detail_page_details_container": "div.job-details",
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=test", selectors)

        assert result["job_type"] == "Part-Time"
        assert result["location_type"] == "Remote"

    @pytest.mark.asyncio
    async def test_extract_detail_page_prefers_direct_selector_over_parsing(self):
        """Test that direct selector takes precedence over text parsing."""
        page = AsyncMock()

        job_type_elem = AsyncMock()
        job_type_elem.text_content = AsyncMock(return_value="Full-Time")

        details_container = AsyncMock()
        details_container.text_content = AsyncMock(return_value="Job types: Contract\nLocation type: Hybrid")

        async def query_selector_side_effect(sel):
            if sel == "p.detail-amount:nth-child(3) > span:nth-child(1)":
                return job_type_elem
            elif sel == "div.job-details":
                return details_container
            return None

        page.query_selector = AsyncMock(side_effect=query_selector_side_effect)
        page.wait_for_timeout = AsyncMock()

        selectors = {
            "detail_page_job_type": "p.detail-amount:nth-child(3) > span:nth-child(1)",
            "detail_page_details_container": "div.job-details",
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=test", selectors)

        assert result["job_type"] == "Full-Time"

    @pytest.mark.asyncio
    async def test_extract_detail_page_with_location_type_direct_selector(self):
        """Test location_type extraction via direct selector."""
        page = AsyncMock()

        location_type_elem = AsyncMock()
        location_type_elem.text_content = AsyncMock(return_value="Hybrid")

        page.query_selector = AsyncMock(return_value=location_type_elem)
        page.wait_for_timeout = AsyncMock()

        selectors = {
            "detail_page_location_type": "p.detail-amount:nth-child(4)",
        }

        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            result = await extract_detail_page_fields(page, "https://example.com/jobs?jobId=test", selectors)

        assert result["location_type"] == "Hybrid"


class TestCrawlCompanyJobsWaitsAndZeroJobs:
    """Job-item waits and zero-job warning in crawl_company_jobs (Issue #1275)."""

    @staticmethod
    def _config() -> dict:
        return {
            "enabled": True,
            "name": "Carbon Robotics",
            "url": "https://example.com/careers",
            "selectors": {
                "job_container": ".job-card",
                "title": ".job-title",
                "location": None,
                "link": None,
            },
            "crawler": {"delay_ms": 0, "max_jobs_debug": None},
        }

    @staticmethod
    def _page(containers: list, title: str = "Careers") -> MagicMock:
        page = MagicMock()
        page.query_selector_all = AsyncMock(return_value=containers)
        page.wait_for_selector = AsyncMock()
        page.wait_for_timeout = AsyncMock()
        page.close = AsyncMock()
        page.title = AsyncMock(return_value=title)
        page.set_default_timeout = MagicMock()
        return page

    @staticmethod
    def _container(title: str) -> AsyncMock:
        container = AsyncMock()
        title_elem = AsyncMock()
        title_elem.text_content = AsyncMock(return_value=title)
        container.query_selector = AsyncMock(side_effect=lambda sel: title_elem if sel == ".job-title" else None)
        container.evaluate = AsyncMock(return_value=None)
        return container

    async def _crawl(self, page: MagicMock, config: dict | None = None) -> list:
        browser = AsyncMock()
        browser.new_page = AsyncMock(return_value=page)
        with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
            mock_retry.return_value = True
            return await crawl_company_jobs(
                browser=browser,
                company_key="CarbonRobotics",
                company_config=config or self._config(),
                timeout_ms=30000,
            )

    @pytest.mark.asyncio
    async def test_zero_jobs_logs_warning_with_page_title(self, caplog):
        """Zero extracted jobs logs a warning with the page title, not a success line."""
        page = self._page([], title="Just a moment...")
        with caplog.at_level(logging.INFO, logger="src.poc.tweak.crawl_list"):
            jobs = await self._crawl(page)

        assert jobs == []
        assert "Extracted 0 jobs from CarbonRobotics (page title: 'Just a moment...')" in caplog.text
        assert "Successfully extracted" not in caplog.text
        page.title.assert_awaited_once()
        page.close.assert_awaited_once()

    @pytest.mark.asyncio
    async def test_jobs_found_logs_success_info(self, caplog):
        """Extracted jobs log the success info line and skip the title lookup."""
        page = self._page([self._container("Backend Developer"), self._container("Data Engineer")])
        with caplog.at_level(logging.INFO, logger="src.poc.tweak.crawl_list"):
            jobs = await self._crawl(page)

        assert len(jobs) == 2
        assert "Successfully extracted 2 jobs from CarbonRobotics" in caplog.text
        assert "Extracted 0 jobs" not in caplog.text
        page.title.assert_not_awaited()

    @pytest.mark.asyncio
    async def test_job_selector_wait_happens(self):
        """The job_selector is awaited with a 10s timeout before containers are queried."""
        page = self._page([self._container("Backend Developer")])
        await self._crawl(page)

        page.wait_for_selector.assert_awaited_once_with(".job-card", timeout=10000)
        assert page.wait_for_selector.await_count == 1

    @pytest.mark.asyncio
    async def test_distinct_wait_selector_awaits_both(self):
        """A wait_for_selector distinct from job_container is awaited in addition to the job items."""
        page = self._page([self._container("Backend Developer")])
        config = self._config()
        config["crawler"]["wait_for_selector"] = ".page-shell"
        await self._crawl(page, config)

        assert page.wait_for_selector.await_count == 2
        page.wait_for_selector.assert_any_await(".page-shell", timeout=10000)
        page.wait_for_selector.assert_any_await(".job-card", timeout=10000)

    @pytest.mark.asyncio
    async def test_job_selector_timeout_warns_and_returns_list(self, caplog):
        """A job item wait timeout logs a warning and the crawl still returns a list."""
        page = self._page([])

        async def wait_side_effect(selector, timeout):
            if selector == ".job-card":
                raise TimeoutError("Timeout 10000ms exceeded")

        page.wait_for_selector = AsyncMock(side_effect=wait_side_effect)
        config = self._config()
        config["crawler"]["wait_for_selector"] = ".page-shell"
        with caplog.at_level(logging.WARNING, logger="src.poc.tweak.crawl_list"):
            jobs = await self._crawl(page, config)

        assert jobs == []
        assert "Job items '.job-card' not found for CarbonRobotics" in caplog.text
        assert "Extracted 0 jobs from CarbonRobotics" in caplog.text


def _status_config() -> dict:
    return {
        "enabled": True,
        "name": "Carbon Robotics",
        "url": "https://example.com/careers",
        "selectors": {"job_container": ".job-card", "title": ".job-title", "location": None, "link": None},
        "crawler": {"delay_ms": 0},
    }


def _status_page(title: str = "Careers") -> MagicMock:
    page = MagicMock()
    page.query_selector_all = AsyncMock(return_value=[])
    page.wait_for_selector = AsyncMock()
    page.wait_for_timeout = AsyncMock()
    page.close = AsyncMock()
    page.title = AsyncMock(return_value=title)
    page.set_default_timeout = MagicMock()
    return page


async def _run_status(page: MagicMock, nav_ok: bool = True) -> tuple[list, str]:
    browser = AsyncMock()
    browser.new_page = AsyncMock(return_value=page)
    with patch("src.poc.tweak.crawl_list.retry_goto", new_callable=AsyncMock) as mock_retry:
        mock_retry.return_value = nav_ok
        return await _crawl_company_with_status(browser, "CarbonRobotics", _status_config(), timeout_ms=30000)


class TestCrawlCompanyStatus:
    """Per-company status classification in _crawl_company_with_status (Issue #1277)."""

    @pytest.mark.asyncio
    async def test_challenge_title_after_failed_navigation_is_challenge(self):
        page = _status_page(title="Just a moment...")
        assert await _run_status(page, nav_ok=False) == ([], "challenge")
        page.close.assert_awaited_once()

    @pytest.mark.asyncio
    async def test_failed_navigation_normal_title_is_navigation_failed(self):
        page = _status_page(title="Careers")
        assert await _run_status(page, nav_ok=False) == ([], "navigation_failed")

    @pytest.mark.asyncio
    @pytest.mark.parametrize(("title", "expected"), [("Just a moment...", "challenge"), ("Careers", "no_jobs")])
    async def test_zero_jobs_status_depends_on_title(self, title: str, expected: str):
        assert await _run_status(_status_page(title=title)) == ([], expected)

    @pytest.mark.asyncio
    @pytest.mark.parametrize(("case", "expected"), [("no_url", "no_url"), ("new_page_error", "error")])
    async def test_missing_url_or_browser_failure_status(self, case: str, expected: str):
        config = _status_config()
        browser = AsyncMock()
        if case == "no_url":
            del config["url"]
        else:
            browser.new_page = AsyncMock(side_effect=RuntimeError("browser gone"))
        assert await _crawl_company_with_status(browser, "CarbonRobotics", config) == ([], expected)


def _run_all_patches(configs: dict, crawl_results: list) -> tuple:
    return (
        patch("src.poc.tweak.crawl_list.load_all_company_configs", return_value=configs),
        patch(
            "src.poc.tweak.crawl_list.init_browser",
            new_callable=AsyncMock,
            return_value=(MagicMock(), MagicMock()),
        ),
        patch("src.poc.tweak.crawl_list.close_browser", new_callable=AsyncMock),
        patch(
            "src.poc.tweak.crawl_list._crawl_company_with_status",
            new_callable=AsyncMock,
            side_effect=crawl_results,
        ),
    )


async def _run_all(output_dir, configs: dict, crawl_results: list, force: bool = False) -> tuple[int, AsyncMock]:
    load, init, close, crawl = _run_all_patches(configs, crawl_results)
    with load, init, close, crawl as mock_crawl:
        exit_code = await crawl_all_companies(config_dir="unused", output_dir=str(output_dir), force=force)
    return exit_code, mock_crawl


def _read_summary(output_dir) -> list[dict[str, object]]:
    return cast(list[dict[str, object]], json.loads((output_dir / "crawl_summary.json").read_text(encoding="utf-8")))


class TestCrawlAllCompaniesStatusSummary:
    """Summary file, existing-output skip, and --force in crawl_all_companies (Issue #1277)."""

    @staticmethod
    def _configs() -> dict:
        return {"Alpha": _status_config(), "Beta": {**_status_config(), "enabled": False}}

    @pytest.mark.asyncio
    async def test_summary_written_with_status_per_company(self, tmp_path):
        results = [([{"id": "a"}, {"id": "b"}], "ok"), ([], "disabled")]
        exit_code, _ = await _run_all(tmp_path, self._configs(), results)

        assert exit_code == 0
        assert _read_summary(tmp_path) == [
            {"company": "Alpha", "status": "ok", "jobs": 2},
            {"company": "Beta", "status": "disabled", "jobs": 0},
        ]

    @pytest.mark.asyncio
    async def test_existing_non_empty_file_is_skipped_and_untouched(self, tmp_path):
        existing = '[{"id": "x"}, {"id": "y"}, {"id": "z"}]'
        (tmp_path / "Alpha_jobs.json").write_text(existing, encoding="utf-8")

        _, mock_crawl = await _run_all(tmp_path, {"Alpha": _status_config()}, [])

        mock_crawl.assert_not_awaited()
        assert (tmp_path / "Alpha_jobs.json").read_text(encoding="utf-8") == existing
        assert _read_summary(tmp_path) == [{"company": "Alpha", "status": "skipped_existing", "jobs": 3}]

    @pytest.mark.asyncio
    @pytest.mark.parametrize("existing", ["[]", "not json"])
    async def test_empty_or_invalid_existing_file_is_recrawled(self, tmp_path, existing: str):
        (tmp_path / "Alpha_jobs.json").write_text(existing, encoding="utf-8")

        _, mock_crawl = await _run_all(tmp_path, {"Alpha": _status_config()}, [([{"id": "new"}], "ok")])

        mock_crawl.assert_awaited_once()
        assert json.loads((tmp_path / "Alpha_jobs.json").read_text(encoding="utf-8")) == [{"id": "new"}]
        assert _read_summary(tmp_path) == [{"company": "Alpha", "status": "ok", "jobs": 1}]

    @pytest.mark.asyncio
    async def test_force_recrawls_existing_non_empty_file(self, tmp_path):
        (tmp_path / "Alpha_jobs.json").write_text('[{"id": "old"}]', encoding="utf-8")

        _, mock_crawl = await _run_all(
            tmp_path, {"Alpha": _status_config()}, [([{"id": "n1"}, {"id": "n2"}], "ok")], force=True
        )

        mock_crawl.assert_awaited_once()
        assert json.loads((tmp_path / "Alpha_jobs.json").read_text(encoding="utf-8")) == [{"id": "n1"}, {"id": "n2"}]
        assert _read_summary(tmp_path) == [{"company": "Alpha", "status": "ok", "jobs": 2}]


class TestCrawlCompanies:
    """Test suite for crawl_companies browser lifecycle and enabled filtering."""

    @pytest.mark.asyncio
    async def test_returns_jobs_keyed_by_enabled_company_only(self):
        """Disabled companies are skipped; each enabled one maps to its job dicts."""
        companies: Dict[str, Dict[str, Any]] = {
            "Alpha": {"enabled": True, "url": "https://a.example"},
            "Beta": {"enabled": False, "url": "https://b.example"},
            "Gamma": {"url": "https://g.example"},
        }
        browser = MagicMock(name="browser")
        with (
            patch("src.poc.tweak.crawl_list.init_browser", new=AsyncMock(return_value=("pw", browser))),
            patch("src.poc.tweak.crawl_list.close_browser", new=AsyncMock()) as mock_close,
            patch(
                "src.poc.tweak.crawl_list.crawl_company_jobs",
                new=AsyncMock(side_effect=lambda b, key, cfg, timeout_ms=0: [{"company": key}]),
            ) as mock_crawl,
        ):
            result = await crawl_companies(companies, headless=True, timeout_ms=1234)

        assert result == {"Alpha": [{"company": "Alpha"}], "Gamma": [{"company": "Gamma"}]}
        called_keys = [c.args[1] for c in mock_crawl.await_args_list]
        assert called_keys == ["Alpha", "Gamma"]
        assert all(c.args[0] is browser for c in mock_crawl.await_args_list)
        assert all(c.kwargs["timeout_ms"] == 1234 for c in mock_crawl.await_args_list)
        mock_close.assert_awaited_once_with("pw", browser)

    @pytest.mark.asyncio
    async def test_browser_closed_and_error_not_propagated_when_company_raises(self):
        """close_browser runs and a raising company does not propagate out of crawl_companies."""
        companies: Dict[str, Dict[str, Any]] = {"Alpha": {"enabled": True}}
        browser = MagicMock(name="browser")
        with (
            patch("src.poc.tweak.crawl_list.init_browser", new=AsyncMock(return_value=("pw", browser))),
            patch("src.poc.tweak.crawl_list.close_browser", new=AsyncMock()) as mock_close,
            patch(
                "src.poc.tweak.crawl_list.crawl_company_jobs",
                new=AsyncMock(side_effect=RuntimeError("boom")),
            ),
        ):
            result = await crawl_companies(companies, headless=True, timeout_ms=1000)

        assert result == {}
        mock_close.assert_awaited_once_with("pw", browser)

    @pytest.mark.asyncio
    async def test_failing_company_skipped_and_others_returned(self):
        """A company that raises is absent from the result; the rest still return."""
        companies: Dict[str, Dict[str, Any]] = {
            "Alpha": {"enabled": True},
            "Beta": {"enabled": True},
            "Gamma": {"enabled": True},
        }
        browser = MagicMock(name="browser")

        async def fake_crawl(b, key, cfg, timeout_ms=0):
            if key == "Beta":
                raise RuntimeError("boom")
            return [{"company": key}]

        with (
            patch("src.poc.tweak.crawl_list.init_browser", new=AsyncMock(return_value=("pw", browser))),
            patch("src.poc.tweak.crawl_list.close_browser", new=AsyncMock()) as mock_close,
            patch("src.poc.tweak.crawl_list.crawl_company_jobs", new=AsyncMock(side_effect=fake_crawl)) as mock_crawl,
        ):
            result = await crawl_companies(companies, headless=True, timeout_ms=1000)

        assert result == {"Alpha": [{"company": "Alpha"}], "Gamma": [{"company": "Gamma"}]}
        assert [c.args[1] for c in mock_crawl.await_args_list] == ["Alpha", "Beta", "Gamma"]
        mock_close.assert_awaited_once_with("pw", browser)

    @pytest.mark.asyncio
    async def test_all_companies_failing_returns_empty_dict(self):
        """When every company raises, the result is {} and the browser is still closed."""
        companies: Dict[str, Dict[str, Any]] = {"Alpha": {"enabled": True}, "Beta": {"enabled": True}}
        browser = MagicMock(name="browser")
        with (
            patch("src.poc.tweak.crawl_list.init_browser", new=AsyncMock(return_value=("pw", browser))),
            patch("src.poc.tweak.crawl_list.close_browser", new=AsyncMock()) as mock_close,
            patch(
                "src.poc.tweak.crawl_list.crawl_company_jobs",
                new=AsyncMock(side_effect=RuntimeError("boom")),
            ),
        ):
            result = await crawl_companies(companies, headless=True, timeout_ms=1000)

        assert result == {}
        mock_close.assert_awaited_once_with("pw", browser)
