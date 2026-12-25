from mcp.server.mcpserver import MCPServer

from ats_mcp import job_tools, queries, tools

mcp = MCPServer("ats-showcase")
mcp.tool(meta=tools.flags_meta("crawl_list"))(tools.crawl_list)
mcp.tool()(tools.crawl_list_status)
mcp.tool()(tools.crawl_list_cancel)
mcp.tool()(job_tools.list_jobs)
mcp.tool()(job_tools.select_jobs)
mcp.tool(meta=tools.flags_meta("crawl_details"))(tools.crawl_details)
mcp.tool(meta=tools.flags_meta("batch_processor"))(tools.batch_processor)
mcp.tool()(queries.query_jobs)
mcp.tool()(queries.get_stats)


if __name__ == "__main__":
    mcp.run()
