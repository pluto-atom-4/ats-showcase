#!/usr/bin/env python3
"""Crawler module to extract job listings from company career pages (Issue #309, #315).

Crawls job listing pages, extracts job titles/locations/links, generates unique job IDs,
and outputs per-company JSON files with full 9-field schema (id, title, company, location,
url, description, requirements, salary_min, salary_max, posted_date, crawled_at, status)
per Issue #309 spec for compatibility with loader.py.

Usage:
    python -m src.poc.tweak.crawl_list \\
        --config-dir config_test \\
        --output-dir data/work \\
        --company CarbonRobotics \\
        --headless
"""

import argparse
import asyncio
import json
import logging
import re
import sys
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any, Dict, List, Optional, cast
from urllib.parse import parse_qs, urljoin, urlparse

from playwright.async_api import Browser, Page, Playwright

from src.id_generation.hash_generator import generate_job_id
from src.poc.tweak.common import (
    CHALLENGE_TITLE,
    GENERIC_FALLBACK_SELECTORS,
    close_browser,
    init_browser,
    load_all_company_configs,
    retry_goto,
    setup_logging,
)

logger = logging.getLogger(__name__)


def extract_url_param(url: str, param_name: str) -> Optional[str]:
    """Extract a URL query parameter value.

    Args:
        url: Full URL with query parameters
        param_name: Parameter name to extract (e.g., 'jobId')

    Returns:
        Parameter value if found, None otherwise
    """
    try:
        parsed = urlparse(url)
        params = parse_qs(parsed.query)
        # parse_qs returns lists of values, so take the first
        return params.get(param_name, [None])[0]
    except Exception as e:
        logger.debug(f"Error extracting URL parameter '{param_name}' from '{url}': {e}")
        return None


async def extract_text(element: Any, selector: Optional[str]) -> Optional[str]:
    """Extract text from element using selector. Pierces shadow DOM if needed."""
    if not selector:
        return None
    try:
        sub_element = await element.query_selector(selector)
        if sub_element:
            text = await sub_element.text_content()
            return text.strip() if text else None

        text = await element.evaluate(
            """(el, sel) => {
                const root = el.shadowRoot;
                if (!root) return null;
                const target = root.querySelector(sel);
                return target ? target.textContent.trim() : null;
            }""",
            selector,
        )
        return text if text else None
    except Exception as e:
        logger.debug(f"Error extracting text with selector '{selector}': {e}")
    return None


async def extract_link(element: Any, selector: Optional[str]) -> Optional[str]:
    """Extract href from element using selector. Pierces shadow DOM if needed."""
    if not selector:
        return None
    try:
        sub_element = await element.query_selector(selector)
        if sub_element:
            href = await sub_element.get_attribute("href")
            return cast(Optional[str], href)

        href = await element.evaluate(
            """(el, sel) => {
                const root = el.shadowRoot;
                if (!root) return null;
                const target = root.querySelector(sel);
                return target ? target.getAttribute('href') : null;
            }""",
            selector,
        )
        return cast(Optional[str], href) if href else None
    except Exception as e:
        logger.debug(f"Error extracting link with selector '{selector}': {e}")
    return None


