mod app;
// list_tools has no non-test caller yet; mcp_client.rs is frozen for #1130.
#[allow(dead_code)]
mod mcp_client;
mod ui;

use std::env;
use std::io;

use app::{App, Command};
use crossterm::event::{self, Event};
use mcp_client::McpClient;
use ratatui::DefaultTerminal;
use serde_json::json;
use tokio::runtime::Runtime;

const DEFAULT_MCP_CMD: &str = "uv run python -m src.mcp_server";

fn main() -> io::Result<()> {
    let runtime = Runtime::new()?;
    // Keeps a runtime context on this thread so the MCP child's Drop can spawn its kill task on panic.
    let _guard = runtime.enter();
    let mut app = App::default();
    let client = start_server(&runtime, &mut app);

    let mut terminal = ratatui::init();
    let result = run(&mut terminal, &runtime, client.as_ref(), &mut app);
    ratatui::restore();

    if let Some(client) = client {
        if let Err(e) = runtime.block_on(client.shutdown()) {
            eprintln!("warning: MCP server shutdown: {e}");
        }
    }
    result
}

fn start_server(runtime: &Runtime, app: &mut App) -> Option<McpClient> {
    let spec = env::var("ATS_MCP_CMD").unwrap_or_else(|_| DEFAULT_MCP_CMD.to_owned());
    let mut parts = spec.split_whitespace();
    let Some(program) = parts.next() else {
        app.response.push("error: ATS_MCP_CMD is empty".to_owned());
        return None;
    };
    match runtime.block_on(McpClient::spawn(program, parts)) {
        Ok(client) => Some(client),
        Err(e) => {
            app.response.push(format!("error: {e}"));
            None
        }
    }
}

fn run(
    terminal: &mut DefaultTerminal,
    runtime: &Runtime,
    client: Option<&McpClient>,
    app: &mut App,
) -> io::Result<()> {
    while !app.should_quit {
        terminal.draw(|frame| ui::draw(frame, app))?;
        if let Event::Key(key) = event::read()? {
            app.handle_key(key);
            if let Some(command) = app.take_pending() {
                dispatch(runtime, client, app, command);
            }
        }
    }
    Ok(())
}

fn dispatch(runtime: &Runtime, client: Option<&McpClient>, app: &mut App, command: Command) {
    let (tool, args) = match command {
        Command::Usage => return,
        Command::Stats => ("get_stats", json!({})),
        Command::Query { keyword, min_score } => (
            "query_jobs",
            json!({ "keyword": keyword, "min_score": min_score }),
        ),
    };
    let Some(client) = client else {
        app.response
            .push("error: MCP server not running".to_owned());
        return;
    };
    match runtime.block_on(client.call_tool(tool, args)) {
        Ok(text) => app.response.extend(text.lines().map(str::to_owned)),
        Err(e) => app.response.push(format!("error: {e}")),
    }
}
