use std::ffi::OsStr;
use std::process::Stdio;
use std::time::Duration;

use rmcp::model::Tool;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::{ClientInitializeError, RunningService, ServiceError};
use rmcp::transport::TokioChildProcess;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Map, Value};
use thiserror::Error;
use tokio::process::Command;

use crate::app::{TOOL_BATCH_PROCESSOR, TOOL_CRAWL_DETAILS, TOOL_CRAWL_LIST};

// Longer than the Python wrapper's own timeout, so the wrapper reports first.
const TOOL_WAIT: Duration = Duration::from_secs(11 * 60);
const LOG_LEVEL_TOOLS: &[&str] = &[TOOL_CRAWL_LIST, TOOL_CRAWL_DETAILS, TOOL_BATCH_PROCESSOR];

#[derive(Debug, Error)]
pub enum McpClientError {
    #[error("failed to spawn MCP server: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("MCP handshake failed: {0}")]
    Handshake(#[source] Box<ClientInitializeError>),
    #[error("MCP request failed: {0}")]
    Service(#[from] ServiceError),
    #[error("MCP shutdown failed: {0}")]
    Shutdown(#[from] tokio::task::JoinError),
    #[error("tool arguments must be a JSON object or null, got {0}")]
    InvalidArguments(String),
    #[error("tool {name} reported an error: {message}")]
    ToolFailed { name: String, message: String },
    #[error("timeout")]
    Timeout,
}

pub type Result<T> = std::result::Result<T, McpClientError>;

pub struct McpClient {
    service: RunningService<RoleClient, ()>,
    log_level: Option<String>,
    wait: Duration,
}

impl McpClient {
    /// Starts cmd as a child process and completes the MCP stdio handshake.
    // Public helper for callers that need no env or cwd; the binary uses from_command.
    #[allow(dead_code)]
    pub async fn spawn<I, S>(cmd: &str, args: I) -> Result<Self>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut command = Command::new(cmd);
        command.args(args);
        Self::serve(Self::spawn_transport(command)?, None).await
    }

    /// Like spawn but takes a prepared command, e.g. to set environment variables.
    pub async fn from_command(command: Command, log_level: &str) -> Result<Self> {
        Self::serve(Self::spawn_transport(command)?, Some(log_level.to_owned())).await
    }

    #[cfg(test)]
    async fn from_command_with_pid(command: Command) -> Result<(Self, u32)> {
        let transport = Self::spawn_transport(command)?;
        let pid = transport.id().expect("child has a pid right after spawn");
        Ok((Self::serve(transport, None).await?, pid))
    }

    fn spawn_transport(command: Command) -> Result<TokioChildProcess> {
        // stderr is nulled because an inherited stderr would write over the ratatui screen.
        let (transport, _stderr) = TokioChildProcess::builder(command)
            .stderr(Stdio::null())
            .spawn()
            .map_err(McpClientError::Spawn)?;
        Ok(transport)
    }

    async fn serve(transport: TokioChildProcess, log_level: Option<String>) -> Result<Self> {
        let service =
            ().serve(transport)
                .await
                .map_err(|e| McpClientError::Handshake(Box::new(e)))?;
        Ok(Self {
            service,
            log_level,
            wait: TOOL_WAIT,
        })
    }

    #[cfg(test)]
    fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    pub async fn list_tools(&self) -> Result<Vec<Tool>> {
        Ok(self.service.list_all_tools().await?)
    }

    /// Calls name with json_args (a JSON object or null) and returns the joined text content.
    pub async fn call_tool(&self, name: &str, json_args: Value) -> Result<String> {
        let arguments = match json_args {
            Value::Object(map) => Some(map),
            Value::Null => None,
            other => return Err(McpClientError::InvalidArguments(other.to_string())),
        };
        let mut params = CallToolRequestParams::new(name.to_owned());
        params.arguments = tool_arguments(name, arguments, self.log_level.as_deref());

        let result = match tokio::time::timeout(self.wait, self.service.call_tool(params)).await {
            Ok(result) => result?,
            Err(_elapsed) => {
                log_wait_expired(name);
                return Err(McpClientError::Timeout);
            }
        };
        let text = collect_text(&result);
        if result.is_error == Some(true) {
            return Err(McpClientError::ToolFailed {
                name: name.to_owned(),
                message: text,
            });
        }
        Ok(text)
    }

    /// Sends MCP cancellation and waits for the child to exit.
    pub async fn shutdown(self) -> Result<()> {
        self.service.cancel().await?;
        Ok(())
    }
}

fn tool_arguments(
    name: &str,
    arguments: Option<Map<String, Value>>,
    log_level: Option<&str>,
) -> Option<Map<String, Value>> {
    let Some(level) = log_level.filter(|_| LOG_LEVEL_TOOLS.contains(&name)) else {
        return arguments;
    };
    let mut map = arguments.unwrap_or_default();
    map.insert("log_level".to_owned(), Value::from(level));
    Some(map)
}

fn log_wait_expired(name: &str) {
    crate::keylog::write_record(
        log::Level::Warn,
        "mcp",
        "tool call timed out",
        &[("tool", name)],
    );
}

fn collect_text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|block| block.as_text().map(|t| t.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{Duration, Instant};

    /// Answers the MCP initialize request, then `exec`s sleep so the pid is the child itself.
    #[cfg(unix)]
    const FAKE_SERVER: &str = r#"read line; id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/'); printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"fake","version":"0"}}}\n' "$id"; exec sleep 60"#;

    #[cfg(unix)]
    fn process_alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn dropping_client_kills_child() {
        let mut command = Command::new("sh");
        command.args(["-c", FAKE_SERVER]);
        let (client, pid) = McpClient::from_command_with_pid(command)
            .await
            .expect("handshake with fake server");
        assert!(process_alive(pid), "child {pid} should run before drop");

        drop(client);
        let deadline = Instant::now() + Duration::from_secs(5);
        while process_alive(pid) && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!process_alive(pid), "child {pid} survived client drop");
    }

    /// Needs uv and the repo venv; uses a throwaway empty DB under target/, never data/.
    #[tokio::test]
    #[ignore = "spawns the Python MCP server via uv; run with --ignored"]
    async fn lists_tools_from_python_server() {
        let repo = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
        let db_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/mcp-check");
        std::fs::create_dir_all(&db_dir).expect("create temp dir");
        let db = db_dir.join("ats_check.db");
        let _ = std::fs::remove_file(&db);

        let mut command = Command::new("uv");
        command
            .args(["run", "python", "mcp-server"])
            .current_dir(repo)
            .env("ATS_DB_PATH", &db);
        let client = McpClient::from_command(command, "info")
            .await
            .expect("spawn server");

        let tools = client.list_tools().await.expect("list tools");
        let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "batch_processor",
                "crawl_details",
                "crawl_list",
                "get_stats",
                "query_jobs",
            ]
        );