def parse_posted_date(text: Optional[str], reference: datetime) -> Optional[str]:
    """
    Parse Workday-style relative dates into ISO YYYY-MM-DD format.

    Args:
        text: Raw text like "Posted 8 Days Ago", "Posted Today", etc.
        reference: Reference datetime to calculate relative dates from.

    Returns:
        ISO YYYY-MM-DD string, or None if unparseable or input is None.

    Examples:
        parse_posted_date("Posted 8 Days Ago", datetime(2026, 9, 8, 10, 30)) -> "2026-08-31"
        parse_posted_date("Posted Today", datetime(2026, 9, 8, 10, 30)) -> "2026-09-08"
        parse_posted_date("Posted Yesterday", datetime(2026, 9, 8, 10, 30)) -> "2026-09-07"
        parse_posted_date("Posted 30+ Days Ago", datetime(2026, 9, 8, 10, 30)) -> "2026-08-09"
    """
    if not text:
        return None

    try:
        text_lower = text.strip().lower()

        if "posted" in text_lower and "today" in text_lower:
            return reference.date().isoformat()

        if "posted" in text_lower and "yesterday" in text_lower:
            return (reference.date() - timedelta(days=1)).isoformat()

        match = re.search(r"posted\s+(\d+)\+?\s+days?\s+ago", text_lower)
        if match:
            days_ago = int(match.group(1))
            return (reference.date() - timedelta(days=days_ago)).isoformat()

        return None
    except Exception as e:
        logger.debug(f"Error parsing posted date '{text}': {e}")
        return None


def parse_field(text: Optional[str], label: str, next_field: Optional[str] = None) -> Optional[str]:
    """
    Extract a field value from text after a label.

    Finds the label in text, extracts content after it, and optionally stops
    at the next field. Used for parsing Workday-style job detail pages.

    Args:
        text: Full text containing the label and value
        label: Label to search for (e.g., "Job types:")
        next_field: Optional next field label to stop at (e.g., "Location type:")

    Returns:
        Extracted field value (stripped and limited to 100 chars), or None if label not found

    Examples:
        text = "Job types: Contract\nLocation type: Hybrid\nSkills: Python"
        parse_field(text, "Job types:", "Location type:") -> "Contract"
        parse_field(text, "Location type:", "Skills:") -> "Hybrid"
    """
    if not text or not label:
        return None

    try:
        if label not in text:
            return None

        start = text.index(label) + len(label)

        if next_field and next_field in text[start:]:
            end = text.index(next_field, start)
            value = text[start:end].strip()
        else:
            value = text[start:].strip()

        # Limit length to 100 chars to prevent excess tokens
        return value[:100] if value else None
    except Exception as e:
        logger.debug(f"Error parsing field '{label}' from text: {e}")
        return None


