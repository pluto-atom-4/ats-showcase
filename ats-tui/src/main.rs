mod app;
// list_tools has no non-test caller yet; mcp_client.rs is frozen for #1130.
#[allow(dead_code)]
mod mcp_client;
mod ui;

use std::env;
use std::io;
use std::path::{Path, PathBuf};

use app::{App, Command};
use crossterm::event::{self, Event};
use mcp_client::McpClient;
use ratatui::DefaultTerminal;
use serde_json::json;
use tokio::process::Command as ProcessCommand;
use tokio::runtime::Runtime;

const DEFAULT_MCP_CMD: &str = "uv run python -m src.mcp_server";

/// The MCP server imports `src.*` relative to the repo root, so the child must run there.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap_or(Path::new("."))
        .to_path_buf()
}

fn build_command(spec: &str) -> Option<ProcessCommand> {
    let mut parts = spec.split_whitespace();
    let program = parts.next()?;
    let mut command = ProcessCommand::new(program);
    command.args(parts).current_dir(repo_root());
    Some(command)
}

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
    let Some(command) = build_command(&spec) else {
        app.response.push("error: ATS_MCP_CMD is empty".to_owned());
        return None;
    };
    match runtime.block_on(McpClient::from_command(command)) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repo_root_holds_pyproject() {
        assert!(repo_root().join("pyproject.toml").is_file());
    }

    #[test]
    fn default_command_runs_from_repo_root() {
        let command = build_command(DEFAULT_MCP_CMD).expect("default spec is non-empty");
        let std_command = command.as_std();
        assert_eq!(std_command.get_program(), "uv");
        assert_eq!(std_command.get_current_dir(), Some(repo_root().as_path()));
    }

    #[test]
    fn override_keeps_repo_root_cwd() {
        let command = build_command("python3 -m src.mcp_server").expect("spec is non-empty");
        assert_eq!(
            command.as_std().get_current_dir(),
            Some(repo_root().as_path())
        );
    }

    #[test]
    fn blank_spec_yields_no_command() {
        assert!(build_command("   ").is_none());
    }
}
