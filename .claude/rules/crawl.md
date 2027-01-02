---
paths:
  - "src/poc/tweak/**"
  - "tests/poc/tweak/**"
  - "config/**"
---

# Crawl Phase Rules

Playwright automation patterns, CSS selectors, rate limiting, async coordination.

## Playwright Setup & Patterns

**Start browser:**
```python
from src.poc.tweak.crawl_list import crawl_companies

jobs_by_company = await crawl_companies(companies, headless=True)
```

**Always use async context manager** – ensures proper cleanup even if errors occur.

**CSS selector best practices:**
- Test selectors in browser DevTools first
- Include fallbacks: primary selector + secondary selector pair
- Don't hardcode page 1–10; use pagination loops
- Extract text with `.text_content()` or `.evaluate(js)` depending on dynamic content

**Handle dynamic content:**
- Rendered sites (React, Vue): Playwright waits for network idle
- Static sites: Just scrape with selectors
- Check for job count before/after to detect missing items

**Rate limiting:**
- Set in config: `crawl_delay: 2000` (ms between requests)
- Respects robots.txt implicitly via delay
- Network errors: retry with exponential backoff (max 3 attempts)

## Error Handling

See [Crawl-Phase Error Handling](./_common.md#crawl-phase-error-handling) for timeout, login, rate limiting, and selector issues.

## Config File Format

```json
{
  "companies": {
    "Company Name": {
      "enabled": true,
      "name": "Company Name",
      "url": "https://careers.company.com/jobs",
      "selectors": {
        "job_container": ".job-posting",
        "title": ".job-title",
        "location": ".job-location",
        "description_selector": ".job-description",
        "requirements_selector": ".job-requirements",
        "link": "a.job-link"
      },
      "crawler": {
        "fetch_detail": false
      }
    }
  }
}
```

## Verification Commands

See [Crawling Commands](./_common.md#crawling-extraction) for test, directory crawl, and log watching commands.