async def extract_detail_page_fields(
    page: Page,
    detail_url: str,
    selectors: Dict[str, str],
) -> Dict[str, Optional[str]]:
    """
    Fetch detail page via jobId URL and extract additional fields.

    Navigates to detail page, extracts description, job_id, job_type,
    location_type, and compensation fields. Falls back gracefully if
    detail page is unreachable.

    Args:
        page: Playwright page object
        detail_url: Full URL to detail page (includes jobId parameter)
        selectors: Selector dict with optional detail_page_* keys

    Returns:
        Dict with keys: description, job_id, job_type, location_type, compensation.
        Values are None if extraction fails or detail page is unreachable.

    Example:
        fields = await extract_detail_page_fields(
            page,
            "https://example.com/jobs?jobId=abc123&pageId=xyz789",
            selectors
        )
        # Returns: {
        #   "description": "Senior Python role...",
        #   "job_id": "abc123",
        #   "job_type": "Contract",
        #   "location_type": "Hybrid",
        #   "compensation": "$120k - $150k"
        # }
    """
    result: Dict[str, Optional[str]] = {
        "description": None,
        "job_id": None,
        "job_type": None,
        "location_type": None,
        "compensation": None,
    }

    try:
        # Always extract job_id from URL first (works even if page navigation fails)
        job_id_param = extract_url_param(detail_url, "jobId")
        if job_id_param:
            result["job_id"] = job_id_param

        goto_success = await retry_goto(page, detail_url, max_attempts=2, timeout_ms=10000, logger=logger)
        if not goto_success:
            logger.debug(f"Failed to navigate to detail page: {detail_url}")
            return result

        await page.wait_for_timeout(500)

        description_selector = selectors.get("detail_page_description")
        if description_selector:
            description = await extract_text(page, description_selector)
            if description:
                result["description"] = description

        if not result["job_id"]:
            job_id_selector = selectors.get("detail_page_job_id")
            if job_id_selector:
                job_id = await extract_text(page, job_id_selector)
                if job_id:
                    result["job_id"] = job_id

        job_type_selector = selectors.get("detail_page_job_type")
        if job_type_selector:
            job_type = await extract_text(page, job_type_selector)
            if job_type:
                result["job_type"] = job_type

        if not result["job_type"]:
            details_container_selector = selectors.get("detail_page_details_container")
            if details_container_selector:
                try:
                    container = await page.query_selector(details_container_selector)
                    if container:
                        details_text = await container.text_content()
                        if details_text:
                            job_type = parse_field(details_text, "Job types:", "Location type:")
                            if job_type:
                                result["job_type"] = job_type
                except Exception as e:
                    logger.debug(f"Error extracting details from container: {e}")

        location_type_selector = selectors.get("detail_page_location_type")
        if location_type_selector:
            location_type = await extract_text(page, location_type_selector)
            if location_type:
                result["location_type"] = location_type

        if not result["location_type"]:
            details_container_selector = selectors.get("detail_page_details_container")
            if details_container_selector:
                try:
                    container = await page.query_selector(details_container_selector)
                    if container:
                        details_text = await container.text_content()
                        if details_text:
                            location_type = parse_field(details_text, "Location type:", "Skills")
                            if location_type:
                                result["location_type"] = location_type
                except Exception as e:
                    logger.debug(f"Error extracting details from container: {e}")

        compensation_selector = selectors.get("detail_page_compensation")
        if compensation_selector:
            compensation = await extract_text(page, compensation_selector)
            if compensation:
                result["compensation"] = compensation

        logger.debug(f"Extracted detail page fields: {result}")
        return result

    except Exception as e:
        logger.debug(f"Error extracting detail page fields: {e}")
        return result


