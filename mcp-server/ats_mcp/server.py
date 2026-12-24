import os
from typing import Any

from mcp.server.mcpserver import MCPServer

from ats_mcp import job_tools, tools
from src.storage.assessment_store import AssessmentStore

DB_PATH_ENV = "ATS_DB_PATH"
DEFAULT_DB_PATH = "data/ats_playground.db"

mcp = MCPServer("ats-showcase")
mcp.tool(meta=tools.flags_meta("crawl_list"))(tools.crawl_list)
mcp.tool()(tools.crawl_list_status)
mcp.tool()(tools.crawl_list_cancel)
mcp.tool()(job_tools.list_jobs)
mcp.tool()(job_tools.select_jobs)
mcp.tool(meta=tools.flags_meta("crawl_details"))(tools.crawl_details)
mcp.tool(meta=tools.flags_meta("batch_processor"))(tools.batch_processor)


def _db_path() -> str:
    return os.environ.get(DB_PATH_ENV, DEFAULT_DB_PATH)


@mcp.tool()
def query_jobs(keyword: str, min_score: int = 0) -> list[dict[str, Any]]:
    """Search assessed jobs by keyword, returning those scoring at least min_score."""
    store = AssessmentStore(_db_path())
    try:
        return store.search_by_keyword(keyword, min_score=min_score)
    finally:
        store.close()


@mcp.tool()
def get_stats() -> dict[str, Any]:
    """Return the number of assessed jobs and their average overall score."""
    store = AssessmentStore(_db_path())
    try:
        stats = store.get_stats()
    finally:
        store.close()
    return {
        "job_count": stats.get("total_assessments", 0),
        "avg_score": stats.get("avg_score", 0),
    }


if __name__ == "__main__":
    mcp.run()
