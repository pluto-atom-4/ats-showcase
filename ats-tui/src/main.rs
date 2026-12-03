mod app;
mod config;
mod mcp_client;
mod suggest;
mod ui;

use std::env;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use app::{App, Command};
use crossterm::event::{self, Event};
use mcp_client::McpClient;
use ratatui::DefaultTerminal;
use serde_json::json;
use tokio::process::Command as ProcessCommand;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinSet;

const DEFAULT_MCP_CMD: &str = "uv run python -m src.mcp_server";
// Poll instead of blocking read so the loop sees the quit flag from a signal.
const TICK: Duration = Duration::from_millis(100);

type CallOutcome = Result<String, String>;

/// In-flight call tasks and the channel that carries their outcomes back to the loop.
struct Calls {
    tasks: JoinSet<()>,
    tx: UnboundedSender<CallOutcome>,
    rx: UnboundedReceiver<CallOutcome>,
}

impl Calls {
    fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            tasks: JoinSet::new(),
            tx,
            rx,
        }
    }

    /// Applies finished calls without blocking; a task that died without sending is an error.
    fn drain(&mut self, app: &mut App) {
        while let Ok(outcome) = self.rx.try_recv() {
            app.finish_call(outcome);
        }
        while let Some(joined) = self.tasks.try_join_next() {
            if let Err(e) = joined {
                if app.busy {
                    app.finish_call(Err(format!("call task failed: {e}")));
                }
            }
        }
    }
}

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
    install_panic_hook();
    let runtime = Runtime::new()?;
    // Keeps a runtime context on this thread so the MCP child's Drop can spawn its kill task.
    let _guard = runtime.enter();
    let quit = Arc::new(AtomicBool::new(false));
    spawn_signal_watcher(&runtime, Arc::clone(&quit))?;
    let mut app = App::default();
    let client = start_server(&runtime, &mut app).map(Arc::new);
    let mut calls = Calls::new();

    let mut terminal = ratatui::init();
    // Catching the unwind lets the MCP child get an explicit shutdown before the runtime drops.
    let outcome = panic::catch_unwind(AssertUnwindSafe(|| {
        run(
            &mut terminal,
            &runtime,
            &mut calls,
            client.as_ref(),
            &mut app,
            &quit,
        )
    }));
    // Tasks hold Arc clones, so they must finish before the client can be unwrapped.
    runtime.block_on(calls.tasks.shutdown());
    ratatui::restore();

    if let Some(client) = client.and_then(Arc::into_inner) {
        if let Err(e) = runtime.block_on(client.shutdown()) {
            eprintln!("warning: MCP server shutdown: {e}");
        }
    }
    match outcome {
        Ok(result) => result,
        Err(payload) => panic::resume_unwind(payload),
    }
}

/// Restores the terminal before the default hook prints, since the hook runs before unwinding.
fn install_panic_hook() {
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        ratatui::restore();
        default_hook(info);
    }));
}

#[cfg(unix)]
fn spawn_signal_watcher(runtime: &Runtime, quit: Arc<AtomicBool>) -> io::Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    runtime.spawn(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
        }
        quit.store(true, Ordering::SeqCst);
    });
    Ok(())
}

#[cfg(not(unix))]
fn spawn_signal_watcher(runtime: &Runtime, quit: Arc<AtomicBool>) -> io::Result<()> {
    runtime.spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            quit.store(true, Ordering::SeqCst);
        }
    });
    Ok(())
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
    calls: &mut Calls,
    client: Option<&Arc<McpClient>>,
    app: &mut App,
    quit: &AtomicBool,
) -> io::Result<()> {
    while !app.should_quit && !quit.load(Ordering::SeqCst) {
        calls.drain(app);
        terminal.draw(|frame| ui::draw(frame, app))?;
        if event::poll(TICK)? {
            if let Event::Key(key) = event::read()? {
                app.handle_key(key);
                if let Some(command) = app.take_pending() {
                    dispatch(calls, runtime, client, app, command);
                }
            }
        }
    }
    Ok(())
}

fn dispatch(
    calls: &mut Calls,
    runtime: &Runtime,
    client: Option<&Arc<McpClient>>,
    app: &mut App,
    command: Command,
) {
    let (tool, args) = match command {
        Command::Usage => return,
        Command::Stats => ("get_stats", json!({})),
        Command::Query { keyword, min_score } => (
            "query_jobs",
            json!({ "keyword": keyword, "min_score": min_score }),
        ),
    };
    let Some(client) = client else {
        app.finish_call(Err("MCP server not running".to_owned()));
        return;
    };
    let client = Arc::clone(client);
    let tx = calls.tx.clone();
    calls.tasks.spawn_on(
        async move {
            let outcome = client
                .call_tool(tool, args)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(outcome);
        },
        runtime.handle(),
    );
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

    #[cfg(unix)]
    #[test]
    fn sigterm_sets_quit_flag() {
        let runtime = Runtime::new().expect("runtime");
        let _guard = runtime.enter();
        let quit = Arc::new(AtomicBool::new(false));
        spawn_signal_watcher(&runtime, Arc::clone(&quit)).expect("register handlers");

        // Handlers are registered, so this SIGTERM is caught instead of killing the test binary.
        let status = std::process::Command::new("kill")
            .args(["-TERM", &std::process::id().to_string()])
            .status()
            .expect("run kill");
        assert!(status.success());

        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !quit.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(quit.load(Ordering::SeqCst), "SIGTERM did not set quit flag");
    }
}