async def extract_job_from_container(
    page: Page,
    container: Any,
    company_name: str,
    selectors: Dict[str, str],
    base_url: str = "",
    company_key: str = "",
    container_index: int = 0,
) -> Optional[Dict[str, Any]]:
    """
    Extract job details from a single job container element.

    For WorkSource jobs, extracts jobId by clicking link and navigating to detail page.
    All other fields (title, location, company, description) are extracted from container
    BEFORE clicking to avoid stale DOM references.

    Args:
        page: Playwright page object
        container: Job container element
        company_name: Display name from config (e.g., "WorkSource for Jobs")
        selectors: CSS selectors for extraction
        base_url: Base URL for relative link joining
        company_key: Company key for special handling (e.g., "WorkSource")
        container_index: Container index for debug logging

    Returns:
        Dict with all 13 fields required for loader compatibility:
        id, title, company, location, url, description, requirements,
        salary_min, salary_max, posted_date, crawled_at, status, source_config.
        source_config is the config dict key (company_key), not the extracted
        display company. Returns None if extraction fails or title is missing.
    """
    try:
        container_type = container.tag_name if hasattr(container, "tag_name") else "unknown"
        logger.debug(f"Container {container_index}: Extracting job from container (type: {container_type})")

        try:
            title = await extract_text(container, selectors.get("title"))
            logger.debug(f"Container {container_index} title extraction: {title}")
        except Exception as e:
            logger.warning(f"Container {container_index} title extraction failed: {e}")
            title = None

        try:
            location = await extract_text(container, selectors.get("location"))
            logger.debug(f"Container {container_index} location extraction: {location}")
        except Exception as e:
            logger.warning(f"Container {container_index} location extraction failed: {e}")
            location = None

        try:
            link = await extract_link(container, selectors.get("link"))
            logger.debug(f"Container {container_index} link extraction: {link}")
        except Exception as e:
            logger.warning(f"Container {container_index} link extraction failed: {e}")
            link = None

        try:
            posted_on_text = await extract_text(container, selectors.get("posted_on"))
            logger.debug(f"Container {container_index} posted_on extraction: {posted_on_text}")
        except Exception as e:
            logger.warning(f"Container {container_index} posted_on extraction failed: {e}")
            posted_on_text = None

        try:
            description = await extract_text(container, selectors.get("description"))
            desc_preview = description[:50] if description else None
            logger.debug(f"Container {container_index} description extraction: {desc_preview}...")
        except Exception as e:
            logger.warning(f"Container {container_index} description extraction failed: {e}")
            description = None

        logger.debug(f"Container {container_index}: title={title}, link={link}, company_name={company_name}")

        if not title:
            logger.debug(f"Container {container_index}: Skipping container: no title found")
            return None

        try:
            extracted_company = await extract_text(container, selectors.get("company"))
            logger.debug(f"Container {container_index} company extraction: {extracted_company}")
        except Exception as e:
            logger.warning(f"Container {container_index} company extraction failed: {e}")
            extracted_company = None

        company_to_use = extracted_company or company_name

        url = ""
        # WorkSource jobId extraction via navigation: click link -> navigate -> read jobId from the detail page URL.
        if link and company_key == "WorkSource":
            link_preview = link[:80] if link else "None"
            logger.debug(
                f"Container {container_index}: [jobId_extract] Processing WorkSource link with click: {link_preview}..."
            )
            try:
                link_selector = selectors.get("link")
                if link_selector:
                    link_elem = await container.query_selector(link_selector)
                    if link_elem:
                        await link_elem.click()
                        logger.debug(f"Container {container_index}: [jobId_extract] Clicked link selector")

                        await page.wait_for_timeout(1000)
                        logger.debug(f"Container {container_index}: [jobId_extract] Navigation wait completed")

                        current_url = page.url
                        job_id_param = extract_url_param(current_url, "jobId")
                        logger.debug(f"Container {container_index}: [jobId_extract] Current page URL: {current_url}")
                        logger.debug(f"Container {container_index}: [jobId_extract] jobId extracted: {job_id_param}")

                        if job_id_param:
                            separator = "&" if "?" in base_url else "?"
                            url = base_url + separator + f"jobId={job_id_param}"
                            logger.debug(
                                f"Container {container_index}: [jobId_extract] Constructed URL with jobId: {url}"
                            )

                        # Note: Don't navigate back. Page state remains valid for subsequent extractions.
                        logger.debug(
                            f"Container {container_index}: [jobId_extract] jobId extracted, ready for next container"
                        )
                    else:
                        logger.warning(
                            f"Container {container_index}: [jobId_extract] Could not find link element to click"
                        )
                else:
                    logger.warning(f"Container {container_index}: [jobId_extract] No link selector configured")
            except Exception as e:
                logger.warning(f"Container {container_index}: [jobId_extract] Click navigation failed: {e}")
                if link:
                    if link.startswith("http"):
                        url = link
                    elif base_url:
                        url = urljoin(base_url, link)
                    else:
                        url = link
                    logger.debug(f"Container {container_index}: [jobId_extract] Fallback: using link directly: {url}")
        elif link and not base_url:
            url = link
            logger.debug(f"Container {container_index}: [jobId_extract] No base_url, using link directly: {url}")
        elif link and base_url:
            if link.startswith("http"):
                url = link
                logger.debug(f"Container {container_index}: [jobId_extract] Absolute link, using as-is: {url}")
            else:
                url = urljoin(base_url, link)
                logger.debug(
                    f"Container {container_index}: [jobId_extract] Relative link, joining with base_url: {url}"
                )

        job_id = generate_job_id(
            company=company_to_use,
            title=title,
            location=location or "",
            url=url or None,
        )

        # Get current timestamp in UTC (matching production crawler format)
        crawled_at_dt = datetime.now(UTC)
        crawled_at = crawled_at_dt.isoformat()

        posted_date = parse_posted_date(posted_on_text, crawled_at_dt)

        logger.debug(f"Container {container_index}: Successfully created JobPosting with ID {job_id}")

        return {
            "id": job_id,
            "title": title,
            "company": company_to_use,
            "location": location or "",
            "url": url or None,
            "description": description or "",
            "requirements": None,
            "salary_min": None,
            "salary_max": None,
            "posted_date": posted_date,
            "crawled_at": crawled_at,
            "status": "pending_review",
            "source_config": company_key,
        }
    except Exception as e:
        logger.warning(f"Container {container_index}: Error extracting job from container: {e}")
        import traceback

        logger.debug(f"Container {container_index}: Exception traceback: {traceback.format_exc()}")
        return None


