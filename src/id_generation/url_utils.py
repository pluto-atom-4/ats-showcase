import re
from typing import Iterable, Optional
from urllib.parse import parse_qsl, urlencode, urlparse, urlunparse


def clean_canonical_url(url: str) -> str:
    """Strip tracking params and fragments to keep URL stable for hashing."""
    parsed = urlparse(url)
    return urlunparse((parsed.scheme, parsed.netloc, parsed.path, "", "", ""))


def canonical_url_with_query_keys(url: str, keys: Iterable[str]) -> str:
    """Canonicalize URL like clean_canonical_url, but keep only the listed query keys.

    Used for portals where a query param is the discriminator (e.g. ``jobId``).
    Fragments are always dropped; query params not in ``keys`` are dropped; the
    original order of kept params is preserved.
    """
    wanted = set(keys)
    parsed = urlparse(url)
    kept = [(k, v) for k, v in parse_qsl(parsed.query, keep_blank_values=True) if k in wanted]
    query = urlencode(kept)
    return urlunparse((parsed.scheme, parsed.netloc, parsed.path, "", query, ""))


def extract_portal_id(url: str) -> Optional[str]:
    """Extract portal-specific ID from URL (e.g., gh_jid, job ID in path)."""
    parsed = urlparse(url)

    if "gh_jid=" in parsed.query:
        match = re.search(r"gh_jid=(\d+)", parsed.query)
        if match:
            return match.group(1)

    path_match = re.search(r"/(\d{8,15})", parsed.path)
    if path_match:
        return path_match.group(1)

    return None


def _host_matches_domain(host: Optional[str], domain: str) -> bool:
    """True if host equals domain or is a subdomain of it (suffix match, not substring)."""
    if not host:
        return False
    host = host.rstrip(".")
    return host == domain or host.endswith("." + domain)


def detect_portal(url: str) -> str:
    """Infer portal type from URL domain and parameters."""
    parsed = urlparse(url)
    host = parsed.hostname or ""

    if "gh_jid=" in parsed.query:
        return "greenhouse"

    if _host_matches_domain(host, "greenhouse.io"):
        return "greenhouse"
    elif _host_matches_domain(host, "myworkdayjobs.com"):
        return "workday"
    elif _host_matches_domain(host, "lever.co"):
        return "lever"
    else:
        return "custom"
