mod app;
mod config;
mod history;
mod keylog;
mod matcher;
mod mcp_client;
mod mcp_envelope;
mod response_log;
mod tool_catalog;
mod ui;

use std::env;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use app::{
    App, Command, TOOL_BATCH_PROCESSOR, TOOL_CRAWL_DETAILS, TOOL_CRAWL_LIST,
    TOOL_CRAWL_LIST_CANCEL, TOOL_CRAWL_LIST_STATUS, TOOL_QUERY, TOOL_STATS,
};
use crossterm::event::{self, DisableMouseCapture, EnableMouseCapture, Event};
use crossterm::execute;
use history::build_history;
use log::LevelFilter;
use matcher::Matcher;
use mcp_client::McpClient;
use ratatui::layout::Rect;
use ratatui::DefaultTerminal;
use serde_json::{json, Value};
use tokio::process::Command as ProcessCommand;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinSet;
use tool_catalog::ToolCatalog;

const DEFAULT_MCP_CMD: &str = "uv run python mcp-server";
const DEFAULT_CONFIG_FILE: &str = "ats-tui.toml";
// Poll instead of blocking read so the loop sees the quit flag from a signal.
const TICK: Duration = Duration::from_millis(100);

type CallOutcome = Result<String, String>;

struct Calls {
    tasks: JoinSet<()>,
    tx: UnboundedSender<CallOutcome>,
    rx: UnboundedReceiver<CallOutcome>,
    poll_tasks: JoinSet<()>,
    poll_tx: UnboundedSender<CallOutcome>,
    poll_rx: UnboundedReceiver<CallOutcome>,
}