async def _safe_title(page: Page) -> str:
    try:
        title: str = await page.title()
    except Exception as e:
        logger.debug(f"Could not read page title: {e}")
        return ""
    return title


async def _crawl_company_with_status(
    browser: Browser,
    company_key: str,
    company_config: Dict[str, Any],
    timeout_ms: int = 30000,
) -> tuple[List[Dict[str, Any]], str]:
    if not company_config.get("enabled", True):
        logger.info(f"Skipping disabled company: {company_key}")
        return [], "disabled"

    url = company_config.get("url")
    if not url:
        logger.warning(f"Company {company_key} has no URL configured")
        return [], "no_url"

    company_display_name = company_config.get("name", company_key)

    crawler_config = company_config.get("crawler", {})
    selectors = company_config.get("selectors", {})

    try:
        logger.info(f"Crawling {company_key} at {url}")
        page = await browser.new_page()
        page.set_default_timeout(timeout_ms)

        if not await retry_goto(page, url, max_attempts=3, timeout_ms=timeout_ms, logger=logger):
            logger.warning(f"Failed to navigate to {company_key} career page")
            title = await _safe_title(page)
            await page.close()
            return [], "challenge" if CHALLENGE_TITLE in title else "navigation_failed"

        # WorkSource: use job_card selector to iterate individual cards (20 cards).
        # Other companies use job_container (prevents regression).
        if company_key == "WorkSource":
            job_selector = selectors.get("job_card") or GENERIC_FALLBACK_SELECTORS.get("job_card")
            selector_type = "job_card"
        else:
            job_selector = selectors.get("job_container") or GENERIC_FALLBACK_SELECTORS.get("job_container")
            selector_type = "job_container"

        if not job_selector:
            logger.error(f"No {selector_type} selector found for {company_key}")
            await page.close()
            return [], "error"

        wait_selector = crawler_config.get("wait_for_selector", selectors.get("job_container"))
        if wait_selector:
            try:
                await page.wait_for_selector(wait_selector, timeout=10000)
                logger.debug(f"Found wait selector: {wait_selector}")
            except Exception as e:
                logger.warning(f"Wait selector '{wait_selector}' not found: {e}")

        if job_selector != wait_selector:
            try:
                await page.wait_for_selector(job_selector, timeout=10000)
                logger.debug(f"Found job items: {job_selector}")
            except Exception as e:
                logger.warning(f"Job items '{job_selector}' not found for {company_key}: {e}")

        delay_ms = crawler_config.get("delay_ms", 2000)
        await page.wait_for_timeout(delay_ms)

        job_containers = await page.query_selector_all(job_selector)
        logger.info(f"Found {len(job_containers)} {selector_type} elements in {company_key}")

        jobs: List[Dict[str, Any]] = []
        max_jobs_debug = crawler_config.get("max_jobs_debug")

        for i, container in enumerate(job_containers, 1):
            if max_jobs_debug and i > max_jobs_debug:
                logger.debug(f"Stopping at {max_jobs_debug} jobs (debug mode)")
                break

            try:
                job = await extract_job_from_container(
                    page, container, company_display_name, selectors, url, company_key=company_key, container_index=i
                )
                if job:
                    jobs.append(job)
                    logger.debug(f"Extracted job {i}/{len(job_containers)}: {job['title'][:50]}...")
            except Exception as e:
                logger.warning(f"Failed to extract job {i} from {company_key}: {e}")

        if jobs:
            await page.close()
            logger.info(f"Successfully extracted {len(jobs)} jobs from {company_key}")
            return jobs, "ok"

        title = await _safe_title(page)
        await page.close()
        logger.warning(f"Extracted 0 jobs from {company_key} (page title: {title!r})")
        return jobs, "challenge" if CHALLENGE_TITLE in title else "no_jobs"

    except Exception as e:
        logger.error(f"Error crawling {company_key}: {e}")
        return [], "error"


