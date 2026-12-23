use std::sync::Arc;

use serde_json::Value;
use tokio::runtime::Runtime;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};
use tokio::task::JoinSet;

use crate::app::{App, Command};
use crate::mcp_client::McpClient;
use crate::tool_request::tool_request;

type CallOutcome = Result<String, String>;

pub(crate) struct Calls {
    pub(crate) tasks: JoinSet<()>,
    tx: UnboundedSender<CallOutcome>,
    rx: UnboundedReceiver<CallOutcome>,
    pub(crate) poll_tasks: JoinSet<()>,
    poll_tx: UnboundedSender<CallOutcome>,
    poll_rx: UnboundedReceiver<CallOutcome>,
}

impl Calls {
    pub(crate) fn new() -> Self {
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

    pub(crate) fn drain(&mut self, app: &mut App) {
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

pub(crate) fn dispatch(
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

pub(crate) fn dispatch_poll(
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