        let stats = client
            .call_tool("get_stats", Value::Null)
            .await
            .expect("call get_stats");
        println!("get_stats: {stats}");
        client.shutdown().await.expect("shutdown");
    }

    /// Answers initialize, then replies to tools/call only after two seconds.
    #[cfg(unix)]
    const FAKE_SLOW_SERVER: &str = r#"while read line; do id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/'); case "$line" in *'"method":"initialize"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{},"serverInfo":{"name":"fake","version":"0"}}}\n' "$id";; *'"method":"tools/call"'*) sleep 2; printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"late"}]}}\n' "$id";; esac; done"#;

    #[test]
    fn call_tool_sends_log_level_on_crawl_tools() {
        for name in [TOOL_CRAWL_LIST, TOOL_CRAWL_DETAILS, TOOL_BATCH_PROCESSOR] {
            let args = tool_arguments(name, None, Some("info")).expect("arguments");
            assert_eq!(args["log_level"], "info", "{name}");
        }
        let existing = json!({"company": "acme"}).as_object().cloned();
        let args = tool_arguments(TOOL_CRAWL_LIST, existing, Some("debug")).expect("arguments");
        assert_eq!(args["company"], "acme");
        assert_eq!(args["log_level"], "debug");
    }

    #[test]
    fn call_tool_omits_log_level_on_query_tools() {
        for name in ["query_jobs", "get_stats"] {
            assert!(tool_arguments(name, None, Some("info")).is_none(), "{name}");
            let existing = json!({"keyword": "rust"}).as_object().cloned();
            let args = tool_arguments(name, existing, Some("info")).expect("arguments");
            assert!(!args.contains_key("log_level"), "{name}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn tui_wait_expires_before_wrapper_timeout() {
        let mut command = Command::new("sh");
        command.args(["-c", FAKE_SLOW_SERVER]);
        let (client, _pid) = McpClient::from_command_with_pid(command)
            .await
            .expect("handshake with fake server");
        let client = client.with_wait(Duration::from_millis(200));

        let err = client
            .call_tool("crawl_list", Value::Null)
            .await
            .expect_err("wait should expire");
        assert!(matches!(err, McpClientError::Timeout), "{err:?}");
        assert_eq!(err.to_string(), "timeout");
    }

    #[test]
    fn default_wait_is_eleven_minutes() {
        assert_eq!(TOOL_WAIT, Duration::from_secs(11 * 60));
    }
}