async def crawl_company_jobs(
    browser: Browser,
    company_key: str,
    company_config: Dict[str, Any],
    timeout_ms: int = 30000,
) -> List[Dict[str, Any]]:
    """Crawl a company career page and return its extracted job dicts."""
    jobs, _ = await _crawl_company_with_status(browser, company_key, company_config, timeout_ms=timeout_ms)
    return jobs


async def crawl_companies(
    companies: Dict[str, Dict[str, Any]],
    headless: bool = True,
    timeout_ms: int = 30000,
) -> Dict[str, List[Dict[str, Any]]]:
    """Crawl each enabled company in one browser session and return its job dicts keyed by company."""
    playwright, browser = await init_browser(headless=headless)
    try:
        results: Dict[str, List[Dict[str, Any]]] = {}
        for company_key, company_config in companies.items():
            if not company_config.get("enabled", True):
                continue
            try:
                results[company_key] = await crawl_company_jobs(
                    browser,
                    company_key,
                    company_config,
                    timeout_ms=timeout_ms,
                )
            except Exception:
                logger.exception(f"Skipping {company_key}: crawl raised")
        return results
    finally:
        await close_browser(playwright, browser)


def _existing_job_count(path: Path) -> Optional[int]:
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    if isinstance(data, list) and data:
        return len(data)
    return None


async def crawl_all_companies(
    config_dir: str = "config_test",
    output_dir: str = "data/work",
    company_filter: Optional[str] = None,
    headless: bool = True,
    timeout_ms: int = 30000,
    force: bool = False,
) -> int:
    """
    Crawl all enabled companies (or filtered set) and write job listings to JSON.

    Args:
        config_dir: Directory containing config JSON files
        output_dir: Directory to write output JSON files
        company_filter: Optional company key to crawl only one company
        headless: If True, run browser in headless mode
        timeout_ms: Page navigation timeout in milliseconds

    Returns:
        Exit code: 0 = success, 1 = config error, 2 = system/browser error
    """
    logger.info("Starting job listing crawler")
    logger.info(f"Config dir: {config_dir}")
    logger.info(f"Output dir: {output_dir}")

    output_path = Path(output_dir)
    try:
        output_path.mkdir(parents=True, exist_ok=True)
    except Exception as e:
        logger.error(f"Failed to create output directory {output_dir}: {e}")
        return 1

    try:
        merged_config = load_all_company_configs(config_dir)
    except (FileNotFoundError, ValueError) as e:
        logger.error(f"Config loading failed: {e}")
        return 1

    companies_to_crawl = merged_config
    if company_filter:
        if company_filter not in companies_to_crawl:
            logger.error(f"Company '{company_filter}' not found in config")
            logger.info(f"Available companies: {', '.join(companies_to_crawl.keys())}")
            return 1
        companies_to_crawl = {company_filter: companies_to_crawl[company_filter]}

    logger.info(f"Crawling {len(companies_to_crawl)} companies")

    playwright: Optional[Playwright] = None
    browser: Optional[Browser] = None
    try:
        playwright, browser = await init_browser(headless=headless)
    except RuntimeError as e:
        logger.error(f"Browser initialization failed: {e}")
        return 2

    summary: List[Dict[str, Any]] = []
    try:
        for company_key, company_config in companies_to_crawl.items():
            try:
                output_file = output_path / f"{company_key}_jobs.json"
                existing_count = None if force else _existing_job_count(output_file)
                if existing_count is not None:
                    logger.info(f"Skipping {company_key}: {output_file} already has {existing_count} jobs")
                    summary.append({"company": company_key, "status": "skipped_existing", "jobs": existing_count})
                    continue

                jobs, status = await _crawl_company_with_status(
                    browser,
                    company_key,
                    company_config,
                    timeout_ms=timeout_ms,
                )
                summary.append({"company": company_key, "status": status, "jobs": len(jobs)})

                try:
                    with open(output_file, "w", encoding="utf-8") as f:
                        json.dump(jobs, f, indent=2, ensure_ascii=False)
                    logger.info(f"Wrote {len(jobs)} jobs to {output_file}")
                except Exception as e:
                    logger.error(f"Failed to write {output_file}: {e}")

            except Exception as e:
                logger.error(f"Error processing company {company_key}: {e}")

        try:
            summary_file = output_path / "crawl_summary.json"
            with open(summary_file, "w", encoding="utf-8") as f:
                json.dump(summary, f, indent=2, ensure_ascii=False)
        except Exception as e:
            logger.error(f"Failed to write crawl summary: {e}")

        logger.info("Crawl completed successfully")
        return 0

    finally:
        await close_browser(playwright, browser)