impl Calls {
    fn new() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let (poll_tx, poll_rx) = mpsc::unbounded_channel();
        Self {
            tasks: JoinSet::new(),
            tx,
            rx,
            poll_tasks: JoinSet::new(),
            poll_tx,
            poll_rx,
        }
    }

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
        while let Ok(outcome) = self.poll_rx.try_recv() {
            app.finish_poll(outcome);
        }
        while let Some(joined) = self.poll_tasks.try_join_next() {
            if let Err(e) = joined {
                // Without this, awaiting_poll would stay set and polling would never resume or stop.
                if app.awaiting_poll {
                    app.finish_poll(Err(format!("poll task failed: {e}")));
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

/// Returns the path after the first `--config`; a flag with no value is an error.
fn config_arg(args: &[String]) -> Result<Option<PathBuf>, String> {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--config" {
            let value = iter
                .next()
                .ok_or_else(|| "--config requires a path".to_owned())?;
            return Ok(Some(PathBuf::from(value)));
        }
    }
    Ok(None)
}

/// `join` keeps an absolute path as-is, so only relative paths land under the repo root.
fn resolve_config_path(path: &Path, root: &Path) -> PathBuf {
    root.join(path)
}

/// Loads config for startup; `Err` is a fatal message for a bad arg or a missing explicit file.
fn load_startup_config(
    args: &[String],
    root: &Path,
) -> Result<(config::Config, Vec<String>), String> {
    let explicit = config_arg(args)?.map(|path| resolve_config_path(&path, root));
    let default = root.join(DEFAULT_CONFIG_FILE);
    let (config, message) =
        config::load_or_default(explicit.as_deref(), &default).map_err(|e| e.to_string())?;
    Ok((config, message.into_iter().collect()))
}

/// Installs the file logger at `[log].level`; if the file cannot open, key logging stays off.
fn start_logging(log: &config::LogConfig, root: &Path) -> Box<dyn keylog::KeyLog> {
    let level: LevelFilter = log.level.parse().unwrap_or(LevelFilter::Info);
    let path = log.log_file(root);
    match keylog::install_file_logger(&path, level) {
        Ok(()) => keylog::for_level(level),
        Err(err) => {
            eprintln!("warning: cannot open log {}: {err}", path.display());
            Box::new(keylog::NoKeyLog)
        }
    }
}

fn build_matcher_with_startup(matcher_name: &str, startup: &mut Vec<String>) -> Box<dyn Matcher> {
    let (matcher, matcher_message) = matcher::build_matcher(matcher_name);
    startup.extend(matcher_message);
    matcher
}

fn build_command(spec: &str, root: &Path) -> Option<ProcessCommand> {
    let mut parts = spec.split_whitespace();
    let program = parts.next()?;
    let mut command = ProcessCommand::new(program);
    command.args(parts).current_dir(root);
    Some(command)
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    // Exits before ratatui::init so the error prints to a normal terminal, not raw mode.
    let root = repo_root();
    let (config, mut startup) = load_startup_config(&args, &root).unwrap_or_else(|message| {
        eprintln!("error: {message}");
        std::process::exit(2);
    });
    let matcher = build_matcher_with_startup(&config.suggest.matcher, &mut startup);
    let (prompt_history, history_warning) = build_history(&config.history, &root);
    startup.extend(history_warning);
    let help_key = config.keys.help;
    let borders = config.borders;
    let key_log = start_logging(&config.log, &root);
    install_panic_hook();
    let runtime = Runtime::new()?;
    // Keeps a runtime context on this thread so the MCP child's Drop can spawn its kill task.
    let _guard = runtime.enter();
    let quit = Arc::new(AtomicBool::new(false));
    spawn_signal_watcher(&runtime, Arc::clone(&quit))?;
    let log_level = config.log.level.clone();
    let mut app = App {
        matcher,
        ..App::default()
    }
    .with_focus_keys(&config.keys)
    .with_show_python(config.log.level.eq_ignore_ascii_case("trace"))
    .with_layout(config.into_layout())
    .with_borders(borders)
    .with_help_key(help_key)
    .with_key_log(key_log)
    .with_prompt_history(prompt_history)
    .with_prefilled_prompt();
    app.push_startup(&startup);
    let client = start_server(&runtime, &mut app, &log_level, &root).map(Arc::new);
    let mut calls = Calls::new();

    let mut terminal = ratatui::init();
    set_mouse_capture(true);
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
    runtime.block_on(calls.poll_tasks.shutdown());
    restore_terminal();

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

fn set_mouse_capture(on: bool) {
    let mut out = io::stdout();
    let _ = if on {
        execute!(out, EnableMouseCapture)
    } else {
        execute!(out, DisableMouseCapture)
    };
}

fn restore_terminal() {
    set_mouse_capture(false);
    ratatui::restore();
}

/// Restores the terminal before the default hook prints, since the hook runs before unwinding.
fn install_panic_hook() {
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        restore_terminal();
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

fn start_server(
    runtime: &Runtime,
    app: &mut App,
    log_level: &str,
    root: &Path,
) -> Option<McpClient> {
    let spec = env::var("ATS_MCP_CMD").unwrap_or_else(|_| DEFAULT_MCP_CMD.to_owned());
    let Some(command) = build_command(&spec, root) else {
        app.response.push("error: ATS_MCP_CMD is empty".to_owned());
        return None;
    };
    match runtime.block_on(McpClient::from_command(command, log_level)) {
        Ok(client) => {
            let catalog = match runtime.block_on(client.list_tools()) {
                Ok(tools) => ToolCatalog::from_tools(&tools),
                Err(e) => {
                    log::warn!("tool catalog unavailable, Space hints disabled: {e}");
                    ToolCatalog::default()
                }
            };
            app.set_catalog(catalog);
            Some(client)
        }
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
        if let Some(command) = app.due_poll(Instant::now()) {
            dispatch_poll(calls, runtime, client, app, command);
        }
        terminal.draw(|frame| ui::draw(frame, app))?;
        if event::poll(TICK)? {
            match event::read()? {
                Event::Key(key) => {
                    app.handle_key(key);
                    if let Some(command) = app.take_pending() {
                        dispatch(calls, runtime, client, app, command);
                    }
                }
                Event::Mouse(m) => {
                    let size = terminal.size()?;
                    let rect = ui::pane_areas(
                        Rect::new(0, 0, size.width, size.height),
                        &app.layout,
                        &app.visible,
                    )
                    .get("response")
                    .copied();
                    if let Some(d) = ui::wheel_delta(m.kind, m.column, m.row, rect) {
                        app.response.scroll_by(d);
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Int,
    Switch(bool),
}

/// Prompt flag, JSON key, and value kind; the MCP wrapper adds the server-side arguments.
type FlagSpec = (&'static str, &'static str, Kind);

const CRAWL_LIST_FLAGS: &[FlagSpec] = &[
    ("--company", "company", Kind::Text),
    ("--headless", "headless", Kind::Switch(true)),
    ("--no-headless", "headless", Kind::Switch(false)),
    ("--timeout-ms", "timeout_ms", Kind::Int),
    ("--output-dir", "output_dir", Kind::Text),
    ("--config-dir", "config_dir", Kind::Text),
    ("--force", "force", Kind::Switch(true)),
];
const CRAWL_DETAILS_FLAGS: &[FlagSpec] = &[
    ("--input", "input", Kind::Text),
    ("--max-jobs", "max_jobs", Kind::Int),
];
const BATCH_PROCESSOR_FLAGS: &[FlagSpec] = &[
    ("--input-path", "input_path", Kind::Text),
    ("--company", "company", Kind::Text),
];

fn flags_to_json(args: &[String], allowed: &[FlagSpec]) -> Result<Value, String> {
    let mut map = serde_json::Map::new();
    let mut tokens = args.iter();
    while let Some(flag) = tokens.next() {
        let Some((_, key, kind)) = allowed.iter().find(|(name, _, _)| *name == flag.as_str())
        else {
            return Err(format!("unknown argument `{flag}`"));
        };
        let value = match kind {
            Kind::Switch(on) => json!(on),
            Kind::Text => {
                let raw = tokens
                    .next()
                    .ok_or_else(|| format!("{flag} needs a value"))?;
                json!(raw)
            }
            Kind::Int => {
                let raw = tokens
                    .next()
                    .ok_or_else(|| format!("{flag} needs a value"))?;
                let number = raw
                    .parse::<u64>()
                    .map_err(|_| format!("{flag} needs a whole number"))?;
                json!(number)
            }
        };
        map.insert((*key).to_owned(), value);
    }
    Ok(Value::Object(map))
}

/// The MCP tool and JSON arguments for a command; `Ok(None)` when no tool is called.
fn tool_request(command: Command) -> Result<Option<(&'static str, Value)>, String> {
    Ok(match command {
        Command::Usage => None,
        Command::Stats => Some((TOOL_STATS, json!({}))),
        Command::Query { keyword, min_score } => Some((
            TOOL_QUERY,
            json!({ "keyword": keyword, "min_score": min_score }),
        )),
        Command::CrawlList { args } => {
            Some((TOOL_CRAWL_LIST, flags_to_json(&args, CRAWL_LIST_FLAGS)?))
        }
        Command::CrawlListStatus { job } => Some((TOOL_CRAWL_LIST_STATUS, job_args(job)?)),
        Command::CrawlListCancel { job } => Some((TOOL_CRAWL_LIST_CANCEL, job_args(job)?)),
        Command::CrawlDetails { args } => Some((
            TOOL_CRAWL_DETAILS,
            flags_to_json(&args, CRAWL_DETAILS_FLAGS)?,
        )),
        Command::BatchProcessor { args } => Some((
            TOOL_BATCH_PROCESSOR,
            flags_to_json(&args, BATCH_PROCESSOR_FLAGS)?,
        )),
    })
}

fn job_args(job: Option<String>) -> Result<Value, String> {
    job.map(|id| json!({ "job_id": id }))
        .ok_or_else(|| "a job id is required".to_owned())
}

fn dispatch(
    calls: &mut Calls,
    runtime: &Runtime,
    client: Option<&Arc<McpClient>>,
    app: &mut App,
    command: Command,
) {
    let (tool, args) = match tool_request(command) {
        Ok(Some(request)) => request,
        Ok(None) => return,
        Err(message) => {
            app.finish_call(Err(message));
            return;
        }
    };
    let Some(client) = client else {
        app.finish_call(Err("MCP server not running".to_owned()));
        return;
    };
    spawn_call(
        &mut calls.tasks,
        calls.tx.clone(),
        runtime,
        client,
        tool,
        args,
    );
}

fn dispatch_poll(
    calls: &mut Calls,
    runtime: &Runtime,
    client: Option<&Arc<McpClient>>,
    app: &mut App,
    command: Command,
) {
    let request = tool_request(command)
        .and_then(|request| request.ok_or_else(|| "no poll request".to_owned()));
    let (tool, args) = match request {
        Ok(request) => request,
        Err(message) => {
            app.finish_poll(Err(message));
            return;
        }
    };
    let Some(client) = client else {
        app.finish_poll(Err("MCP server not running".to_owned()));
        return;
    };
    spawn_call(
        &mut calls.poll_tasks,
        calls.poll_tx.clone(),
        runtime,
        client,
        tool,
        args,
    );
}

fn spawn_call(
    tasks: &mut JoinSet<()>,
    tx: UnboundedSender<CallOutcome>,
    runtime: &Runtime,
    client: &Arc<McpClient>,
    tool: &'static str,
    args: Value,
) {
    let client = Arc::clone(client);
    tasks.spawn_on(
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
        let root = repo_root();
        let command = build_command(DEFAULT_MCP_CMD, &root).expect("default spec is non-empty");
        let std_command = command.as_std();
        assert_eq!(std_command.get_program(), "uv");
        assert_eq!(std_command.get_current_dir(), Some(root.as_path()));
    }

    #[test]
    fn override_keeps_repo_root_cwd() {
        let root = repo_root();
        let command = build_command("python3 mcp-server", &root).expect("spec is non-empty");
        assert_eq!(command.as_std().get_current_dir(), Some(root.as_path()));
    }

    #[test]
    fn blank_spec_yields_no_command() {
        assert!(build_command("   ", &repo_root()).is_none());
    }

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn config_arg_absent_is_none() {
        assert_eq!(config_arg(&argv(&["--other", "x"])), Ok(None));
    }

    #[test]
    fn config_arg_reads_value_after_flag() {
        assert_eq!(
            config_arg(&argv(&["--other", "--config", "a.toml"])),
            Ok(Some(PathBuf::from("a.toml")))
        );
    }

    #[test]
    fn config_arg_flag_without_value_is_error_not_panic() {
        assert!(config_arg(&argv(&["--config"])).is_err());
    }

    #[test]
    fn relative_config_path_resolves_against_root() {
        let root = repo_root();
        assert_eq!(
            resolve_config_path(Path::new("cfg/a.toml"), &root),
            root.join("cfg/a.toml")
        );
    }

    #[test]
    fn absolute_config_path_is_kept() {
        let abs = env::temp_dir().join("a.toml");
        assert_eq!(resolve_config_path(&abs, &repo_root()), abs);
    }

    fn temp_config(tag: &str, body: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("ats-tui-main-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("cfg.toml");
        std::fs::write(&path, body).expect("write config");
        path
    }

    #[test]
    fn startup_missing_explicit_file_is_error() {
        let path = env::temp_dir().join("ats-tui-main-no-such-file.toml");
        let root = repo_root();
        let err =
            load_startup_config(&argv(&["--config", path.to_str().unwrap()]), &root).unwrap_err();
        assert!(err.contains("not found"), "{err}");
    }

    #[test]
    fn startup_invalid_config_message_lands_in_response_pane() {
        let path = temp_config("invalid", "[test_section\n");
        let (_, messages) =
            load_startup_config(&argv(&["--config", path.to_str().unwrap()]), &repo_root())
                .expect("invalid file is not fatal");
        assert_eq!(messages.len(), 1);
        let mut app = App::default();
        app.push_startup(&messages);
        assert!(app.response[0].contains("cfg.toml"), "{:?}", app.response);
        std::fs::remove_dir_all(path.parent().unwrap()).expect("cleanup");
    }

    #[test]
    fn startup_config_carries_matcher_name_without_message() {
        let path = temp_config("matcher-ok", "[suggest]\nmatcher = \"substring\"\n");
        let (config, messages) =
            load_startup_config(&argv(&["--config", path.to_str().unwrap()]), &repo_root())
                .expect("valid file loads");
        assert_eq!(config.suggest.matcher, "substring");
        assert!(messages.is_empty(), "{messages:?}");
        std::fs::remove_dir_all(path.parent().unwrap()).expect("cleanup");
    }

    #[test]
    fn startup_unknown_matcher_appends_exact_fallback_message() {
        let path = temp_config("matcher-bogus", "[suggest]\nmatcher = \"foo\"\n");
        let (config, mut startup) =
            load_startup_config(&argv(&["--config", path.to_str().unwrap()]), &repo_root())
                .expect("valid file loads");
        build_matcher_with_startup(&config.suggest.matcher, &mut startup);
        assert_eq!(
            startup,
            vec![format!(
                "unknown matcher `foo`, using {}",
                matcher::DEFAULT_MATCHER
            )]
        );
        std::fs::remove_dir_all(path.parent().unwrap()).expect("cleanup");
    }

    #[test]
    fn stats_and_query_requests_are_unchanged() {
        assert_eq!(
            tool_request(Command::Stats),
            Ok(Some(("get_stats", json!({}))))
        );
        assert_eq!(
            tool_request(Command::Query {
                keyword: "rust".to_owned(),
                min_score: 70,
            }),
            Ok(Some((
                "query_jobs",
                json!({ "keyword": "rust", "min_score": 70 })
            )))
        );
    }

    #[test]
    fn crawl_list_status_and_cancel_send_job_id() {
        let job = Some("job-1".to_owned());
        assert_eq!(
            tool_request(Command::CrawlListStatus { job: job.clone() }),
            Ok(Some(("crawl_list_status", json!({ "job_id": "job-1" }))))
        );
        assert_eq!(
            tool_request(Command::CrawlListCancel { job }),
            Ok(Some(("crawl_list_cancel", json!({ "job_id": "job-1" }))))
        );
        assert!(tool_request(Command::CrawlListStatus { job: None }).is_err());
    }

    #[test]
    fn usage_request_calls_no_tool() {
        assert_eq!(tool_request(Command::Usage), Ok(None));
    }

    #[test]
    fn crawl_list_maps_allowed_flags_to_keys() {
        let command = Command::CrawlList {
            args: argv(&["--company", "Acme", "--no-headless", "--timeout-ms", "5000"]),
        };
        assert_eq!(
            tool_request(command),
            Ok(Some((
                "crawl_list",
                json!({ "company": "Acme", "headless": false, "timeout_ms": 5000 })
            )))
        );
    }

    #[test]
    fn crawl_list_flag_names_match_server_order() {
        let expected = [
            "--company",
            "--headless",
            "--no-headless",
            "--timeout-ms",
            "--output-dir",
            "--config-dir",
            "--force",
        ];
        let actual: Vec<&str> = CRAWL_LIST_FLAGS.iter().map(|(name, _, _)| *name).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn crawl_list_force_maps_to_true() {
        let command = Command::CrawlList {
            args: argv(&["--company", "Acme", "--force"]),
        };
        assert_eq!(
            tool_request(command),
            Ok(Some((
                "crawl_list",
                json!({ "company": "Acme", "force": true })
            )))
        );
    }

    #[test]
    fn crawl_list_sends_output_and_config_dirs() {
        let command = Command::CrawlList {
            args: argv(&["--output-dir", "out", "--config-dir", "cfg"]),
        };
        assert_eq!(
            tool_request(command),
            Ok(Some((
                "crawl_list",
                json!({ "output_dir": "out", "config_dir": "cfg" })
            )))
        );
    }

    #[test]
    fn crawl_details_maps_allowed_flags_to_keys() {
        let command = Command::CrawlDetails {
            args: argv(&["--input", "data/work/a_jobs.json", "--max-jobs", "5"]),
        };
        assert_eq!(
            tool_request(command),
            Ok(Some((
                "crawl_details",
                json!({ "input": "data/work/a_jobs.json", "max_jobs": 5 })
            )))
        );
    }

    #[test]
    fn batch_processor_maps_allowed_flags_to_keys() {
        let command = Command::BatchProcessor {
            args: argv(&[
                "--input-path",
                "data/work/a_details.json",
                "--company",
                "Acme",
            ]),
        };
        assert_eq!(
            tool_request(command),
            Ok(Some((
                "batch_processor",
                json!({ "input_path": "data/work/a_details.json", "company": "Acme" })
            )))
        );
    }

    #[test]
    fn tool_flag_outside_allow_list_is_rejected() {
        let command = Command::CrawlDetails {
            args: argv(&["--company", "Acme"]),
        };
        assert_eq!(
            tool_request(command),
            Err("unknown argument `--company`".to_owned())
        );
    }

    #[test]
    fn non_integer_timeout_is_rejected() {
        let command = Command::CrawlList {
            args: argv(&["--company", "Acme", "--timeout-ms", "soon"]),
        };
        assert_eq!(
            tool_request(command),
            Err("--timeout-ms needs a whole number".to_owned())
        );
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