def main() -> int:
    """Parse CLI arguments and run crawler."""
    parser = argparse.ArgumentParser(
        description="Crawl job listings from company career pages",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog="""
Examples:
  # Crawl all companies
  python -m src.poc.tweak.crawl_list --config-dir config_test --output-dir data/work

  # Crawl single company
  python -m src.poc.tweak.crawl_list --config-dir config_test --company CarbonRobotics

  # Show available companies
  python -m src.poc.tweak.crawl_list --config-dir config_test --list-companies
        """,
    )

    parser.add_argument(
        "--config-dir",
        type=str,
        default="config_test",
        help="Directory containing company config JSON files (default: config_test)",
    )
    parser.add_argument(
        "--output-dir",
        type=str,
        default="data/work",
        help="Directory to write job listing JSON files (default: data/work)",
    )
    parser.add_argument(
        "--company",
        type=str,
        default=None,
        help="Optional: crawl only one company by key (e.g., CarbonRobotics)",
    )
    parser.add_argument(
        "--headless",
        action="store_true",
        default=True,
        help="Run browser in headless mode (default: True)",
    )
    parser.add_argument(
        "--no-headless",
        dest="headless",
        action="store_false",
        help="Run browser in headed mode (for debugging)",
    )
    parser.add_argument(
        "--timeout-ms",
        type=int,
        default=30000,
        help="Page navigation timeout in milliseconds (default: 30000)",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="Re-crawl companies whose jobs file already exists",
    )
    parser.add_argument(
        "--log-level",
        type=str,
        default="INFO",
        choices=["DEBUG", "INFO", "WARNING", "ERROR"],
        help="Logging level (default: INFO)",
    )

    args = parser.parse_args()

    setup_logging(__name__, level=args.log_level)

    try:
        exit_code = asyncio.run(
            crawl_all_companies(
                config_dir=args.config_dir,
                output_dir=args.output_dir,
                company_filter=args.company,
                headless=args.headless,
                timeout_ms=args.timeout_ms,
                force=args.force,
            )
        )
        sys.exit(exit_code)
    except KeyboardInterrupt:
        logger.info("Crawl interrupted by user")
        sys.exit(1)
    except Exception as e:
        logger.error(f"Unexpected error: {e}", exc_info=True)
        sys.exit(2)


if __name__ == "__main__":
    main()
