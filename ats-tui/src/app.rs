use std::collections::HashMap;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::config::{Borders, Cell, Chord, KeysConfig, LayoutSection, Node};
use crate::history::{HistoryStore, MemoryHistory};
use crate::job_listing::{parse_job_listing, JobListing};
use crate::keylog::{write_record, KeyLog, NoKeyLog};
use crate::matcher::{build_matcher, Matcher, RankedMatch, DEFAULT_MATCHER};
use crate::mcp_envelope::{envelope_lines, parse_job_result, Envelope, JobResult};
use crate::response_log::ResponseLog;
use crate::selection::SelectorState;
use crate::tool_catalog::{FlagHint, ParamHint, ToolCatalog};
use serde_json::Value;

const USAGE_HINT: &str = "usage: /stats | /jobs | /select <job_id>... | /query <keyword> [min_score] | /crawl_list | /crawl_details | /batch_processor | /crawl_list_status [job_id] | /crawl_list_cancel [job_id]";
const UNKNOWN_HINT: &str = "error: unknown command, use /stats | /jobs | /select <job_id>... | /query <keyword> [min_score] | /crawl_list | /crawl_details | /batch_processor | /crawl_list_status [job_id] | /crawl_list_cancel [job_id]";
const WAITING_HINT: &str = "[waiting...]";
const NO_HISTORY_HINT: &str = "No previous prompt in history.";
const NO_JOBS_HINT: &str = "no jobs in data/work";
const FLOATING_PAGE: i16 = 10;
const COMMAND_WORDS: [&str; 9] = [
    "stats",
    "query",
    "jobs",
    "select",
    "crawl_list",
    "crawl_details",
    "batch_processor",
    "crawl_list_status",
    "crawl_list_cancel",
];
const HISTORY_CAP: usize = 50;
const HISTORY_PICKER_ROWS: usize = 10;
const POLL_INTERVAL: Duration = Duration::from_secs(5);
const RUNNING_STATUS: &str = "running";
pub(crate) const TOOL_STATS: &str = "get_stats";
pub(crate) const TOOL_QUERY: &str = "query_jobs";
pub(crate) const TOOL_CRAWL_LIST: &str = "crawl_list";
pub(crate) const TOOL_CRAWL_DETAILS: &str = "crawl_details";
pub(crate) const TOOL_BATCH_PROCESSOR: &str = "batch_processor";
pub(crate) const TOOL_CRAWL_LIST_STATUS: &str = "crawl_list_status";
pub(crate) const TOOL_CRAWL_LIST_CANCEL: &str = "crawl_list_cancel";
pub(crate) const TOOL_LIST_JOBS: &str = "list_jobs";
pub(crate) const TOOL_SELECT_JOBS: &str = "select_jobs";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Stats,
    ListJobs,
    SelectJobs { ids: Vec<String> },
    Query { keyword: String, min_score: i64 },
    CrawlList { args: Vec<String> },
    CrawlListStatus { job: Option<String> },
    CrawlListCancel { job: Option<String> },
    CrawlDetails { args: Vec<String> },
    BatchProcessor { args: Vec<String> },
    Usage,
}

pub fn parse_command(input: &str) -> Command {
    let Some(rest) = input.trim_start().strip_prefix('/') else {
        return Command::Usage;
    };
    let mut parts = rest.split_whitespace();
    let word = parts.next().map(str::to_ascii_lowercase);
    let args: Vec<&str> = parts.collect();
    match word.as_deref() {
        Some("stats") if args.is_empty() => Command::Stats,
        Some("jobs") if args.is_empty() => Command::ListJobs,
        Some("select") if !args.is_empty() => Command::SelectJobs { ids: owned(&args) },
        Some("query") => parse_query(&args),
        Some("crawl_list") => Command::CrawlList { args: owned(&args) },
        Some("crawl_list_status") => {
            job_command(&args).map_or(Command::Usage, |job| Command::CrawlListStatus { job })
        }
        Some("crawl_list_cancel") => {
            job_command(&args).map_or(Command::Usage, |job| Command::CrawlListCancel { job })
        }
        Some("crawl_details") => Command::CrawlDetails { args: owned(&args) },
        Some("batch_processor") => Command::BatchProcessor { args: owned(&args) },
        _ => Command::Usage,
    }
}

fn job_command(args: &[&str]) -> Option<Option<String>> {
    match args {
        [] => Some(None),
        [id] if !id.starts_with('-') => Some(Some((*id).to_owned())),
        ["--job", id] => Some(Some((*id).to_owned())),
        _ => None,
    }
}

fn unknown_word(input: &str) -> Option<String> {
    let word = input
        .trim_start()
        .strip_prefix('/')?
        .split_whitespace()
        .next()?
        .to_ascii_lowercase();
    (!COMMAND_WORDS.contains(&word.as_str())).then_some(word)
}

fn non_command_reply(line: &str) -> &'static str {
    match unknown_word(line) {
        Some(word) => {
            log::warn!("unknown command word `{word}`");
            UNKNOWN_HINT
        }
        None => USAGE_HINT,
    }
}

fn owned(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_owned()).collect()
}

fn parse_query(args: &[&str]) -> Command {
    let min_score = match args {
        [_] => Some(0),
        [_, score] => score.parse::<i64>().ok().filter(|n| *n >= 0),
        _ => None,
    };
    match (args.first(), min_score) {
        (Some(keyword), Some(min_score)) => Command::Query {
            keyword: (*keyword).to_owned(),
            min_score,
        },
        _ => Command::Usage,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneDef {
    pub id: &'static str,
    pub title: &'static str,
}

pub const PANES: &[PaneDef] = &[
    PaneDef {
        id: "prompt",
        title: "Prompt",
    },
    PaneDef {
        id: "response",
        title: "Response",
    },
    PaneDef {
        id: "sessions",
        title: "Sessions",
    },
];

/// Index into `PANES`; Prompt is `Focus(0)`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Focus(pub usize);

pub(crate) const PROMPT_FOCUS: Focus = Focus(0);

fn focus_table(keys: &KeysConfig) -> Vec<(Chord, Focus)> {
    vec![
        (keys.focus_prompt, PROMPT_FOCUS),
        (keys.focus_response, Focus(1)),
        (keys.focus_sessions, Focus(2)),
    ]
}

fn help_text(help_key: &Chord, jobs_key: &Chord, focus_keys: &[(Chord, Focus)]) -> String {
    let focus = focus_keys
        .iter()
        .map(|(chord, _)| chord.label())
        .collect::<Vec<_>>()
        .join("/");
    format!(
        "Commands:\n\
/stats\n\
/jobs\n\
/select <job_id>...\n\
/query <keyword> [min_score]\n\
/crawl_list\n\
/crawl_list_status [job_id]\n\
/crawl_list_cancel [job_id]\n\
/crawl_details\n\
/batch_processor\n\
Keys:\n\
Enter submit (prompt focused)\n\
Tab accept suggestion (list open) or flag hint\n\
Ctrl+R history picker\n\
{focus} focus prompt/response/sessions\n\
{} this help\n\
Alt+q quit\n\
{} job selector\n\
Ctrl+C quit\n\
Help window: Esc close, Up/Down/PageUp/PageDown scroll",
        help_key.label(),
        jobs_key.label()
    )
}

pub struct Suggestions {
    pub matches: Vec<RankedMatch>,
    pub selected: usize,
}

pub struct FloatingWindow {
    pub title: String,
    pub lines: Vec<String>,
    pub scroll: u16,
}

pub struct HistoryPicker {
    pub query: String,
    pub entries: Vec<String>,
    pub selected: usize,
}

fn picker_entries(history: &dyn HistoryStore, query: &str) -> Vec<String> {
    let needle = query.to_lowercase();
    history
        .recent(usize::MAX)
        .into_iter()
        .filter(|line| line.to_lowercase().contains(&needle))
        .take(HISTORY_PICKER_ROWS)
        .map(str::to_owned)
        .collect()
}

pub struct App {
    pub focus: Focus,
    pub prompt: String,
    /// Char index (not byte); always <= prompt char count.
    pub cursor: usize,
    pub response: ResponseLog,
    pub sessions: Vec<String>,
    pub should_quit: bool,
    pub pending: Option<Command>,
    pub busy: bool,
    pub candidates: Vec<String>,
    pub suggestions: Option<Suggestions>,
    pub floating: Option<(FloatingWindow, Focus)>,
    pub history_picker: Option<HistoryPicker>,
    pub(crate) selector: Option<SelectorState>,
    /// Index into the newest-first history while recalling; `None` when not recalling.
    pub(crate) recall: Option<usize>,
    pub(crate) recall_draft: String,
    pub layout: LayoutSection,
    pub(crate) borders: Borders,
    pub visible: Vec<&'static str>,
    pub matcher: Box<dyn Matcher>,
    pub help_key: Chord,
    pub jobs_key: Chord,
    pub focus_keys: Vec<(Chord, Focus)>,
    pub key_log: Box<dyn KeyLog>,
    pub in_flight: Option<&'static str>,
    pub(crate) crawl_all_in_flight: bool,
    pub show_python: bool,
    pub(crate) catalog: ToolCatalog,
    // pub(crate): main.rs builds App with `..App::default()`, which needs visible fields.
    pub(crate) history: Vec<String>,
    pub(crate) prompt_history: Box<dyn HistoryStore>,
    pub(crate) prompt_history_warned: bool,
    pub(crate) submit_counts: HashMap<String, u32>,
    pub crawl_job: Option<String>,
    pub polling: bool,
    pub next_poll: Option<Instant>,
    pub awaiting_poll: bool,
    pub crawl_started: Option<Instant>,
    pub request_started: Option<Instant>,
}

impl Default for App {
    fn default() -> Self {
        let mut app = Self {
            matcher: build_matcher(DEFAULT_MATCHER).0,
            focus: Focus::default(),
            prompt: String::new(),
            cursor: 0,
            response: ResponseLog::default(),
            sessions: Vec::new(),
            should_quit: false,
            pending: None,
            busy: false,
            candidates: Vec::new(),
            suggestions: None,
            floating: None,
            history_picker: None,
            selector: None,
            recall: None,
            recall_draft: String::new(),
            layout: LayoutSection::builtin(),
            borders: Borders::default(),
            visible: PANES.iter().map(|pane| pane.id).collect(),
            help_key: Chord::DEFAULT_HELP,
            jobs_key: KeysConfig::default().jobs,
            focus_keys: focus_table(&KeysConfig::default()),
            key_log: Box::new(NoKeyLog),
            in_flight: None,
            crawl_all_in_flight: false,
            show_python: false,
            catalog: ToolCatalog::default(),
            history: Vec::new(),
            prompt_history: Box::new(MemoryHistory::default()),
            prompt_history_warned: false,
            submit_counts: HashMap::new(),
            crawl_job: None,
            polling: false,
            next_poll: None,
            awaiting_poll: false,
            crawl_started: None,
            request_started: None,
        };
        app.rebuild_candidates();
        app
    }
}

impl App {
    pub fn with_layout(mut self, layout: LayoutSection) -> Self {
        let mut visible = Vec::new();
        leaf_ids(&layout.panes, &mut visible);
        self.visible = visible;
        self.layout = layout;
        self
    }

    pub fn with_borders(mut self, borders: Borders) -> Self {
        self.borders = borders;
        self
    }

    pub fn with_show_python(mut self, show_python: bool) -> Self {
        self.show_python = show_python;
        self
    }

    pub fn with_help_key(mut self, chord: Chord) -> Self {
        self.help_key = chord;
        self
    }

    pub fn with_focus_keys(mut self, keys: &KeysConfig) -> Self {
        self.focus_keys = focus_table(keys);
        self.jobs_key = keys.jobs;
        self
    }

    pub fn with_prompt_history(mut self, prompt_history: Box<dyn HistoryStore>) -> Self {
        self.prompt_history = prompt_history;
        self
    }

    /// Fills the prompt with the newest saved entry, or hints when there is none.
    pub fn with_prefilled_prompt(mut self) -> Self {
        match self.prompt_history.latest().map(str::to_owned) {
            Some(last) => {
                self.cursor = last.chars().count();
                self.prompt = last;
            }
            None => self.response.push(NO_HISTORY_HINT.to_owned()),
        }
        self
    }

    pub fn with_key_log(mut self, key_log: Box<dyn KeyLog>) -> Self {
        self.key_log = key_log;
        self
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        self.key_log.record(&key);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }
        if self.selector.is_some() {
            self.handle_selector_key(key);
            return;
        }
        if self.floating.is_some() {
            if self.history_picker.is_some() {
                self.handle_picker_key(key);
            } else {
                self.handle_floating_key(key.code);
            }
            return;
        }
        if self.help_key.matches(&key) {
            self.open_floating(
                "Help",
                &help_text(&self.help_key, &self.jobs_key, &self.focus_keys),
            );
            return;
        }
        if self.jobs_key.matches(&key) && !self.busy {
            self.request_job_list();
            return;
        }
        // Consumed even when the pane is hidden, so a Shift+letter chord does not also type.
        if let Some(&(_, focus)) = self
            .focus_keys
            .iter()
            .find(|(chord, _)| chord.matches(&key))
        {
            if self.visible.contains(&PANES[focus.0].id) {
                self.focus = focus;
            }
            return;
        }
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('q') if alt => self.should_quit = true,
            KeyCode::Enter if self.focus == PROMPT_FOCUS && !self.busy => self.submit(),
            KeyCode::Tab if self.suggestions.is_some() => self.accept_suggestion(),
            KeyCode::Tab if self.focus == PROMPT_FOCUS && self.flag_hint().is_some() => {
                self.accept_flag_hint()
            }
            KeyCode::Char('r') if ctrl && !alt && self.focus == PROMPT_FOCUS => {
                self.open_history_picker()
            }
            KeyCode::Esc if self.suggestions.is_some() => self.suggestions = None,
            KeyCode::Up if self.suggestions.is_some() => self.move_selection(-1),
            KeyCode::Down if self.suggestions.is_some() => self.move_selection(1),
            KeyCode::Up if self.focus == PROMPT_FOCUS => self.recall_older(),
            KeyCode::Down if self.focus == PROMPT_FOCUS && self.recall.is_some() => {
                self.recall_newer()
            }
            KeyCode::Left if self.focus == PROMPT_FOCUS => {
                self.cursor = self.cursor.saturating_sub(1)
            }
            KeyCode::Right if self.focus == PROMPT_FOCUS => {
                self.cursor = (self.cursor + 1).min(self.prompt_len());
            }
            KeyCode::Home if self.focus == PROMPT_FOCUS => self.cursor = 0,
            KeyCode::End if self.focus == PROMPT_FOCUS => self.cursor = self.prompt_len(),
            KeyCode::Char(c) if !ctrl && !alt && self.focus == PROMPT_FOCUS => {
                self.reset_recall();
                let at = self.byte_index(self.cursor());
                self.prompt.insert(at, c);
                self.cursor = self.cursor() + 1;
                self.refresh_suggestions();
            }
            KeyCode::Backspace if !alt && self.focus == PROMPT_FOCUS => {
                self.reset_recall();
                let cursor = self.cursor();
                if cursor > 0 {
                    let start = self.byte_index(cursor - 1);
                    self.prompt.remove(start);
                    self.cursor = cursor - 1;
                }
                self.refresh_suggestions();
            }
            _ => {}
        }
    }

    /// Hides a pane; focus moves to Prompt if it was on that pane.
    // Tests-only until #1166 wires hiding from config; the bin build would warn dead_code.
    #[allow(dead_code)]
    pub fn hide_pane(&mut self, id: &'static str) {
        self.visible.retain(|visible| *visible != id);
        if PANES.get(self.focus.0).is_some_and(|pane| pane.id == id) {
            self.focus = PROMPT_FOCUS;
        }
    }

    fn request_job_list(&mut self) {
        let command = Command::ListJobs;
        self.begin_call(&command);
        self.pending = Some(command);
    }

    fn show_job_listing(&mut self, listing: JobListing) {
        for warning in &listing.warnings {
            self.response.push(format!("warning: {warning}"));
        }
        if listing.jobs.is_empty() {
            self.response.push(NO_JOBS_HINT.to_owned());
            return;
        }
        self.selector = Some(SelectorState::new(listing.jobs));
    }

    fn handle_selector_key(&mut self, key: KeyEvent) {
        let Some(state) = self.selector.as_mut() else {
            return;
        };
        if state.confirm_armed() {
            match key.code {
                KeyCode::Char('y' | 'Y') | KeyCode::Enter => self.submit_selection(),
                KeyCode::Char('n' | 'N') | KeyCode::Esc => state.disarm(),
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Char(' ') => state.toggle_at_cursor(),
            KeyCode::Up => state.move_cursor(-1),
            KeyCode::Down => state.move_cursor(1),
            KeyCode::Enter => {
                state.request_confirm();
            }
            KeyCode::Esc => self.selector = None,
            _ => {}
        }
    }

    fn submit_selection(&mut self) {
        let Some(ids) = self.selector.as_mut().and_then(SelectorState::confirm) else {
            return;
        };
        self.selector = None;
        let command = Command::SelectJobs { ids };
        self.begin_call(&command);
        self.pending = Some(command);
    }

    fn handle_floating_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Esc => self.close_floating(),
            KeyCode::Up => self.scroll_floating(-1),
            KeyCode::Down => self.scroll_floating(1),
            KeyCode::PageUp => self.scroll_floating(-FLOATING_PAGE),
            KeyCode::PageDown => self.scroll_floating(FLOATING_PAGE),
            _ => {}
        }
    }

    fn handle_picker_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => {
                self.reset_recall();
                self.close_floating();
            }
            KeyCode::Up => self.move_picker(-1),
            KeyCode::Down => self.move_picker(1),
            KeyCode::Enter => self.load_picker_selection(),
            KeyCode::Backspace => {
                let popped = self
                    .history_picker
                    .as_mut()
                    .is_some_and(|picker| picker.query.pop().is_some());
                if popped {
                    self.refilter_picker();
                }
            }
            // Ctrl/Alt chords (e.g. Ctrl+R inside the picker) must not leak into the query.
            KeyCode::Char(c)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if let Some(picker) = self.history_picker.as_mut() {
                    picker.query.push(c);
                }
                self.refilter_picker();
            }
            _ => {}
        }
    }

    fn refilter_picker(&mut self) {
        let Some(picker) = self.history_picker.as_mut() else {
            return;
        };
        let entries = picker_entries(&*self.prompt_history, &picker.query);
        picker.selected = 0;
        picker.entries = entries.clone();
        if let Some((window, _)) = self.floating.as_mut() {
            window.lines = entries;
            window.scroll = 0;
        }
    }

    fn open_history_picker(&mut self) {
        let entries = picker_entries(&*self.prompt_history, "");
        if entries.is_empty() {
            self.response.push(NO_HISTORY_HINT.to_owned());
            return;
        }
        let window = FloatingWindow {
            title: "History".to_owned(),
            lines: entries.clone(),
            scroll: 0,
        };
        self.floating = Some((window, self.focus));
        self.history_picker = Some(HistoryPicker {
            query: String::new(),
            entries,
            selected: 0,
        });
    }

    fn move_picker(&mut self, step: isize) {
        if let Some(picker) = self.history_picker.as_mut() {
            let last = picker.entries.len().saturating_sub(1);
            picker.selected = picker.selected.saturating_add_signed(step).min(last);
        }
    }

    fn load_picker_selection(&mut self) {
        let entry = self
            .history_picker
            .as_ref()
            .and_then(|picker| picker.entries.get(picker.selected))
            .cloned();
        let Some(entry) = entry else {
            return;
        };
        self.close_floating();
        self.reset_recall();
        self.load_prompt(entry);
        self.suggestions = None;
    }

    fn recall_older(&mut self) {
        let (index, first) = match self.recall {
            Some(index) => (index + 1, false),
            None => {
                let on_newest = self.prompt_history.latest() == Some(self.prompt.as_str());
                (usize::from(on_newest), true)
            }
        };
        let Some(entry) = self.prompt_history.newest(index).map(str::to_owned) else {
            return;
        };
        if first {
            self.recall_draft = std::mem::take(&mut self.prompt);
        }
        self.recall = Some(index);
        self.load_prompt(entry);
    }

    fn recall_newer(&mut self) {
        let Some(index) = self.recall else {
            return;
        };
        if index == 0 {
            self.recall = None;
            let draft = std::mem::take(&mut self.recall_draft);
            self.load_prompt(draft);
        } else if let Some(entry) = self.prompt_history.newest(index - 1).map(str::to_owned) {
            self.recall = Some(index - 1);
            self.load_prompt(entry);
        }
    }

    fn reset_recall(&mut self) {
        self.recall = None;
    }

    fn load_prompt(&mut self, text: String) {
        self.cursor = text.chars().count();
        self.prompt = text;
    }

    fn scroll_floating(&mut self, step: i16) {
        if let Some((window, _)) = self.floating.as_mut() {
            window.scroll = window.scroll.saturating_add_signed(step);
        }
    }

    // Keeps the pane focused before the first open, so a re-open cannot overwrite it.
    pub fn open_floating(&mut self, title: &str, text: &str) {
        let focus = self
            .floating
            .as_ref()
            .map_or(self.focus, |(_, focus)| *focus);
        let window = FloatingWindow {
            title: title.to_owned(),
            lines: text.lines().map(str::to_owned).collect(),
            scroll: 0,
        };
        self.floating = Some((window, focus));
    }

    pub fn close_floating(&mut self) {
        self.history_picker = None;
        if let Some((_, focus)) = self.floating.take() {
            self.focus = focus;
        }
    }

    /// Replaces the tool parameter catalog used for Space hints.
    pub fn set_catalog(&mut self, catalog: ToolCatalog) {
        self.catalog = catalog;
    }

    /// The next positional parameter after a trailing space, else a flag hint for the typed command.
    pub fn param_hint(&self) -> Option<&ParamHint> {
        if self.prompt.ends_with(char::is_whitespace) {
            if let Some((tool, args)) = self.split_command() {
                if let Some(hint) = self.catalog.params(tool).get(args.len()) {
                    return Some(hint);
                }
            }
        }
        self.flag_hint()
    }

    fn flag_hint(&self) -> Option<&ParamHint> {
        let (tool, args) = self.split_command()?;
        let trailing = self.prompt.ends_with(char::is_whitespace);
        let (done, prefix) = match args.split_last() {
            Some((last, rest)) if !trailing && last.starts_with('-') => (rest, *last),
            _ if trailing => (args.as_slice(), ""),
            _ => return None,
        };
        if value_pending(self.catalog.flags(tool), done) {
            return None;
        }
        self.catalog
            .flag_params(tool)
            .iter()
            .find(|hint| hint.name.starts_with(prefix) && !done.contains(&hint.name.as_str()))
    }

    /// Lines for `/<word> --help`: the description, or usage when none is advertised, plus flags.
    fn help_lines(&self, word: &str) -> Vec<String> {
        let Some(tool) = tool_for_word(word) else {
            return Vec::new();
        };
        if !self.catalog.knows(tool) {
            return vec![
                "MCP server not connected".to_owned(),
                format!("usage: /{word}"),
            ];
        }
        let flags = self.catalog.flags(tool);
        let mut lines = Vec::new();
        match self.catalog.description(tool) {
            Some(description) => lines.push(description.to_owned()),
            None => {
                let mut usage = format!("usage: /{word}");
                for flag in flags {
                    if flag.required {
                        usage.push_str(&format!(" {}", flag.flag));
                    } else {
                        usage.push_str(&format!(" [{}]", flag.flag));
                    }
                }
                lines.push(usage);
            }
        }
        lines.extend(flags.iter().map(|flag| {
            let required = if flag.required { ", required" } else { "" };
            format!("{} ({}{required})", flag.flag, flag.kind)
        }));
        lines
    }

    fn split_command(&self) -> Option<(&'static str, Vec<&str>)> {
        let mut words = self
            .prompt
            .trim_start()
            .strip_prefix('/')?
            .split_whitespace();
        let tool = tool_for_word(&words.next()?.to_ascii_lowercase())?;
        Some((tool, words.collect()))
    }

    /// Recomputes the suggestion list from the prompt minus a leading `/`; an empty word or no match hides it.
    pub fn refresh_suggestions(&mut self) {
        let needle = self.prompt.strip_prefix('/').unwrap_or(&self.prompt);
        let matches = self.matcher.rank(needle, &self.candidates);
        self.suggestions = (!needle.is_empty() && !matches.is_empty()).then_some(Suggestions {
            matches,
            selected: 0,
        });
    }

    fn prompt_len(&self) -> usize {
        self.prompt.chars().count()
    }

    fn cursor(&self) -> usize {
        self.cursor.min(self.prompt_len())
    }

    fn byte_index(&self, char_idx: usize) -> usize {
        self.prompt
            .char_indices()
            .nth(char_idx)
            .map_or(self.prompt.len(), |(byte, _)| byte)
    }

    fn move_selection(&mut self, step: isize) {
        if let Some(list) = self.suggestions.as_mut() {
            let last = list.matches.len().saturating_sub(1);
            list.selected = list.selected.saturating_add_signed(step).min(last);
        }
    }

    // Tab fills the prompt but must close the list explicitly: the filled text still matches itself.
    fn accept_suggestion(&mut self) {
        self.reset_recall();
        if let Some(list) = self.suggestions.take() {
            if let Some(m) = list.matches.get(list.selected) {
                let word = &self.candidates[m.index];
                let takes_args =
                    tool_for_word(word).is_some_and(|tool| !self.catalog.params(tool).is_empty());
                self.prompt = format!("/{word}{}", if takes_args { " " } else { "" });
                self.cursor = self.prompt_len();
            }
        }
    }

    fn accept_flag_hint(&mut self) {
        self.reset_recall();
        let Some(flag) = self.flag_hint().map(|hint| hint.name.clone()) else {
            return;
        };
        let head = match self.prompt.split_whitespace().last() {
            Some(last) if !self.prompt.ends_with(char::is_whitespace) => {
                self.prompt.strip_suffix(last).unwrap_or(&self.prompt)
            }
            _ => &self.prompt,
        };
        self.prompt = format!("{head}{flag} ");
        self.cursor = self.prompt_len();
    }

    /// Takes the command queued by Enter so the caller can run it.
    pub fn take_pending(&mut self) -> Option<Command> {
        self.pending.take()
    }

    /// Adds startup notices to the Response pane, one line each, in the given order.
    pub fn push_startup(&mut self, messages: &[String]) {
        for message in messages {
            self.response.extend(message.lines().map(str::to_owned));
        }
    }

    /// Applies a finished call: replaces the waiting marker with its text or error.
    pub fn finish_call(&mut self, outcome: Result<String, String>) {
        let waiting = self
            .response
            .last()
            .is_some_and(|line| line == WAITING_HINT);
        if self.busy && waiting {
            self.response.pop();
        }
        self.busy = false;
        let tool = self.in_flight.take();
        let crawl_all = std::mem::take(&mut self.crawl_all_in_flight);
        let started = self.request_started.take();
        let timed = match (tool, outcome) {
            (Some(tool), Ok(text)) if is_envelope_tool(tool) => {
                self.apply_envelope(tool, &text, crawl_all)
            }
            (Some(tool), Err(e)) if is_envelope_tool(tool) => {
                self.push_error(tool, &e);
                false
            }
            (tool, Ok(text)) => {
                match tool
                    .filter(|tool| *tool == TOOL_LIST_JOBS)
                    .and_then(|_| parse_job_listing(&text))
                {
                    Some(listing) => self.show_job_listing(listing),
                    None => self.response.extend(text.lines().map(str::to_owned)),
                }
                log_outcome(tool, "ok");
                false
            }
            (tool, Err(e)) => {
                self.response.push(format!("error: {e}"));
                log_outcome(tool, "error");
                false
            }
        };
        if let (Some(tool), Some(started), false) = (tool, started, timed) {
            self.response.push(finish_line(tool, started.elapsed()));
        }
        if !self.polling {
            self.crawl_started = None;
        }
    }

    fn apply_envelope(&mut self, tool: &str, text: &str, crawl_all: bool) -> bool {
        match crate::mcp_envelope::parse_envelope(text) {
            Ok(env) => {
                for record in &env.log {
                    // Unknown server levels still reach the file rather than being dropped.
                    let level = record.level.parse().unwrap_or(log::Level::Info);
                    write_record(level, &record.target, &record.message, &[]);
                }
                let mut finished_crawl = None;
                if let Some(job) = job_from_envelope(text).filter(|_| env.ok) {
                    if crawl_all
                        && tool == TOOL_CRAWL_LIST
                        && job.status.as_deref() == Some(RUNNING_STATUS)
                    {
                        self.start_polling(job.job_id);
                        return true;
                    }
                    let stored = self.crawl_job.as_deref() == Some(job.job_id.as_str());
                    let finished = job.status.as_deref().is_some_and(is_finished);
                    if stored && finished {
                        self.polling = false;
                    }
                    if finished && (stored || tool == TOOL_CRAWL_LIST) {
                        finished_crawl = self.crawl_started.take();
                    }
                }
                self.response.extend(envelope_lines(&env, self.show_python));
                if let Some(started) = finished_crawl {
                    self.response
                        .push(finish_line(TOOL_CRAWL_LIST, started.elapsed()));
                    return true;
                }
                false
            }
            Err(e) => {
                self.push_error(tool, &e);
                false
            }
        }
    }

    fn push_error(&mut self, tool: &str, message: &str) {
        self.crawl_started = None;
        self.response.push(format!("error: {message}"));
        write_record(log::Level::Error, "mcp", tool, &[("outcome", "error")]);
    }

    /// Returns the next poll for the stored job when it is due and none is in flight.
    pub fn due_poll(&mut self, now: Instant) -> Option<Command> {
        if !self.polling || self.awaiting_poll || self.next_poll.is_none_or(|at| at > now) {
            return None;
        }
        let job = self.crawl_job.clone()?;
        self.awaiting_poll = true;
        Some(Command::CrawlListStatus { job: Some(job) })
    }

    /// Applies one status poll; a finished job prints its summary and stops polling.
    pub fn finish_poll(&mut self, outcome: Result<String, String>) {
        // The waiting marker stays last so a poll reply cannot strand it mid-pane.
        let marker = self.busy
            && self
                .response
                .last()
                .is_some_and(|line| line == WAITING_HINT);
        if marker {
            self.response.pop();
        }
        self.apply_poll(outcome);
        if marker {
            self.response.push(WAITING_HINT.to_owned());
        }
    }

    fn apply_poll(&mut self, outcome: Result<String, String>) {
        self.awaiting_poll = false;
        if !self.polling {
            return;
        }
        let text = match outcome {
            Ok(text) => text,
            Err(e) => return self.fail_poll(&e),
        };
        let job = match (
            crate::mcp_envelope::parse_envelope(&text),
            job_from_envelope(&text),
        ) {
            (Ok(env), Some(job)) if env.ok => job,
            (Ok(env), _) if !env.ok => return self.fail_poll(&envelope_error_text(&env)),
            (Err(e), _) => return self.fail_poll(&e),
            (Ok(_), _) => return self.fail_poll("job envelope missing job_id"),
        };
        match job.status.as_deref() {
            Some(RUNNING_STATUS) => {
                self.show_progress(&job);
                self.next_poll = Some(Instant::now() + POLL_INTERVAL);
            }
            Some(status) if is_finished(status) => {
                self.polling = false;
                let _ = self.apply_envelope(TOOL_CRAWL_LIST_STATUS, &text, false);
            }
            _ => self.fail_poll("unexpected job status"),
        }
    }

    fn show_progress(&mut self, job: &JobResult) {
        let (done, companies, jobs, failed) = job.counts.as_ref().map_or((0, 0, 0, 0), |c| {
            (
                c.done.unwrap_or(0),
                c.companies.unwrap_or(0),
                c.jobs.unwrap_or(0),
                c.failed.unwrap_or(0),
            )
        });
        let line = format!("crawl {done}/{companies} companies, {jobs} jobs, {failed} failed");
        self.response.set_progress(line);
    }

    fn fail_poll(&mut self, message: &str) {
        self.polling = false;
        self.crawl_started = None;
        self.push_error(TOOL_CRAWL_LIST_STATUS, message);
    }

    fn start_polling(&mut self, job_id: String) {
        self.response.push(format!("crawl started (job {job_id})"));
        self.crawl_job = Some(job_id);
        self.response.clear_progress();
        self.crawl_started.get_or_insert_with(Instant::now);
        self.polling = true;
        self.next_poll = Some(Instant::now() + POLL_INTERVAL);
    }

    fn check_command(&self, command: Command) -> Result<Command, String> {
        match command {
            Command::CrawlList { args }
                if self.polling && !args.iter().any(|arg| arg.as_str() == "--company") =>
            {
                let job = self.crawl_job.as_deref().unwrap_or_default();
                Err(format!("crawl already running (job {job})"))
            }
            Command::CrawlListStatus { job } => Ok(Command::CrawlListStatus {
                job: Some(self.resolve_job(job, "crawl_list_status")?),
            }),
            Command::CrawlListCancel { job } => Ok(Command::CrawlListCancel {
                job: Some(self.resolve_job(job, "crawl_list_cancel")?),
            }),
            other => Ok(other),
        }
    }

    fn resolve_job(&self, job: Option<String>, word: &str) -> Result<String, String> {
        job.or_else(|| self.crawl_job.clone())
            .ok_or_else(|| format!("usage: /{word} [job_id] (no crawl job stored)"))
    }

    fn submit(&mut self) {
        self.reset_recall();
        let line = std::mem::take(&mut self.prompt);
        self.cursor = 0;
        self.suggestions = None;
        self.response.push(format!("> {line}"));
        self.save_prompt(&line);
        if let Some(word) = help_word(&line) {
            let lines = self.help_lines(word);
            self.response.extend(lines);
            return;
        }
        let command = match self.check_command(parse_command(&line)) {
            Ok(command) => command,
            Err(reply) => {
                self.response.push(reply);
                return;
            }
        };
        if command == Command::Usage {
            self.response.push(non_command_reply(&line).to_owned());
        } else {
            self.record_submission(&line);
            self.begin_call(&command);
        }
        self.pending = Some(command);
    }

    fn begin_call(&mut self, command: &Command) {
        self.response.push(WAITING_HINT.to_owned());
        self.busy = true;
        self.in_flight = tool_name(command);
        self.crawl_all_in_flight = is_crawl_all(command);
        self.request_started = Some(Instant::now());
        if matches!(command, Command::CrawlList { .. }) && !self.polling {
            self.crawl_started = Some(Instant::now());
        }
    }

    fn rebuild_candidates(&mut self) {
        let mut candidates: Vec<String> = COMMAND_WORDS
            .iter()
            .map(|word| (*word).to_owned())
            .chain(self.history.iter().cloned())
            .collect();
        // Stable sort keeps fixed words ahead of history on equal counts.
        candidates.sort_by_key(|candidate| std::cmp::Reverse(self.submit_count(candidate)));
        self.candidates = candidates;
    }

    fn save_prompt(&mut self, line: &str) {
        if let Err(e) = self.prompt_history.add(line) {
            if !self.prompt_history_warned {
                self.prompt_history_warned = true;
                self.response
                    .push(format!("warning: could not save prompt history: {e}"));
            }
        }
    }

    fn record_submission(&mut self, line: &str) {
        let Some(key) = line.trim().strip_prefix('/') else {
            return;
        };
        let key = key.to_owned();
        *self.submit_counts.entry(key.clone()).or_insert(0) += 1;
        let is_known = COMMAND_WORDS.contains(&key.as_str()) || self.history.contains(&key);
        if !is_known {
            self.history.push(key);
            if self.history.len() > HISTORY_CAP {
                let evicted = self.history.remove(0);
                self.submit_counts.remove(&evicted);
            }
        }
        self.rebuild_candidates();
    }

    fn submit_count(&self, key: &str) -> u32 {
        self.submit_counts.get(key).copied().unwrap_or(0)
    }
}

/// The command word of a `/<cmd> --help` or `/<cmd> -h` line.
fn help_word(line: &str) -> Option<&'static str> {
    let mut parts = line.trim().strip_prefix('/')?.split_whitespace();
    let word = parts.next()?;
    let flag = parts.next()?;
    if parts.next().is_some() || !matches!(flag, "--help" | "-h") {
        return None;
    }
    COMMAND_WORDS
        .iter()
        .copied()
        .find(|known| known.eq_ignore_ascii_case(word))
}

fn value_pending(flags: &[FlagHint], tokens: &[&str]) -> bool {
    let mut pending = false;
    for token in tokens {
        if pending {
            pending = false;
        } else if let Some(flag) = flags.iter().find(|flag| flag.flag == *token) {
            pending = flag.kind != "bool";
        }
    }
    pending
}

fn tool_name(command: &Command) -> Option<&'static str> {
    match command {
        Command::Usage => None,
        Command::Stats => Some(TOOL_STATS),
        Command::ListJobs => Some(TOOL_LIST_JOBS),
        Command::SelectJobs { .. } => Some(TOOL_SELECT_JOBS),
        Command::Query { .. } => Some(TOOL_QUERY),
        Command::CrawlList { .. } => Some(TOOL_CRAWL_LIST),
        Command::CrawlListStatus { .. } => Some(TOOL_CRAWL_LIST_STATUS),
        Command::CrawlListCancel { .. } => Some(TOOL_CRAWL_LIST_CANCEL),
        Command::CrawlDetails { .. } => Some(TOOL_CRAWL_DETAILS),
        Command::BatchProcessor { .. } => Some(TOOL_BATCH_PROCESSOR),
    }
}

fn tool_for_word(word: &str) -> Option<&'static str> {
    match word {
        "stats" => Some(TOOL_STATS),
        "query" => Some(TOOL_QUERY),
        "jobs" => Some(TOOL_LIST_JOBS),
        "select" => Some(TOOL_SELECT_JOBS),
        "crawl_list" => Some(TOOL_CRAWL_LIST),
        "crawl_list_status" => Some(TOOL_CRAWL_LIST_STATUS),
        "crawl_list_cancel" => Some(TOOL_CRAWL_LIST_CANCEL),
        "crawl_details" => Some(TOOL_CRAWL_DETAILS),
        "batch_processor" => Some(TOOL_BATCH_PROCESSOR),
        _ => None,
    }
}

fn is_envelope_tool(tool: &str) -> bool {
    matches!(
        tool,
        TOOL_CRAWL_LIST
            | TOOL_CRAWL_DETAILS
            | TOOL_BATCH_PROCESSOR
            | TOOL_CRAWL_LIST_STATUS
            | TOOL_CRAWL_LIST_CANCEL
    )
}

fn is_crawl_all(command: &Command) -> bool {
    matches!(command, Command::CrawlList { args } if !args.iter().any(|arg| arg == "--company"))
}

fn is_finished(status: &str) -> bool {
    matches!(status, "done" | "cancelled" | "failed")
}

fn format_elapsed(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    format!("{}m {}s", secs / 60, secs % 60)
}

fn finish_line(tool: &str, elapsed: Duration) -> String {
    let done = chrono::Local::now().format("%I:%M:%S %p");
    format!("{tool} for {} · done {done}", format_elapsed(elapsed))
}

fn job_from_envelope(text: &str) -> Option<JobResult> {
    let value: Value = serde_json::from_str(text).ok()?;
    parse_job_result(value.get("result")?)
}

fn envelope_error_text(env: &Envelope) -> String {
    let error = env.error.as_ref();
    let code = error.and_then(|e| e.code.as_deref()).unwrap_or("error");
    let message = error
        .and_then(|e| e.message.as_deref())
        .unwrap_or("(no message)");
    format!("[{code}] {message}")
}

fn log_outcome(tool: Option<&str>, outcome: &str) {
    if let Some(tool) = tool {
        write_record(log::Level::Info, "mcp", tool, &[("outcome", outcome)]);
    }
}

fn leaf_ids(cells: &[Cell], out: &mut Vec<&'static str>) {
    for cell in cells {
        match &cell.node {
            Node::Pane(id) => out.push(id),
            Node::Group(children) => leaf_ids(children, out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::{JsonlHistory, MemoryHistory};
    use serde_json::json;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    fn alt(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)
    }

    #[test]
    fn alt_1_2_3_switch_focus_to_prompt_response_sessions() {
        let mut app = App::default();
        assert_eq!(app.focus, Focus(0));
        app.handle_key(alt('2'));
        assert_eq!(app.focus, Focus(1));
        app.handle_key(alt('3'));
        assert_eq!(app.focus, Focus(2));
        app.handle_key(alt('1'));
        assert_eq!(app.focus, Focus(0));
    }

    #[test]
    fn out_of_range_digit_is_ignored() {
        let mut app = App {
            focus: Focus(1),
            ..App::default()
        };
        app.handle_key(alt('0'));
        app.handle_key(alt('4'));
        app.handle_key(alt('9'));
        assert_eq!(app.focus, Focus(1));
        assert_eq!(app.prompt, "");
        assert!(!app.should_quit);
    }

    #[test]
    fn tab_no_longer_changes_focus() {
        let mut app = App::default();
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.focus, Focus(0));
        app.handle_key(alt('2'));
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.focus, Focus(1));
    }

    fn app_with_keys(body: &str) -> App {
        let keys: KeysConfig = toml::from_str::<crate::config::Config>(body)
            .expect("valid keys")
            .keys;
        App::default().with_focus_keys(&keys)
    }

    #[test]
    fn configured_focus_chord_replaces_its_alt_digit_default() {
        let mut app = app_with_keys("[keys]\nfocus_response = \"alt+r\"\n");
        app.handle_key(alt('r'));
        assert_eq!(app.focus, Focus(1));
        app.handle_key(alt('1'));
        app.handle_key(alt('2'));
        assert_eq!(app.focus, Focus(0));
        app.handle_key(alt('3'));
        assert_eq!(app.focus, Focus(2));
    }

    #[test]
    fn hidden_pane_focus_chord_is_ignored_without_typing() {
        let mut app = App::default().with_layout(two_pane_layout());
        app.focus_keys = focus_table(&KeysConfig {
            focus_sessions: Chord::parse("shift+s").unwrap(),
            ..KeysConfig::default()
        });
        app.handle_key(KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT));
        assert_eq!(app.focus, Focus(0));
        assert_eq!(app.prompt, "");
    }

    #[test]
    fn help_text_lists_configured_focus_chords() {
        let mut app = app_with_keys("[keys]\nfocus_response = \"alt+r\"\n");
        app.handle_key(alt('h'));
        let (window, _) = app.floating.as_ref().expect("help open");
        assert!(window
            .lines
            .join("\n")
            .contains("Alt+1/Alt+r/Alt+3 focus prompt/response/sessions"));
    }

    #[test]
    fn typed_chars_and_backspace_edit_prompt_when_focused() {
        let mut app = App::default();
        for c in "hi".chars() {
            app.handle_key(press(KeyCode::Char(c)));
        }
        assert_eq!(app.prompt, "hi");
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "h");
        app.handle_key(press(KeyCode::Backspace));
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "");
    }

    #[test]
    fn chars_and_backspace_leave_prompt_when_another_pane_focused() {
        let mut app = prompt_with_cursor("abc", 3);
        app.handle_key(alt('2'));
        app.handle_key(press(KeyCode::Char('x')));
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "abc");
        assert_eq!(app.cursor, 3);
        assert_eq!(app.focus, Focus(1));
        assert!(!app.should_quit);
    }

    #[test]
    fn alt_digit_and_alt_q_still_work_after_unfocused_typing() {
        let mut app = prompt_with_cursor("abc", 3);
        app.handle_key(alt('2'));
        app.handle_key(press(KeyCode::Char('x')));
        app.handle_key(alt('3'));
        assert_eq!(app.focus, Focus(2));
        app.handle_key(alt('1'));
        assert_eq!(app.focus, PROMPT_FOCUS);
        app.handle_key(alt('q'));
        assert!(app.should_quit);
    }

    fn prompt_with_cursor(prompt: &str, cursor: usize) -> App {
        App {
            prompt: prompt.to_owned(),
            cursor,
            ..App::default()
        }
    }

    #[test]
    fn typed_char_inserts_at_cursor_mid_string() {
        let mut app = prompt_with_cursor("ac", 1);
        app.handle_key(press(KeyCode::Char('b')));
        assert_eq!(app.prompt, "abc");
        assert_eq!(app.cursor, 2);
    }

    #[test]
    fn backspace_deletes_char_before_cursor_mid_string() {
        let mut app = prompt_with_cursor("abc", 2);
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "ac");
        assert_eq!(app.cursor, 1);
    }

    #[test]
    fn backspace_at_cursor_zero_changes_nothing() {
        let mut app = prompt_with_cursor("abc", 0);
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "abc");
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn left_and_right_move_one_char_and_clamp() {
        let mut app = prompt_with_cursor("ab", 1);
        app.handle_key(press(KeyCode::Left));
        app.handle_key(press(KeyCode::Left));
        app.handle_key(press(KeyCode::Left));
        assert_eq!(app.cursor, 0);
        app.handle_key(press(KeyCode::Right));
        assert_eq!(app.cursor, 1);
        for _ in 0..5 {
            app.handle_key(press(KeyCode::Right));
        }
        assert_eq!(app.cursor, 2);
    }

    #[test]
    fn home_and_end_jump_to_bounds() {
        let mut app = prompt_with_cursor("abc", 1);
        app.handle_key(press(KeyCode::Home));
        assert_eq!(app.cursor, 0);
        app.handle_key(press(KeyCode::End));
        assert_eq!(app.cursor, 3);
    }

    #[test]
    fn cursor_keys_ignored_when_prompt_unfocused() {
        let mut app = prompt_with_cursor("abc", 1);
        app.focus = Focus(1);
        app.handle_key(press(KeyCode::Left));
        app.handle_key(press(KeyCode::Home));
        app.handle_key(press(KeyCode::End));
        app.handle_key(press(KeyCode::Right));
        assert_eq!(app.cursor, 1);
    }

    #[test]
    fn multibyte_char_cursor_edits_without_panic() {
        let mut app = prompt_with_cursor("aéb", 0);
        app.handle_key(press(KeyCode::Right));
        app.handle_key(press(KeyCode::Right));
        assert_eq!(app.cursor, 2);
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "ab");
        assert_eq!(app.cursor, 1);
        app.handle_key(press(KeyCode::Char('ü')));
        assert_eq!(app.prompt, "aüb");
        assert_eq!(app.cursor, 2);
    }

    #[test]
    fn tab_accept_moves_cursor_to_end_of_new_prompt() {
        let mut app = prompt_with_cursor("/qu", 1);
        app.refresh_suggestions();
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/query");
        assert_eq!(app.cursor, 6);
    }

    #[test]
    fn submit_resets_cursor_to_zero() {
        let mut app = prompt_with_cursor("stats", 3);
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "");
        assert_eq!(app.cursor, 0);
    }

    #[test]
    fn q_is_typed_into_prompt_and_does_not_quit() {
        let mut app = App::default();
        app.handle_key(press(KeyCode::Char('q')));
        assert_eq!(app.prompt, "q");
        assert!(!app.should_quit);
    }

    #[test]
    fn plain_q_leaves_prompt_with_response_focus() {
        let mut app = App::default();
        app.handle_key(alt('2'));
        app.handle_key(press(KeyCode::Char('q')));
        assert_eq!(app.prompt, "");
        assert_eq!(app.focus, Focus(1));
        assert!(!app.should_quit);
    }

    #[test]
    fn alt_other_letter_changes_nothing() {
        let mut app = App::default();
        app.handle_key(alt('a'));
        assert_eq!(app.prompt, "");
        assert_eq!(app.focus, Focus(0));
        assert!(!app.should_quit);

        app.handle_key(alt('3'));
        app.handle_key(alt('a'));
        assert_eq!(app.prompt, "");
        assert_eq!(app.focus, Focus(2));
        assert!(!app.should_quit);
    }

    #[test]
    fn alt_backspace_in_prompt_changes_nothing() {
        let mut app = App {
            prompt: "abc".to_string(),
            ..App::default()
        };
        app.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::ALT));
        assert_eq!(app.prompt, "abc");
        assert_eq!(app.focus, PROMPT_FOCUS);
        assert!(!app.should_quit);
    }

    #[test]
    fn alt_q_quits() {
        let mut app = App::default();
        app.handle_key(alt('q'));
        assert!(app.should_quit);
        assert_eq!(app.prompt, "");

        let mut unfocused = App::default();
        unfocused.handle_key(alt('2'));
        unfocused.handle_key(alt('q'));
        assert!(unfocused.should_quit);
    }

    #[test]
    fn ctrl_c_quits_even_when_prompt_focused() {
        let mut app = App::default();
        app.handle_key(ctrl('c'));
        assert!(app.should_quit);
    }

    #[test]
    fn ctrl_chars_do_not_edit_prompt() {
        let mut app = App::default();
        app.handle_key(ctrl('x'));
        assert_eq!(app.prompt, "");
        assert!(!app.should_quit);
    }

    fn type_line(app: &mut App, line: &str) {
        for c in line.chars() {
            app.handle_key(press(KeyCode::Char(c)));
        }
    }

    #[test]
    fn parse_stats_is_case_insensitive_and_trimmed() {
        assert_eq!(parse_command("/stats"), Command::Stats);
        assert_eq!(parse_command("  /STATS  "), Command::Stats);
        assert_eq!(parse_command("/Stats"), Command::Stats);
    }

    #[test]
    fn parse_query_defaults_min_score_to_zero() {
        assert_eq!(
            parse_command("/query python"),
            Command::Query {
                keyword: "python".to_owned(),
                min_score: 0
            }
        );
    }

    #[test]
    fn parse_query_reads_min_score() {
        assert_eq!(
            parse_command("/QUERY  rust   75 "),
            Command::Query {
                keyword: "rust".to_owned(),
                min_score: 75
            }
        );
    }

    #[test]
    fn parse_query_rejects_bad_arguments() {
        assert_eq!(parse_command("/query"), Command::Usage);
        assert_eq!(parse_command("/query python abc"), Command::Usage);
        assert_eq!(parse_command("/query python -5"), Command::Usage);
        assert_eq!(parse_command("/query python 5 extra"), Command::Usage);
    }

    #[test]
    fn parse_crawl_commands_carry_prompt_args() {
        assert_eq!(
            parse_command("/crawl_list --company CarbonRobotics"),
            Command::CrawlList {
                args: vec!["--company".to_owned(), "CarbonRobotics".to_owned()]
            }
        );
        assert_eq!(
            parse_command("/crawl_details --input data/work/a.json --max-jobs 5"),
            Command::CrawlDetails {
                args: vec![
                    "--input".to_owned(),
                    "data/work/a.json".to_owned(),
                    "--max-jobs".to_owned(),
                    "5".to_owned(),
                ]
            }
        );
        assert_eq!(
            parse_command("/BATCH_PROCESSOR --input-path x.json"),
            Command::BatchProcessor {
                args: vec!["--input-path".to_owned(), "x.json".to_owned()]
            }
        );
    }

    #[test]
    fn parse_jobs_and_select_commands() {
        assert_eq!(parse_command("/jobs"), Command::ListJobs);
        assert_eq!(parse_command("  /JOBS  "), Command::ListJobs);
        assert_eq!(parse_command("/jobs all"), Command::Usage);
        assert_eq!(
            parse_command("/select job-1 job-2"),
            Command::SelectJobs {
                ids: vec!["job-1".to_owned(), "job-2".to_owned()]
            }
        );
        assert_eq!(parse_command("/select"), Command::Usage);
    }

    #[test]
    fn jobs_and_select_are_command_words_mapped_to_tools() {
        assert!(COMMAND_WORDS.contains(&"jobs"));
        assert!(COMMAND_WORDS.contains(&"select"));
        assert_eq!(tool_for_word("jobs"), Some(TOOL_LIST_JOBS));
        assert_eq!(tool_for_word("select"), Some(TOOL_SELECT_JOBS));
        assert_eq!(tool_name(&Command::ListJobs), Some(TOOL_LIST_JOBS));
        assert_eq!(
            tool_name(&Command::SelectJobs { ids: vec![] }),
            Some(TOOL_SELECT_JOBS)
        );
    }

    #[test]
    fn parse_line_without_slash_is_usage() {
        assert_eq!(parse_command("stats"), Command::Usage);
        assert_eq!(parse_command("query python"), Command::Usage);
        assert_eq!(parse_command("crawl_list --company X"), Command::Usage);
    }

    #[test]
    fn parse_unknown_and_empty_input_is_usage() {
        assert_eq!(parse_command(""), Command::Usage);
        assert_eq!(parse_command("   "), Command::Usage);
        assert_eq!(parse_command("/"), Command::Usage);
        assert_eq!(parse_command("/stats now"), Command::Usage);
        assert_eq!(parse_command("/assess cv.json"), Command::Usage);
    }

    #[test]
    fn unknown_word_is_reported_only_after_slash() {
        assert_eq!(unknown_word("/bogus x"), Some("bogus".to_owned()));
        assert_eq!(unknown_word("/STATS"), None);
        assert_eq!(unknown_word("bogus"), None);
        assert_eq!(unknown_word("/"), None);
        assert_eq!(unknown_word("/stats now"), None);
    }

    #[test]
    fn enter_in_prompt_queues_command_and_clears_prompt() {
        let mut app = App::default();
        type_line(&mut app, "/stats");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "");
        assert_eq!(
            app.response,
            vec!["> /stats".to_owned(), WAITING_HINT.to_owned()]
        );
        assert_eq!(app.take_pending(), Some(Command::Stats));
        assert_eq!(app.take_pending(), None);
    }

    #[test]
    fn enter_while_busy_does_not_queue_second_command() {
        let mut app = App::default();
        type_line(&mut app, "/stats");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.take_pending(), Some(Command::Stats));

        type_line(&mut app, "/query python");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.take_pending(), None);
        assert_eq!(app.prompt, "/query python");
        assert_eq!(
            app.response,
            vec!["> /stats".to_owned(), WAITING_HINT.to_owned()]
        );
    }

    #[test]
    fn finish_call_replaces_marker_appends_lines_and_clears_busy() {
        let mut app = App::default();
        type_line(&mut app, "/stats");
        app.handle_key(press(KeyCode::Enter));
        app.finish_call(Ok("jobs: 3\navg: 80".to_owned()));
        assert!(!app.busy);
        assert_eq!(
            without_elapsed(&app.response),
            vec![
                "> /stats".to_owned(),
                "jobs: 3".to_owned(),
                "avg: 80".to_owned()
            ]
        );
    }

    #[test]
    fn second_prompt_result_is_appended_after_first() {
        let mut app = App::default();
        start_call(&mut app, "/stats");
        assert_eq!(app.take_pending(), Some(Command::Stats));
        app.finish_call(Ok("jobs: 3".to_owned()));

        start_call(&mut app, "/query python");
        assert_eq!(
            app.take_pending(),
            Some(Command::Query {
                keyword: "python".to_owned(),
                min_score: 0,
            })
        );
        app.finish_call(Ok("python: 2 matches".to_owned()));
        assert!(!app.busy);
        assert_eq!(
            app.response
                .iter()
                .filter(|line| !line.contains(" · done "))
                .cloned()
                .collect::<Vec<_>>(),
            vec![
                "> /stats".to_owned(),
                "jobs: 3".to_owned(),
                "> /query python".to_owned(),
                "python: 2 matches".to_owned(),
            ]
        );
    }

    #[test]
    fn finish_call_error_replaces_marker_and_accepts_next_enter() {
        let mut app = App::default();
        type_line(&mut app, "/stats");
        app.handle_key(press(KeyCode::Enter));
        app.finish_call(Err("boom".to_owned()));
        assert_eq!(
            without_elapsed(&app.response),
            vec!["> /stats".to_owned(), "error: boom".to_owned()]
        );

        type_line(&mut app, "/stats");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.take_pending(), Some(Command::Stats));
    }

    fn without_elapsed(response: &[String]) -> Vec<String> {
        let mut lines = response.to_vec();
        if lines.last().is_some_and(|line| line.contains(" · done ")) {
            lines.pop();
        }
        lines
    }

    fn assert_elapsed_line(line: &str, prefix: &str) {
        let clock = line
            .strip_prefix(prefix)
            .unwrap_or_else(|| panic!("expected prefix {prefix:?}, got {line:?}"));
        assert!(is_clock_12h(clock), "bad clock: {clock}");
    }

    #[test]
    fn stats_reply_appends_elapsed_line() {
        let mut app = App::default();
        start_call(&mut app, "/stats");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok("ok".to_owned()));
        let last = app.response.last().expect("elapsed line");
        assert_elapsed_line(last, &format!("{TOOL_STATS} for 0m 0s · done "));
        assert!(app.request_started.is_none());
    }

    #[test]
    fn query_error_reply_appends_elapsed_line_after_error() {
        let mut app = App::default();
        start_call(&mut app, "/query python");
        assert!(app.take_pending().is_some());
        app.finish_call(Err("boom".to_owned()));
        let lines = app.response.len();
        assert_eq!(app.response[lines - 2], "error: boom");
        assert_elapsed_line(
            &app.response[lines - 1],
            &format!("{TOOL_QUERY} for 0m 0s · done "),
        );
    }

    #[test]
    fn usage_reply_has_no_elapsed_line() {
        let mut app = App::default();
        start_call(&mut app, "/stats now");
        assert!(app.request_started.is_none());
        assert!(!app.response.iter().any(|line| line.contains(" · done ")));
    }

    #[test]
    fn crawl_all_running_reply_has_no_elapsed_line() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok(running_envelope(1)));
        assert!(app.polling);
        assert!(!app.response.iter().any(|line| line.contains(" · done ")));
    }

    fn start_call(app: &mut App, line: &str) {
        type_line(app, line);
        app.handle_key(press(KeyCode::Enter));
    }

    fn envelope_error(code: &str, message: &str) -> String {
        format!(
            r#"{{"schema_version": 1, "ok": false, "result": null,
                "error": {{"code": "{code}", "message": "{message}"}}, "log": []}}"#
        )
    }

    #[test]
    fn running_crawl_call_sets_busy_and_in_flight_and_ignores_second_line() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list");
        assert!(app.busy);
        assert_eq!(app.in_flight, Some("crawl_list"));
        assert_eq!(
            app.take_pending(),
            Some(Command::CrawlList { args: vec![] })
        );

        start_call(&mut app, "/stats");
        assert_eq!(app.take_pending(), None);
        assert_eq!(app.prompt, "/stats");
        assert_eq!(app.in_flight, Some("crawl_list"));
        assert_eq!(app.response.last().map(String::as_str), Some(WAITING_HINT));
    }

    fn assert_error_code_shows_and_recovers(code: &str) {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok(envelope_error(code, "boom")));
        assert_eq!(
            without_elapsed(&app.response),
            vec!["> /crawl_list".to_owned(), format!("error [{code}]: boom"),]
        );
        assert!(!app.busy);

        start_call(&mut app, "/stats");
        assert_eq!(app.take_pending(), Some(Command::Stats));
    }

    #[test]
    fn envelope_error_bad_arguments_shows_line_and_recovers() {
        assert_error_code_shows_and_recovers("bad_arguments");
    }

    #[test]
    fn envelope_error_command_failed_shows_line_and_recovers() {
        assert_error_code_shows_and_recovers("command_failed");
    }

    #[test]
    fn envelope_error_internal_shows_line_and_recovers() {
        assert_error_code_shows_and_recovers("internal");
    }

    #[test]
    fn malformed_envelope_shows_error_and_clears_busy() {
        let mut app = App::default();
        start_call(&mut app, "/batch_processor");
        app.finish_call(Ok("not json".to_owned()));
        assert!(!app.busy);
        assert_eq!(app.in_flight, None);
        let lines = without_elapsed(&app.response);
        let last = lines.last().expect("error line");
        assert!(last.starts_with("error: invalid envelope JSON"), "{last}");
    }

    #[test]
    fn stats_ok_pane_text_is_unchanged_and_clears_in_flight() {
        let mut app = App::default();
        start_call(&mut app, "/stats");
        assert_eq!(app.in_flight, Some("get_stats"));
        app.finish_call(Ok("jobs: 3\navg: 80".to_owned()));
        assert!(!app.busy);
        assert_eq!(app.in_flight, None);
        assert_eq!(
            without_elapsed(&app.response),
            vec![
                "> /stats".to_owned(),
                "jobs: 3".to_owned(),
                "avg: 80".to_owned()
            ]
        );
    }

    #[test]
    fn envelope_python_log_lines_show_only_with_show_python() {
        let text = r#"{"schema_version": 1, "ok": true,
            "result": {"summary": "done", "output_path": null}, "error": null,
            "log": [{"level": "TRACE", "target": "mcp::python",
                     "message": "solve step", "fields": null}]}"#;

        let mut hidden = App::default();
        start_call(&mut hidden, "/crawl_details");
        hidden.finish_call(Ok(text.to_owned()));
        assert_eq!(
            without_elapsed(&hidden.response),
            vec!["> /crawl_details", "done"]
        );

        let mut shown = App::default().with_show_python(true);
        start_call(&mut shown, "/crawl_details");
        shown.finish_call(Ok(text.to_owned()));
        assert_eq!(
            without_elapsed(&shown.response),
            vec!["> /crawl_details", "done", "[TRACE] solve step"]
        );
    }

    #[test]
    fn enter_with_bare_word_shows_usage_hint() {
        let mut app = App::default();
        type_line(&mut app, "bogus");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(
            app.response,
            vec!["> bogus".to_owned(), USAGE_HINT.to_owned()]
        );
        assert_eq!(app.take_pending(), Some(Command::Usage));
    }

    #[test]
    fn enter_with_unknown_slash_word_shows_error_listing_commands() {
        let mut app = App::default();
        type_line(&mut app, "/bogus");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(
            app.response,
            vec!["> /bogus".to_owned(), UNKNOWN_HINT.to_owned()]
        );
        assert!(UNKNOWN_HINT.contains("/stats"));
        assert!(UNKNOWN_HINT.contains("/batch_processor"));
        assert!(UNKNOWN_HINT.contains("/jobs"));
        assert!(UNKNOWN_HINT.contains("/select <job_id>"));
        assert_eq!(app.take_pending(), Some(Command::Usage));
        assert!(!app.busy);
    }

    #[test]
    fn enter_outside_prompt_is_ignored() {
        let mut app = App {
            prompt: "stats".to_owned(),
            ..App::default()
        };
        app.handle_key(alt('2'));
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "stats");
        assert!(app.response.is_empty());
        assert_eq!(app.take_pending(), None);
    }

    #[test]
    fn push_startup_appends_each_message_in_order() {
        let mut app = App::default();
        app.push_startup(&["first".to_owned(), "second\nsplit".to_owned()]);
        assert_eq!(
            app.response,
            vec!["first".to_owned(), "second".to_owned(), "split".to_owned()]
        );
    }

    #[test]
    fn key_release_events_are_ignored() {
        let mut app = App::default();
        let release = KeyEvent::new_with_kind(
            KeyCode::Char('a'),
            KeyModifiers::NONE,
            KeyEventKind::Release,
        );
        app.handle_key(release);
        assert_eq!(app.prompt, "");
    }

    fn selected(app: &App) -> Option<usize> {
        app.suggestions.as_ref().map(|s| s.selected)
    }

    #[test]
    fn typing_qu_opens_list_with_query_first() {
        let mut app = App::default();
        type_line(&mut app, "qu");
        let list = app.suggestions.as_ref().expect("list open");
        assert_eq!(list.matches[0].index, 1);
        assert_eq!(list.selected, 0);
    }

    #[test]
    fn zz_yields_no_list() {
        let mut app = App::default();
        type_line(&mut app, "zz");
        assert!(app.suggestions.is_none());
    }

    #[cfg(feature = "matcher-nucleo")]
    #[test]
    fn default_app_ranks_suggestions_with_nucleo_fuzzy() {
        let mut app = App::default();
        type_line(&mut app, "qy");
        let list = app.suggestions.as_ref().expect("fuzzy hit");
        assert_eq!(list.matches[0].index, 1);
    }

    #[cfg(not(feature = "matcher-nucleo"))]
    #[test]
    fn default_app_rejects_fuzzy_only_prompt_without_nucleo() {
        let mut app = App::default();
        type_line(&mut app, "qy");
        assert!(app.suggestions.is_none());
    }

    fn submit_line(app: &mut App, line: &str) {
        type_line(app, line);
        app.handle_key(press(KeyCode::Enter));
        app.busy = false;
        app.take_pending();
    }

    fn position(app: &App, word: &str) -> usize {
        app.candidates
            .iter()
            .position(|candidate| candidate == word)
            .expect("candidate present")
    }

    #[test]
    fn frequently_submitted_word_ranks_before_equal_match() {
        let mut app = App::default();
        submit_line(&mut app, "/crawl_list");
        submit_line(&mut app, "/crawl_details");
        submit_line(&mut app, "/crawl_details");
        type_line(&mut app, "/cr");
        let list = app.suggestions.as_ref().expect("fuzzy hit");
        assert_eq!(app.candidates[list.matches[0].index], "crawl_details");
    }

    #[test]
    fn most_submitted_fixed_word_ranks_before_earlier_fixed_word() {
        let mut app = App::default();
        submit_line(&mut app, "/crawl_list");
        submit_line(&mut app, "/crawl_list");
        assert!(position(&app, "crawl_list") < position(&app, "stats"));
    }

    #[test]
    fn novel_command_appears_in_suggestions_after_submit() {
        let mut app = App::default();
        submit_line(&mut app, "/query python");
        type_line(&mut app, "/query py");
        let list = app.suggestions.as_ref().expect("novel hit");
        let words: Vec<&str> = list
            .matches
            .iter()
            .map(|m| app.candidates[m.index].as_str())
            .collect();
        assert!(words.contains(&"query python"), "{words:?}");
    }

    fn scratch_history_path(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ats-tui-app-history-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch dir");
        dir.join("ats-tui.history")
    }

    #[test]
    fn submitted_lines_are_persisted_trimmed_and_blank_skipped() {
        let path = scratch_history_path("persist");
        let (history, _) = JsonlHistory::load(&path);
        let mut app = App::default().with_prompt_history(Box::new(history));
        submit_line(&mut app, "  /query python  ");
        submit_line(&mut app, "   ");
        submit_line(&mut app, "stats");
        let (reloaded, warning) = JsonlHistory::load(&path);
        assert!(warning.is_none());
        assert_eq!(reloaded.recent(10), vec!["stats", "/query python"]);
    }

    #[test]
    fn prefill_from_loaded_file_uses_newest_entry() {
        let path = scratch_history_path("prefill-file");
        std::fs::write(&path, "{\"prompt\":\"stats\"}\n{\"prompt\":\"héllo\"}\n")
            .expect("write history");
        let (history, warning) = JsonlHistory::load(&path);
        assert!(warning.is_none());
        let app = App::default()
            .with_prompt_history(Box::new(history))
            .with_prefilled_prompt();
        assert_eq!(app.prompt, "héllo");
        assert_eq!(app.cursor, 5);
    }

    #[test]
    fn prefill_from_loaded_file_skips_corrupt_line() {
        let path = scratch_history_path("prefill-file-corrupt");
        std::fs::write(
            &path,
            "{\"prompt\":\"stats\"}\nnot json\n{\"prompt\":\"query python\"}\n",
        )
        .expect("write history");
        let (history, warning) = JsonlHistory::load(&path);
        assert!(warning.is_some());
        let app = App::default()
            .with_prompt_history(Box::new(history))
            .with_prefilled_prompt();
        assert_eq!(app.prompt, "query python");
        assert_eq!(app.cursor, "query python".chars().count());
    }

    #[test]
    fn prefill_uses_newest_saved_prompt_with_cursor_at_end() {
        let mut history = MemoryHistory::default();
        history.add("a").expect("add");
        history.add("b").expect("add");
        let app = App::default()
            .with_prompt_history(Box::new(history))
            .with_prefilled_prompt();
        assert_eq!(app.prompt, "b");
        assert_eq!(app.cursor, 1);
        assert!(app.response.is_empty());
    }

    #[test]
    fn prefill_cursor_counts_chars_not_bytes() {
        let mut history = MemoryHistory::default();
        history.add("héllo").expect("add");
        let app = App::default()
            .with_prompt_history(Box::new(history))
            .with_prefilled_prompt();
        assert_eq!(app.prompt, "héllo");
        assert_eq!(app.cursor, 5);
    }

    #[test]
    fn prefill_with_empty_history_leaves_prompt_and_shows_hint() {
        let app = App::default()
            .with_prompt_history(Box::new(MemoryHistory::default()))
            .with_prefilled_prompt();
        assert!(app.prompt.is_empty());
        assert_eq!(app.cursor, 0);
        assert_eq!(app.response, vec![NO_HISTORY_HINT.to_owned()]);
    }

    #[test]
    fn startup_messages_do_not_clear_prefill() {
        let mut history = MemoryHistory::default();
        history.add("stats").expect("add");
        let mut app = App::default()
            .with_prompt_history(Box::new(history))
            .with_prefilled_prompt();
        app.push_startup(&["prompt history: skipped 1 corrupt line(s)".to_owned()]);
        assert_eq!(app.prompt, "stats");
        assert_eq!(app.response.len(), 1);
    }

    #[test]
    fn prefill_keeps_suggestions_unset() {
        let mut history = MemoryHistory::default();
        history.add("/query python").expect("add");
        let app = App::default()
            .with_prompt_history(Box::new(history))
            .with_prefilled_prompt();
        assert!(app.suggestions.is_none());
    }

    #[test]
    fn prefill_then_submit_keeps_history_without_duplicate() {
        let mut history = MemoryHistory::default();
        history.add("stats").expect("add");
        history.add("/query python").expect("add");
        let mut app = App::default()
            .with_prompt_history(Box::new(history))
            .with_prefilled_prompt();
        app.handle_key(press(KeyCode::Enter));
        app.busy = false;
        app.take_pending();
        assert!(app.prompt.is_empty());
        assert_eq!(app.prompt_history.latest(), Some("/query python"));
        assert_eq!(
            app.prompt_history.recent(10),
            vec!["/query python", "stats"]
        );
    }

    #[test]
    fn failed_history_write_warns_once_and_keeps_session() {
        let path = scratch_history_path("write-fail")
            .parent()
            .expect("scratch parent")
            .join("no-such-dir")
            .join("ats-tui.history");
        let (history, _) = JsonlHistory::load(&path);
        let mut app = App::default().with_prompt_history(Box::new(history));
        submit_line(&mut app, "stats");
        submit_line(&mut app, "query python");
        let warnings = app
            .response
            .iter()
            .filter(|line| line.starts_with("warning: could not save prompt history"))
            .count();
        assert_eq!(warnings, 1);
        assert!(!app.should_quit);
        assert!(app.response.iter().any(|line| line == "> query python"));
    }

    #[test]
    fn resubmitting_same_line_does_not_duplicate_history() {
        let mut app = App::default();
        submit_line(&mut app, "/query python");
        submit_line(&mut app, "/query python");
        assert_eq!(app.history, vec!["query python".to_owned()]);
        assert_eq!(app.submit_counts["query python"], 2);
        assert_eq!(
            app.candidates
                .iter()
                .filter(|c| *c == "query python")
                .count(),
            1
        );
    }

    #[test]
    fn fixed_word_is_counted_but_not_added_to_history() {
        let mut app = App::default();
        submit_line(&mut app, "/stats");
        assert!(app.history.is_empty());
        assert_eq!(app.submit_counts["stats"], 1);
    }

    #[test]
    fn history_caps_at_fifty_and_evicts_oldest_with_its_count() {
        let mut app = App::default();
        for i in 0..51 {
            submit_line(&mut app, &format!("/query k{i}"));
        }
        assert_eq!(app.history.len(), 50);
        assert_eq!(app.history[0], "query k1");
        assert!(!app.submit_counts.contains_key("query k0"));
        assert!(!app.candidates.iter().any(|c| c == "query k0"));
        assert_eq!(app.submit_counts.len(), 50);
    }

    #[test]
    fn usage_and_non_slash_lines_are_not_recorded() {
        let mut app = App::default();
        submit_line(&mut app, "/query");
        submit_line(&mut app, "/stats now");
        submit_line(&mut app, "stats");
        assert!(app.history.is_empty());
        assert!(app.submit_counts.is_empty());
    }

    #[cfg(feature = "matcher-nucleo")]
    #[test]
    fn better_fuzzy_match_beats_high_submit_count() {
        let mut app = App::default();
        for _ in 0..5 {
            submit_line(&mut app, "/xstats");
        }
        type_line(&mut app, "/stats");
        let list = app.suggestions.as_ref().expect("fuzzy hit");
        assert_eq!(app.candidates[list.matches[0].index], "stats");
    }

    #[cfg(not(feature = "matcher-nucleo"))]
    #[test]
    fn substring_default_keeps_exact_substring_hit_first() {
        let mut app = App::default();
        for _ in 0..5 {
            submit_line(&mut app, "/xstats");
        }
        type_line(&mut app, "/stats");
        let list = app.suggestions.as_ref().expect("substring hit");
        assert_eq!(app.candidates[list.matches[0].index], "stats");
    }

    fn substring_app() -> App {
        App {
            matcher: Box::new(crate::matcher::SubstringMatcher),
            ..App::default()
        }
    }

    #[test]
    fn injected_substring_matcher_rejects_fuzzy_only_prompt() {
        let mut app = substring_app();
        type_line(&mut app, "qy");
        assert!(app.suggestions.is_none());
    }

    #[test]
    fn injected_substring_matcher_ranks_suggestions() {
        let mut app = substring_app();
        type_line(&mut app, "ery");
        let list = app.suggestions.as_ref().expect("substring hit");
        assert_eq!(list.matches[0].index, 1);
        assert_eq!(list.matches[0].highlights, vec![2, 3, 4]);
    }

    #[test]
    fn empty_prompt_yields_no_list() {
        let mut app = App::default();
        type_line(&mut app, "q");
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "");
        assert!(app.suggestions.is_none());
    }

    #[test]
    fn tab_fills_prompt_without_submitting_and_closes_list() {
        let mut app = App::default();
        type_line(&mut app, "/qu");
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/query");
        assert!(app.suggestions.is_none());
        assert_eq!(app.take_pending(), None);
        assert!(app.response.is_empty());
    }

    #[test]
    fn tab_with_no_list_does_nothing() {
        let mut app = App::default();
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "");
        assert!(app.suggestions.is_none());
    }

    #[test]
    fn list_reopens_on_next_keystroke_after_tab() {
        let mut app = App::default();
        type_line(&mut app, "/qu");
        app.handle_key(press(KeyCode::Tab));
        assert!(app.suggestions.is_none());
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "/quer");
        assert!(app.suggestions.is_some());
    }

    #[test]
    fn tab_without_catalog_params_keeps_prompt_unchanged() {
        let mut app = App::default();
        type_line(&mut app, "/que");
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/query");
        assert_eq!(app.cursor, 6);
        assert_eq!(hint_name(&app), None);
    }

    #[test]
    fn tab_on_command_with_params_appends_space_and_hints() {
        let mut app = App::default();
        app.set_catalog(query_catalog());
        type_line(&mut app, "/qu");
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/query ");
        assert_eq!(app.cursor, 7);
        assert_eq!(hint_name(&app), Some("keyword"));
    }

    #[test]
    fn tab_on_command_without_params_adds_no_space() {
        let mut app = App::default();
        app.set_catalog(query_catalog());
        type_line(&mut app, "/sta");
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/stats");
        assert_eq!(hint_name(&app), None);
    }

    #[test]
    fn tab_hint_disappears_once_argument_is_typed() {
        let mut app = App::default();
        app.set_catalog(query_catalog());
        type_line(&mut app, "/qu");
        app.handle_key(press(KeyCode::Tab));
        type_line(&mut app, "foo");
        assert_eq!(app.prompt, "/query foo");
        assert_eq!(hint_name(&app), None);
    }

    #[test]
    fn enter_submits_prompt_as_typed_not_suggestion() {
        let mut app = App::default();
        type_line(&mut app, "/qu");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.take_pending(), Some(Command::Usage));
        assert_eq!(
            app.response,
            vec!["> /qu".to_owned(), UNKNOWN_HINT.to_owned()]
        );
        assert!(app.suggestions.is_none());
    }

    #[test]
    fn esc_closes_list_without_changing_prompt() {
        let mut app = App::default();
        type_line(&mut app, "qu");
        app.handle_key(press(KeyCode::Esc));
        assert!(app.suggestions.is_none());
        assert_eq!(app.prompt, "qu");
        app.handle_key(press(KeyCode::Esc));
        assert_eq!(app.prompt, "qu");
    }

    #[test]
    fn up_down_clamp_at_both_ends() {
        let mut app = App {
            candidates: vec!["stats".to_owned(), "stash".to_owned()],
            ..App::default()
        };
        type_line(&mut app, "/st");
        assert_eq!(selected(&app), Some(0));
        app.handle_key(press(KeyCode::Up));
        assert_eq!(selected(&app), Some(0));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(selected(&app), Some(1));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(selected(&app), Some(1));
        app.handle_key(press(KeyCode::Up));
        assert_eq!(selected(&app), Some(0));
    }

    #[test]
    fn up_down_without_list_change_nothing() {
        let mut app = App::default();
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "");
        assert!(app.suggestions.is_none());
    }

    #[test]
    fn non_matching_char_closes_list_and_backspace_reopens_it() {
        let mut app = App::default();
        type_line(&mut app, "qu");
        assert!(app.suggestions.is_some());
        app.handle_key(press(KeyCode::Char('z')));
        assert_eq!(app.prompt, "quz");
        assert!(app.suggestions.is_none());
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "qu");
        assert!(app.suggestions.is_some());
    }

    fn demo_lines(count: usize) -> String {
        (0..count)
            .map(|i| format!("line {i:02}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn scroll_of(app: &App) -> u16 {
        app.floating.as_ref().expect("floating open").0.scroll
    }

    #[test]
    fn open_splits_text_into_lines_and_esc_restores_focus() {
        let mut app = App::default();
        app.handle_key(alt('2'));
        assert_eq!(app.focus, Focus(1));
        app.open_floating("Demo", "first\nsecond");
        let (window, focus) = app.floating.as_ref().unwrap();
        assert_eq!(window.title, "Demo");
        assert_eq!(window.lines, vec!["first", "second"]);
        assert_eq!(*focus, Focus(1));
        app.handle_key(alt('3'));
        app.handle_key(press(KeyCode::Esc));
        assert!(app.floating.is_none());
        assert_eq!(app.focus, Focus(1));
    }

    #[test]
    fn reopen_while_open_keeps_original_focus() {
        let mut app = App::default();
        app.handle_key(alt('3'));
        app.open_floating("A", "x");
        app.open_floating("B", "y");
        app.close_floating();
        assert_eq!(app.focus, Focus(2));
    }

    #[test]
    fn keys_are_swallowed_while_floating_open() {
        let mut app = App::default();
        app.handle_key(alt('2'));
        app.open_floating("Demo", "body");
        app.handle_key(press(KeyCode::Char('x')));
        app.handle_key(press(KeyCode::Backspace));
        app.handle_key(press(KeyCode::Tab));
        app.handle_key(press(KeyCode::Enter));
        app.handle_key(alt('1'));
        app.handle_key(alt('3'));
        app.handle_key(alt('q'));
        assert_eq!(app.prompt, "");
        assert_eq!(app.focus, Focus(1));
        assert!(app.response.is_empty());
        assert!(app.pending.is_none());
        assert!(!app.should_quit);
        assert!(app.floating.is_some());
    }

    #[test]
    fn ctrl_c_quits_while_floating_open() {
        let mut app = App::default();
        app.open_floating("Demo", "body");
        app.handle_key(ctrl('c'));
        assert!(app.should_quit);
    }

    #[test]
    fn suggestions_stay_frozen_while_floating_open() {
        let mut app = App {
            prompt: "qu".to_owned(),
            ..App::default()
        };
        app.refresh_suggestions();
        app.open_floating("Demo", "body");
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "qu");
        assert_eq!(app.suggestions.as_ref().unwrap().selected, 0);
        app.handle_key(press(KeyCode::Esc));
        assert!(app.floating.is_none());
        assert!(app.suggestions.is_some());
    }

    #[test]
    fn up_down_page_scroll_and_clamp_at_zero() {
        let mut app = App::default();
        app.open_floating("Demo", &demo_lines(30));
        app.handle_key(press(KeyCode::Up));
        assert_eq!(scroll_of(&app), 0);
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(scroll_of(&app), 2);
        app.handle_key(press(KeyCode::Up));
        assert_eq!(scroll_of(&app), 1);
        app.handle_key(press(KeyCode::PageDown));
        assert_eq!(scroll_of(&app), 11);
        app.handle_key(press(KeyCode::PageUp));
        assert_eq!(scroll_of(&app), 1);
        app.handle_key(press(KeyCode::PageUp));
        assert_eq!(scroll_of(&app), 0);
    }

    #[test]
    fn alt_h_opens_floating_window_with_help_text() {
        let mut app = App::default();
        app.handle_key(alt('h'));
        let (window, _) = app.floating.as_ref().expect("help open");
        assert_eq!(window.title, "Help");
        let text = window.lines.join("\n");
        assert!(text.contains("Alt+h"));
        assert!(text.contains("Alt+q"));
    }

    #[test]
    fn alt_h_is_ignored_while_floating_window_already_open() {
        let mut app = App::default();
        app.handle_key(alt('2'));
        app.handle_key(alt('h'));
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Down));
        app.handle_key(alt('h'));
        let (window, focus) = app.floating.as_ref().expect("help still open");
        assert_eq!(window.title, "Help");
        assert_eq!(window.scroll, 2);
        assert_eq!(*focus, Focus(1));
        assert_eq!(app.focus, Focus(1));
    }

    #[test]
    fn esc_closes_help_window_and_restores_prior_focus() {
        let mut app = App::default();
        app.handle_key(alt('2'));
        app.handle_key(alt('h'));
        app.handle_key(press(KeyCode::Esc));
        assert!(app.floating.is_none());
        assert_eq!(app.focus, Focus(1));
    }

    fn app_with_help(text: &str) -> App {
        App::default().with_help_key(Chord::parse(text).expect("valid chord"))
    }

    #[test]
    fn default_help_chord_opens_help_with_its_label() {
        let mut app = app_with_help("alt+h");
        app.handle_key(alt('h'));
        let (window, _) = app.floating.as_ref().expect("help open");
        assert!(window.lines.join("\n").contains("Alt+h this help"));
    }

    #[test]
    fn rebound_help_chord_opens_help() {
        let mut app = app_with_help("ctrl+h");
        app.handle_key(ctrl('h'));
        let (window, _) = app.floating.as_ref().expect("help open");
        assert_eq!(window.title, "Help");
    }

    #[test]
    fn old_help_chord_does_nothing_once_rebound() {
        let mut app = app_with_help("ctrl+h");
        app.handle_key(alt('h'));
        assert!(app.floating.is_none());
        assert_eq!(app.prompt, "");
    }

    #[test]
    fn help_window_shows_active_chord_only() {
        let mut app = app_with_help("ctrl+h");
        app.handle_key(ctrl('h'));
        let (window, _) = app.floating.as_ref().expect("help open");
        let text = window.lines.join("\n");
        assert!(text.contains("Ctrl+h this help"));
        assert!(!text.contains("Alt+h"));
    }

    #[test]
    fn rebound_alt_enter_opens_help_without_submitting() {
        let mut app = app_with_help("alt+enter");
        type_line(&mut app, "/stats");
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
        assert!(app.floating.is_some());
        assert_eq!(app.prompt, "/stats");
        assert_eq!(app.take_pending(), None);
    }

    #[test]
    fn plain_enter_still_submits_when_alt_enter_rebound() {
        let mut app = app_with_help("alt+enter");
        type_line(&mut app, "/stats");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.take_pending(), Some(Command::Stats));
    }

    #[test]
    fn alt_q_and_alt_digits_work_with_help_rebound() {
        let mut app = app_with_help("ctrl+h");
        app.handle_key(alt('2'));
        assert_eq!(app.focus, Focus(1));
        app.handle_key(alt('3'));
        assert_eq!(app.focus, Focus(2));
        app.handle_key(alt('q'));
        assert!(app.should_quit);
    }

    fn two_pane_layout() -> crate::config::LayoutSection {
        use crate::config::{Cell, Node};
        crate::config::LayoutSection {
            direction: None,
            panes: vec![
                Cell {
                    size: 50,
                    node: Node::Pane("prompt"),
                },
                Cell {
                    size: 50,
                    node: Node::Pane("response"),
                },
            ],
        }
    }

    #[test]
    fn default_app_has_all_panes_visible() {
        let app = App::default();
        assert_eq!(app.visible, vec!["prompt", "response", "sessions"]);
    }

    #[test]
    fn with_borders_sets_mode_and_defaults_to_lines() {
        assert_eq!(App::default().borders, Borders::Lines);
        let app = App::default().with_borders(Borders::Contrast);
        assert_eq!(app.borders, Borders::Contrast);
    }

    #[test]
    fn with_layout_restricts_visible_to_layout_panes() {
        let app = App::default().with_layout(two_pane_layout());
        assert_eq!(app.visible, vec!["prompt", "response"]);
    }

    #[test]
    fn alt_digit_for_hidden_pane_does_nothing() {
        let mut app = App::default().with_layout(two_pane_layout());
        app.handle_key(alt('3'));
        assert_eq!(app.focus, Focus(0));
        app.handle_key(alt('2'));
        assert_eq!(app.focus, Focus(1));
    }

    #[test]
    fn hide_pane_moves_focus_from_hidden_pane_to_prompt() {
        let mut app = App {
            focus: Focus(2),
            ..App::default()
        };
        app.hide_pane("sessions");
        assert_eq!(app.focus, Focus(0));
        assert_eq!(app.visible, vec!["prompt", "response"]);
    }

    #[test]
    fn hide_pane_on_other_pane_does_not_move_focus() {
        let mut app = App {
            focus: Focus(1),
            ..App::default()
        };
        app.hide_pane("sessions");
        assert_eq!(app.focus, Focus(1));
        assert_eq!(app.visible, vec!["prompt", "response"]);
    }

    fn key_label(code: KeyCode) -> String {
        match code {
            KeyCode::Char(c) => format!("'{c}'"),
            other => format!("{other:?}"),
        }
    }

    fn print_step(app: &App, code: KeyCode) {
        let candidates = match app.suggestions.as_ref() {
            Some(list) => list
                .matches
                .iter()
                .map(|m| format!("/{}", app.candidates[m.index]))
                .collect::<Vec<_>>()
                .join(", "),
            None => "(none)".to_owned(),
        };
        let selected = app
            .suggestions
            .as_ref()
            .and_then(|list| list.matches.get(list.selected))
            .map_or("(none)".to_owned(), |m| {
                format!("/{}", app.candidates[m.index])
            });
        println!(
            "key={:<9} prompt={:?} candidates=[{candidates}] selected={selected}",
            key_label(code),
            app.prompt
        );
    }

    fn print_screen(app: &App) {
        use ratatui::{backend::TestBackend, Terminal};

        let (width, height) = (100, 24);
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| crate::ui::draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer();
        for y in 0..height {
            let row: String = (0..width).map(|x| buffer[(x, y)].symbol()).collect();
            println!("|{}|", row.trim_end());
        }
    }

    fn step(app: &mut App, code: KeyCode) {
        app.handle_key(press(code));
        print_step(app, code);
        print_screen(app);
    }

    #[test]
    fn auto_suggest_visual_trace() {
        let mut app = App::default();

        step(&mut app, KeyCode::Char('/'));
        step(&mut app, KeyCode::Char('c'));
        step(&mut app, KeyCode::Char('r'));
        assert_eq!(app.prompt, "/cr");
        let first = app
            .suggestions
            .as_ref()
            .and_then(|list| list.matches.first())
            .map(|m| format!("/{}", app.candidates[m.index]));
        assert_eq!(
            first.as_deref(),
            Some("/crawl_list"),
            "first ranked candidate for \"/cr\" must be \"/crawl_list\", got {first:?}"
        );

        step(&mut app, KeyCode::Tab);
        assert_eq!(app.prompt, "/crawl_list");
        println!("accepted: {}", app.prompt.trim_start_matches('/'));

        for c in " --company Boeing".chars() {
            step(&mut app, KeyCode::Char(c));
        }
        assert_eq!(app.prompt, "/crawl_list --company Boeing");

        step(&mut app, KeyCode::Enter);
        assert_eq!(app.prompt, "");
        assert_eq!(
            app.pending,
            Some(Command::CrawlList {
                args: vec!["--company".to_owned(), "Boeing".to_owned()],
            })
        );
    }

    fn hint_tool(name: &'static str, schema: serde_json::Value) -> rmcp::model::Tool {
        let serde_json::Value::Object(map) = schema else {
            panic!("schema must be an object");
        };
        rmcp::model::Tool::new(name, "test tool", std::sync::Arc::new(map))
    }

    fn query_catalog() -> ToolCatalog {
        ToolCatalog::from_tools(&[
            hint_tool(
                "query_jobs",
                json!({
                    "type": "object",
                    "properties": {
                        "keyword": {"type": "string"},
                        "min_score": {"type": "integer"}
                    },
                    "required": ["keyword"]
                }),
            ),
            hint_tool("get_stats", json!({"type": "object"})),
        ])
    }

    fn hint_app(line: &str, catalog: ToolCatalog) -> App {
        let mut app = App::default();
        app.set_catalog(catalog);
        type_line(&mut app, line);
        app
    }

    fn hint_name(app: &App) -> Option<&str> {
        app.param_hint().map(|hint| hint.name.as_str())
    }

    #[test]
    fn space_after_query_hints_first_param() {
        let app = hint_app("/query ", query_catalog());
        assert_eq!(hint_name(&app), Some("keyword"));
    }

    #[test]
    fn space_after_first_arg_hints_second_param() {
        let app = hint_app("/query foo ", query_catalog());
        assert_eq!(hint_name(&app), Some("min_score"));
    }

    #[test]
    fn all_params_typed_offers_only_help() {
        let app = hint_app("/query foo 50 ", query_catalog());
        assert_eq!(hint_name(&app), Some("--help"));
    }

    #[test]
    fn no_hint_without_trailing_space() {
        let app = hint_app("/query fo", query_catalog());
        assert_eq!(hint_name(&app), None);
    }

    #[test]
    fn stats_space_offers_only_help() {
        let app = hint_app("/stats ", query_catalog());
        assert_eq!(hint_name(&app), Some("--help"));
    }

    #[test]
    fn unknown_command_space_gives_no_hint() {
        let app = hint_app("/bogus ", query_catalog());
        assert_eq!(hint_name(&app), None);
    }

    #[test]
    fn empty_catalog_gives_no_hint() {
        let app = hint_app("/query ", ToolCatalog::default());
        assert_eq!(hint_name(&app), None);
    }

    // Mirrors the server's `ats/allowedFlags` for crawl_list in mcp-server/ats_mcp/tools.py.
    fn server_crawl_list_flags() -> Vec<&'static str> {
        vec![
            "--company",
            "--headless",
            "--no-headless",
            "--timeout-ms",
            "--output-dir",
            "--config-dir",
            "--force",
        ]
    }

    fn crawl_catalog() -> ToolCatalog {
        let flags: Vec<serde_json::Value> = [
            ("--company", "str"),
            ("--headless", "bool"),
            ("--no-headless", "bool"),
            ("--timeout-ms", "int"),
            ("--output-dir", "output_dir"),
            ("--config-dir", "str"),
            ("--force", "bool"),
        ]
        .iter()
        .map(|(flag, kind)| json!({"flag": flag, "kind": kind, "required": false}))
        .collect();
        let mut tool = hint_tool("crawl_list", json!({"type": "object", "properties": {}}));
        let serde_json::Value::Object(meta) = json!({"ats/allowedFlags": flags}) else {
            panic!("meta must be an object");
        };
        tool.meta = Some(rmcp::model::MetaObject(meta));
        ToolCatalog::from_tools(&[tool, hint_tool("query", json!({"type": "object"}))])
    }

    fn flag_hint_name(app: &App) -> Option<&str> {
        hint_name(app).filter(|name| name.starts_with('-'))
    }

    #[test]
    fn dash_after_crawl_list_offers_flags() {
        let app = hint_app("/crawl_list -", crawl_catalog());
        assert_eq!(flag_hint_name(&app), Some("--company"));
    }

    #[test]
    fn trailing_space_after_crawl_list_offers_first_flag() {
        let app = hint_app("/crawl_list ", crawl_catalog());
        assert_eq!(hint_name(&app), Some("--company"));
    }

    #[test]
    fn flag_prefix_filters_hints() {
        assert_eq!(
            flag_hint_name(&hint_app("/crawl_list --co", crawl_catalog())),
            Some("--company")
        );
        assert_eq!(
            flag_hint_name(&hint_app("/crawl_list --no", crawl_catalog())),
            Some("--no-headless")
        );
    }

    #[test]
    fn double_dash_offers_flags() {
        let app = hint_app("/crawl_list --", crawl_catalog());
        assert_eq!(flag_hint_name(&app), Some("--company"));
    }

    #[test]
    fn value_position_after_value_flag_gives_no_hint() {
        let app = hint_app("/crawl_list --company ", crawl_catalog());
        assert_eq!(hint_name(&app), None);
    }

    #[test]
    fn value_after_value_flag_resumes_flag_hints() {
        let app = hint_app("/crawl_list --company acme ", crawl_catalog());
        assert_eq!(flag_hint_name(&app), Some("--headless"));
    }

    #[test]
    fn used_flags_are_not_offered_again() {
        let app = hint_app("/crawl_list --company acme --headless ", crawl_catalog());
        assert_eq!(flag_hint_name(&app), Some("--no-headless"));
    }

    #[test]
    fn no_flag_hint_without_space_before_dash() {
        let app = hint_app("/crawl_list-", crawl_catalog());
        assert_eq!(hint_name(&app), None);
    }

    #[test]
    fn unknown_tool_gives_no_flag_hint() {
        assert_eq!(hint_name(&hint_app("/bogus -", crawl_catalog())), None);
        assert_eq!(hint_name(&hint_app("/query -", crawl_catalog())), None);
    }

    #[test]
    fn tab_completes_flag_hint_into_prompt() {
        let mut app = hint_app("/crawl_list --co", crawl_catalog());
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/crawl_list --company ");
        assert_eq!(app.cursor, app.prompt.chars().count());
    }

    #[test]
    fn tab_after_trailing_space_inserts_first_flag() {
        let mut app = hint_app("/crawl_list ", crawl_catalog());
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/crawl_list --company ");
    }

    fn help_test_app(line: &str, catalog: ToolCatalog) -> App {
        let mut app = App::default();
        app.set_catalog(catalog);
        app.response = crate::response_log::ResponseLog::default();
        type_line(&mut app, line);
        app.handle_key(press(KeyCode::Enter));
        app
    }

    fn reply_lines(app: &App) -> Vec<String> {
        app.response.iter().cloned().collect()
    }

    fn select_catalog() -> ToolCatalog {
        ToolCatalog::from_tools(&[
            hint_tool(
                "select_jobs",
                json!({
                    "type": "object",
                    "properties": {"job_ids": {"type": "array"}},
                    "required": ["job_ids"]
                }),
            ),
            hint_tool("query_jobs", json!({"type": "object", "properties": {}})),
        ])
    }

    #[test]
    fn tab_after_stats_space_inserts_help() {
        let mut app = App::default();
        app.set_catalog(ToolCatalog::from_tools(&[hint_tool(
            "get_stats",
            json!({"type": "object"}),
        )]));
        type_line(&mut app, "/stats ");
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/stats --help ");
    }

    #[test]
    fn help_flag_prints_help_without_pending_command() {
        for line in ["/crawl_list --help", "/crawl_list -h"] {
            let app = help_test_app(line, crawl_catalog());
            assert_eq!(app.pending, None);
            assert!(reply_lines(&app).contains(&"test tool".to_owned()));
            assert!(!reply_lines(&app).contains(&WAITING_HINT.to_owned()));
        }
    }

    #[test]
    fn help_bypasses_polling_guard() {
        let mut app = polling_app();
        app.set_catalog(crawl_catalog());
        app.response = crate::response_log::ResponseLog::default();
        type_line(&mut app, "/crawl_list -h");
        app.handle_key(press(KeyCode::Enter));
        assert!(reply_lines(&app).contains(&"test tool".to_owned()));
        assert!(app.polling);
        assert_eq!(app.crawl_job.as_deref(), Some("job-1"));
        assert_eq!(app.pending, None);
    }

    #[test]
    fn help_is_saved_in_prompt_history() {
        let mut app = App::default();
        app.set_catalog(crawl_catalog());
        type_line(&mut app, "/crawl_list --help");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt_history.latest(), Some("/crawl_list --help"));
    }

    #[test]
    fn help_does_not_change_submit_counts_or_candidates() {
        let mut app = App::default();
        app.set_catalog(crawl_catalog());
        let counts = app.submit_counts.clone();
        let candidates = app.candidates.clone();
        type_line(&mut app, "/crawl_list --help");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.submit_counts, counts);
        assert_eq!(app.candidates, candidates);
    }

    #[test]
    fn help_without_description_prints_usage_and_flags() {
        let mut tool = hint_tool("crawl_list", json!({"type": "object", "properties": {}}));
        tool.description = None;
        let serde_json::Value::Object(meta) = json!({"ats/allowedFlags": [
            {"flag": "--company", "kind": "str", "required": false},
            {"flag": "--config-dir", "kind": "str", "required": true}
        ]}) else {
            panic!("meta must be an object");
        };
        tool.meta = Some(rmcp::model::MetaObject(meta));
        let app = help_test_app("/crawl_list --help", ToolCatalog::from_tools(&[tool]));
        assert_eq!(
            reply_lines(&app),
            [
                "> /crawl_list --help",
                "usage: /crawl_list [--company] --config-dir",
                "--company (str)",
                "--config-dir (str, required)",
            ]
        );
    }

    #[test]
    fn help_without_server_says_not_connected() {
        let app = help_test_app("/crawl_list --help", ToolCatalog::default());
        assert_eq!(
            reply_lines(&app),
            [
                "> /crawl_list --help",
                "MCP server not connected",
                "usage: /crawl_list",
            ]
        );
    }

    #[test]
    fn help_on_query_and_select_does_not_run_them() {
        let app = help_test_app("/query --help", query_catalog());
        assert_eq!(app.pending, None);
        assert!(reply_lines(&app).contains(&"test tool".to_owned()));
        let app = help_test_app("/select -h", select_catalog());
        assert_eq!(app.pending, None);
        assert!(reply_lines(&app).contains(&"test tool".to_owned()));
    }

    #[test]
    fn help_flag_after_other_args_is_a_normal_command() {
        let mut app = App::default();
        app.set_catalog(crawl_catalog());
        type_line(&mut app, "/crawl_list --help --company x");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(
            app.take_pending(),
            Some(Command::CrawlList {
                args: vec!["--help".into(), "--company".into(), "x".into()],
            })
        );
    }

    #[test]
    fn tab_without_flag_hint_keeps_prompt() {
        let mut app = hint_app("/crawl_list --company ", crawl_catalog());
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.prompt, "/crawl_list --company ");
    }

    fn running_envelope(done: u64) -> String {
        format!(
            r#"{{"schema_version": 1, "ok": true,
                "result": {{"job_id": "job-1", "status": "running",
                    "counts": {{"companies": 3, "done": {done}, "jobs": 10, "failed": 1}},
                    "failed": null}}, "log": []}}"#
        )
    }

    fn finished_envelope(status: &str) -> String {
        format!(
            r#"{{"schema_version": 1, "ok": true,
                "result": {{"job_id": "job-1", "status": "{status}",
                    "summary": "crawled 3 companies", "output_path": "out/job-1.json"}},
                "log": []}}"#
        )
    }

    fn polling_app() -> App {
        App {
            crawl_job: Some("job-1".to_owned()),
            polling: true,
            ..App::default()
        }
    }

    #[test]
    fn parse_job_commands_take_bare_or_flag_id() {
        assert_eq!(
            parse_command("/crawl_list_status"),
            Command::CrawlListStatus { job: None }
        );
        assert_eq!(
            parse_command("/crawl_list_status job-1"),
            Command::CrawlListStatus {
                job: Some("job-1".to_owned())
            }
        );
        assert_eq!(
            parse_command("/CRAWL_LIST_CANCEL --job job-2"),
            Command::CrawlListCancel {
                job: Some("job-2".to_owned())
            }
        );
        assert_eq!(parse_command("/crawl_list_cancel a b"), Command::Usage);
        assert_eq!(parse_command("/crawl_list_status --job"), Command::Usage);
    }

    #[test]
    fn due_poll_waits_for_interval_and_one_in_flight() {
        let mut app = polling_app();
        let base = Instant::now();
        app.next_poll = Some(base + POLL_INTERVAL);
        assert_eq!(
            app.due_poll(base + POLL_INTERVAL - Duration::from_millis(1)),
            None
        );
        assert_eq!(
            app.due_poll(base + POLL_INTERVAL),
            Some(Command::CrawlListStatus {
                job: Some("job-1".to_owned())
            })
        );
        assert!(app.awaiting_poll);
        assert!(!app.busy);
        assert_eq!(app.due_poll(base + POLL_INTERVAL * 3), None);

        app.finish_poll(Ok(running_envelope(1)));
        assert!(!app.awaiting_poll);
        assert!(app.due_poll(Instant::now()).is_none());
        assert!(app.due_poll(Instant::now() + POLL_INTERVAL).is_some());
    }

    #[test]
    fn due_poll_is_silent_when_not_polling() {
        let mut app = App {
            crawl_job: Some("job-1".to_owned()),
            next_poll: Some(Instant::now()),
            ..App::default()
        };
        assert_eq!(app.due_poll(Instant::now() + POLL_INTERVAL), None);
        assert!(!app.awaiting_poll);
    }

    #[test]
    fn progress_updates_in_place_after_eviction() {
        let mut app = polling_app();
        app.response
            .extend((0..crate::response_log::RESPONSE_CAP - 2).map(|i| i.to_string()));
        app.finish_poll(Ok(running_envelope(1)));
        app.response.push("x".to_owned());
        app.response.push("y".to_owned());
        app.finish_poll(Ok(running_envelope(2)));
        assert_eq!(app.response.len(), crate::response_log::RESPONSE_CAP);
        assert_eq!(
            app.response[crate::response_log::RESPONSE_CAP - 3],
            "crawl 2/3 companies, 10 jobs, 1 failed"
        );
        assert_eq!(app.response[crate::response_log::RESPONSE_CAP - 2], "x");
        assert_eq!(app.response[crate::response_log::RESPONSE_CAP - 1], "y");
    }

    #[test]
    fn finish_poll_running_replaces_progress_in_place() {
        let mut app = polling_app();
        app.finish_poll(Ok(running_envelope(1)));
        app.finish_poll(Ok(running_envelope(2)));
        assert_eq!(
            app.response,
            vec!["crawl 2/3 companies, 10 jobs, 1 failed".to_owned()]
        );
        assert!(app.polling);
        assert!(app.next_poll.is_some());
    }

    #[test]
    fn finish_poll_done_prints_summary_and_stops_keeping_job() {
        let mut app = polling_app();
        app.finish_poll(Ok(running_envelope(3)));
        app.finish_poll(Ok(finished_envelope("done")));
        assert!(!app.polling);
        assert_eq!(app.crawl_job.as_deref(), Some("job-1"));
        assert!(!app.busy);
        assert_eq!(
            app.response[1..],
            [
                "crawled 3 companies".to_owned(),
                "output: out/job-1.json".to_owned()
            ]
        );
    }

    fn started_polling_app(elapsed: Duration) -> App {
        App {
            crawl_started: Some(Instant::now() - elapsed),
            ..polling_app()
        }
    }

    fn is_clock_12h(text: &str) -> bool {
        let bytes = text.as_bytes();
        bytes.len() == 11
            && bytes[2] == b':'
            && bytes[5] == b':'
            && bytes[8] == b' '
            && bytes[..2]
                .iter()
                .chain(&bytes[3..5])
                .chain(&bytes[6..8])
                .all(u8::is_ascii_digit)
            && matches!(&text[9..], "AM" | "PM")
    }

    #[test]
    fn format_elapsed_is_minutes_and_seconds() {
        assert_eq!(format_elapsed(Duration::from_secs(0)), "0m 0s");
        assert_eq!(format_elapsed(Duration::from_millis(59_999)), "0m 59s");
        assert_eq!(format_elapsed(Duration::from_secs(3_605)), "60m 5s");
    }

    #[test]
    fn finish_poll_done_appends_elapsed_and_finish_line() {
        let mut app = started_polling_app(Duration::from_secs(578));
        app.finish_poll(Ok(finished_envelope("done")));
        let last = app.response.last().expect("finish line");
        let clock = last
            .strip_prefix("crawl_list for 9m 38s · done ")
            .expect("elapsed prefix");
        assert!(is_clock_12h(clock), "bad clock: {clock}");
        assert!(app.crawl_started.is_none());
    }

    #[test]
    fn manual_status_finishing_polled_job_appends_finish_line_once() {
        let mut app = started_polling_app(Duration::from_secs(60));
        start_call(&mut app, "/crawl_list_status");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok(finished_envelope("done")));
        assert!(app
            .response
            .last()
            .is_some_and(|line| line.starts_with("crawl_list for 1m 0s · done ")));
        start_call(&mut app, "/crawl_list_status");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok(finished_envelope("done")));
        let lines = app
            .response
            .iter()
            .filter(|line| line.starts_with("crawl_list for "))
            .count();
        assert_eq!(lines, 1);
    }

    #[test]
    fn synchronous_crawl_list_finish_appends_elapsed_line() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list --company UW");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok(finished_envelope("done")));
        let last = app.response.last().expect("finish line");
        assert!(last.starts_with("crawl_list for 0m 0s · done "), "{last}");
        assert!(app.crawl_started.is_none());
    }

    #[test]
    fn single_company_crawl_list_without_job_status_appends_elapsed_line() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list --company UW");
        assert!(app.take_pending().is_some());
        let text = r#"{"schema_version": 1, "ok": true,
            "result": {"summary": "crawl_list: jobs=20", "output_path": null},
            "error": null, "log": []}"#;
        app.finish_call(Ok(text.to_owned()));
        let last = app.response.last().expect("finish line");
        assert!(last.starts_with("crawl_list for 0m 0s · done "), "{last}");
        assert!(app.crawl_started.is_none());
    }

    #[test]
    fn finish_poll_error_clears_crawl_start() {
        let mut app = started_polling_app(Duration::from_secs(5));
        app.finish_poll(Err("boom".to_owned()));
        assert!(app.crawl_started.is_none());
        assert!(!app
            .response
            .iter()
            .any(|line| line.starts_with("crawl_list for ")));
    }

    #[test]
    fn finish_poll_errors_stop_polling_and_keep_job() {
        let mut app = polling_app();
        app.finish_poll(Err("boom".to_owned()));
        assert_eq!(app.response, vec!["error: boom".to_owned()]);
        assert!(!app.polling);
        assert_eq!(app.crawl_job.as_deref(), Some("job-1"));

        let mut app = polling_app();
        app.finish_poll(Ok("not json".to_owned()));
        assert!(!app.polling);
        assert!(app.response[0].starts_with("error: invalid envelope JSON"));

        let mut app = polling_app();
        app.finish_poll(Ok(envelope_error("bad_arguments", "unknown job_id: x")));
        assert!(!app.polling);
        assert_eq!(
            app.response,
            vec!["error: [bad_arguments] unknown job_id: x".to_owned()]
        );
        assert_eq!(app.crawl_job.as_deref(), Some("job-1"));
    }

    #[test]
    fn finish_poll_keeps_waiting_marker_last_while_busy() {
        let mut app = polling_app();
        start_call(&mut app, "/stats");
        assert!(app.take_pending().is_some());
        app.finish_poll(Ok(running_envelope(1)));
        assert_eq!(
            app.response,
            vec![
                "> /stats".to_owned(),
                "crawl 1/3 companies, 10 jobs, 1 failed".to_owned(),
                WAITING_HINT.to_owned(),
            ]
        );
        app.finish_call(Ok("jobs: 3".to_owned()));
        assert!(!app.busy);
        let lines = without_elapsed(&app.response);
        assert_eq!(lines.last().map(String::as_str), Some("jobs: 3"));
    }

    #[test]
    fn crawl_list_running_reply_starts_polling_without_render() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok(running_envelope(0)));
        assert!(app.polling);
        assert!(!app.busy);
        assert_eq!(app.crawl_job.as_deref(), Some("job-1"));
        assert_eq!(
            app.response,
            vec![
                "> /crawl_list".to_owned(),
                "crawl started (job job-1)".to_owned()
            ]
        );
        assert!(app.due_poll(Instant::now()).is_none());
        assert!(app.due_poll(Instant::now() + POLL_INTERVAL).is_some());
    }

    #[test]
    fn single_company_running_reply_does_not_start_polling() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list --company Acme");
        app.finish_call(Ok(running_envelope(1)));
        assert_eq!(app.crawl_job, None);
        assert!(!app.polling);
        assert_eq!(app.next_poll, None);
        assert!(!app
            .response
            .iter()
            .any(|line| line.starts_with("crawl started")));
    }

    #[test]
    fn crawl_list_without_company_is_refused_while_running() {
        let mut app = polling_app();
        start_call(&mut app, "/crawl_list --headless");
        assert_eq!(
            app.response,
            vec![
                "> /crawl_list --headless".to_owned(),
                "crawl already running (job job-1)".to_owned()
            ]
        );
        assert!(!app.busy);
        assert_eq!(app.take_pending(), None);

        start_call(&mut app, "/crawl_list --company Acme");
        assert!(app.busy);
        assert!(matches!(
            app.take_pending(),
            Some(Command::CrawlList { .. })
        ));
    }

    #[test]
    fn status_without_any_job_id_shows_usage_and_sends_nothing() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list_status");
        assert_eq!(
            app.response.last().map(String::as_str),
            Some("usage: /crawl_list_status [job_id] (no crawl job stored)")
        );
        assert!(!app.busy);
        assert_eq!(app.take_pending(), None);

        start_call(&mut app, "/crawl_list_cancel");
        assert_eq!(
            app.response.last().map(String::as_str),
            Some("usage: /crawl_list_cancel [job_id] (no crawl job stored)")
        );
        assert_eq!(app.take_pending(), None);
    }

    #[test]
    fn status_without_id_uses_stored_job() {
        let mut app = polling_app();
        start_call(&mut app, "/crawl_list_status");
        assert_eq!(
            app.take_pending(),
            Some(Command::CrawlListStatus {
                job: Some("job-1".to_owned())
            })
        );
    }

    #[test]
    fn manual_cancel_of_stored_job_stops_polling_and_keeps_id() {
        let mut app = polling_app();
        start_call(&mut app, "/crawl_list_cancel");
        assert_eq!(
            app.take_pending(),
            Some(Command::CrawlListCancel {
                job: Some("job-1".to_owned())
            })
        );
        app.finish_call(Ok(finished_envelope("cancelled")));
        assert!(!app.polling);
        assert!(!app.busy);
        assert_eq!(app.crawl_job.as_deref(), Some("job-1"));
    }

    #[test]
    fn manual_status_unknown_id_shows_server_error_text() {
        let mut app = App::default();
        start_call(&mut app, "/crawl_list_status x");
        assert!(app.take_pending().is_some());
        app.finish_call(Ok(envelope_error("bad_arguments", "unknown job_id: x")));
        let lines = without_elapsed(&app.response);
        assert_eq!(
            lines.last().map(String::as_str),
            Some("error [bad_arguments]: unknown job_id: x")
        );
    }

    #[test]
    fn job_command_words_are_suggested_and_ranked() {
        let app = App::default();
        assert!(app.candidates.iter().any(|c| c == "crawl_list_status"));
        assert!(app.candidates.iter().any(|c| c == "crawl_list_cancel"));
        assert!(UNKNOWN_HINT.contains("/crawl_list_status"));
        assert!(UNKNOWN_HINT.contains("/crawl_list_cancel"));
    }

    #[test]
    fn crawl_list_flags_match_server_allowed_flags() {
        let server = server_crawl_list_flags();
        let tui: Vec<&str> = crate::CRAWL_LIST_FLAGS
            .iter()
            .map(|(name, _, _)| *name)
            .collect();
        for flag in &tui {
            assert!(server.contains(flag), "{flag} missing from server list");
        }
        // Any server flag missing from the TUI would be silently unsendable.
        let server_only: Vec<&str> = server
            .iter()
            .copied()
            .filter(|flag| !tui.contains(flag))
            .collect();
        assert!(server_only.is_empty(), "server-only flags: {server_only:?}");
    }

    fn history_with(prompts: &[&str]) -> Box<dyn HistoryStore> {
        let mut history = MemoryHistory::default();
        for prompt in prompts {
            history.add(prompt).expect("add");
        }
        Box::new(history)
    }

    fn open_picker(prompts: &[&str]) -> App {
        let mut app = App::default().with_prompt_history(history_with(prompts));
        app.handle_key(ctrl('r'));
        app
    }

    fn picker_selected(app: &App) -> usize {
        app.history_picker.as_ref().expect("picker open").selected
    }

    #[test]
    fn ctrl_r_lists_ten_newest_first_under_history_title() {
        let prompts: Vec<String> = (0..12).map(|i| format!("p{i}")).collect();
        let refs: Vec<&str> = prompts.iter().map(String::as_str).collect();
        let app = open_picker(&refs);
        let (window, _) = app.floating.as_ref().expect("picker open");
        assert_eq!(window.title, "History");
        let expected: Vec<String> = (2..12).rev().map(|i| format!("p{i}")).collect();
        assert_eq!(window.lines, expected);
        assert_eq!(app.history_picker.as_ref().unwrap().entries, expected);
    }

    #[test]
    fn picker_with_fewer_than_ten_entries_lists_all() {
        let app = open_picker(&["a", "b", "c"]);
        let (window, _) = app.floating.as_ref().expect("picker open");
        assert_eq!(window.lines, vec!["c", "b", "a"]);
    }

    #[test]
    fn picker_enter_loads_selected_entry_without_submitting() {
        let mut app = open_picker(&["first", "second", "third"]);
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "second");
        assert_eq!(app.cursor, 6);
        assert!(app.floating.is_none());
        assert!(app.history_picker.is_none());
        assert!(app.suggestions.is_none());
        assert!(app.pending.is_none());
        assert!(app.response.is_empty());
        assert_eq!(
            app.prompt_history.recent(10),
            vec!["third", "second", "first"]
        );
    }

    #[test]
    fn picker_cursor_after_load_counts_chars() {
        let mut app = open_picker(&["héllo", "x"]);
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "héllo");
        assert_eq!(app.cursor, 5);
    }

    #[test]
    fn picker_selection_clamps_at_both_ends() {
        let mut app = open_picker(&["a", "b"]);
        app.handle_key(press(KeyCode::Up));
        assert_eq!(picker_selected(&app), 0);
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(picker_selected(&app), 1);
    }

    #[test]
    fn picker_esc_closes_and_keeps_prompt() {
        let mut app = App::default().with_prompt_history(history_with(&["a"]));
        type_line(&mut app, "draft");
        app.handle_key(ctrl('r'));
        app.handle_key(press(KeyCode::Esc));
        assert!(app.floating.is_none());
        assert!(app.history_picker.is_none());
        assert_eq!(app.prompt, "draft");
    }

    fn picker_query(app: &App) -> &str {
        &app.history_picker.as_ref().expect("picker open").query
    }

    fn picker_lines(app: &App) -> Vec<String> {
        app.floating.as_ref().expect("picker open").0.lines.clone()
    }

    #[test]
    fn picker_swallows_non_query_keys() {
        let mut app = open_picker(&["a"]);
        app.handle_key(press(KeyCode::Tab));
        app.handle_key(press(KeyCode::PageDown));
        assert_eq!(app.prompt, "");
        assert!(app.history_picker.is_some());
        assert_eq!(app.floating.as_ref().unwrap().0.scroll, 0);
        assert_eq!(picker_query(&app), "");
    }

    #[test]
    fn picker_char_filters_case_insensitive_substring() {
        let mut app = open_picker(&["Alpha", "beta", "ALPINE"]);
        type_line(&mut app, "al");
        let expected = vec!["ALPINE".to_owned(), "Alpha".to_owned()];
        assert_eq!(app.history_picker.as_ref().unwrap().entries, expected);
        assert_eq!(picker_lines(&app), expected);
    }

    #[test]
    fn picker_empty_query_equals_unfiltered_list() {
        let mut app = open_picker(&["a", "b", "c"]);
        let original = picker_lines(&app);
        type_line(&mut app, "x");
        assert!(picker_lines(&app).is_empty());
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(picker_query(&app), "");
        assert_eq!(picker_lines(&app), original);
    }

    #[test]
    fn picker_backspace_on_empty_query_is_noop() {
        let mut app = open_picker(&["a"]);
        app.handle_key(press(KeyCode::Backspace));
        assert!(app.history_picker.is_some());
        assert!(app.floating.is_some());
        assert_eq!(picker_query(&app), "");
    }

    #[test]
    fn picker_no_match_then_enter_is_noop() {
        let mut app = App::default().with_prompt_history(history_with(&["a", "b"]));
        type_line(&mut app, "draft");
        app.handle_key(ctrl('r'));
        type_line(&mut app, "zzz");
        assert!(app.history_picker.as_ref().unwrap().entries.is_empty());
        assert!(picker_lines(&app).is_empty());
        app.handle_key(press(KeyCode::Enter));
        assert!(app.history_picker.is_some());
        assert!(app.floating.is_some());
        assert_eq!(app.prompt, "draft");
    }

    #[test]
    fn picker_esc_after_query_keeps_prompt() {
        let mut app = App::default().with_prompt_history(history_with(&["a", "b"]));
        type_line(&mut app, "draft");
        app.handle_key(ctrl('r'));
        type_line(&mut app, "a");
        app.handle_key(press(KeyCode::Esc));
        assert!(app.floating.is_none());
        assert!(app.history_picker.is_none());
        assert_eq!(app.prompt, "draft");
    }

    #[test]
    fn picker_query_searches_beyond_ten_newest() {
        let mut prompts = vec!["needle".to_owned()];
        prompts.extend((0..11).map(|i| format!("other {i}")));
        let refs: Vec<&str> = prompts.iter().map(String::as_str).collect();
        let mut app = open_picker(&refs);
        type_line(&mut app, "needle");
        assert_eq!(app.history_picker.as_ref().unwrap().entries, vec!["needle"]);
        assert_eq!(picker_lines(&app), vec!["needle"]);
    }

    #[test]
    fn picker_query_caps_rows_at_ten() {
        let prompts: Vec<String> = (0..15).map(|i| format!("match {i}")).collect();
        let refs: Vec<&str> = prompts.iter().map(String::as_str).collect();
        let mut app = open_picker(&refs);
        type_line(&mut app, "match");
        assert_eq!(app.history_picker.as_ref().unwrap().entries.len(), 10);
        assert_eq!(picker_lines(&app).len(), 10);
    }

    #[test]
    fn picker_filter_resets_selection_and_scroll() {
        let mut app = open_picker(&["alpha", "bravo", "charlie"]);
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Down));
        if let Some((window, _)) = app.floating.as_mut() {
            window.scroll = 2;
        }
        type_line(&mut app, "a");
        assert_eq!(picker_selected(&app), 0);
        assert_eq!(app.floating.as_ref().unwrap().0.scroll, 0);
    }

    #[test]
    fn picker_enter_loads_filtered_selection() {
        let mut app = open_picker(&["alpha", "bravo", "charlie"]);
        type_line(&mut app, "ra");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "bravo");
        assert!(app.floating.is_none());
        assert!(app.history_picker.is_none());
    }

    #[test]
    fn picker_ignores_ctrl_chars_in_query() {
        let mut app = open_picker(&["alpha"]);
        app.handle_key(ctrl('r'));
        app.handle_key(ctrl('x'));
        assert_eq!(picker_query(&app), "");
        assert!(app.history_picker.is_some());
        assert_eq!(picker_lines(&app), vec!["alpha"]);
    }

    #[test]
    fn ctrl_c_quits_while_picker_open() {
        let mut app = open_picker(&["a"]);
        app.handle_key(ctrl('c'));
        assert!(app.should_quit);
    }

    #[test]
    fn ctrl_r_with_empty_history_shows_hint_and_no_picker() {
        let mut app = App::default();
        app.handle_key(ctrl('r'));
        assert!(app.floating.is_none());
        assert!(app.history_picker.is_none());
        assert_eq!(app.response, vec![NO_HISTORY_HINT.to_owned()]);
    }

    #[test]
    fn ctrl_r_ignored_when_prompt_not_focused() {
        let mut app = App::default().with_prompt_history(history_with(&["a"]));
        app.handle_key(alt('2'));
        app.handle_key(ctrl('r'));
        assert!(app.floating.is_none());
        assert_eq!(app.focus, Focus(1));
    }

    #[test]
    fn ctrl_r_works_while_busy() {
        let mut app = App::default().with_prompt_history(history_with(&["a"]));
        app.busy = true;
        app.handle_key(ctrl('r'));
        assert!(app.history_picker.is_some());
    }

    #[test]
    fn ctrl_r_does_nothing_while_help_or_picker_open() {
        let mut app = App::default().with_prompt_history(history_with(&["a", "b"]));
        app.handle_key(alt('h'));
        app.handle_key(ctrl('r'));
        assert_eq!(app.floating.as_ref().unwrap().0.title, "Help");
        assert!(app.history_picker.is_none());

        let mut app = open_picker(&["a", "b"]);
        app.handle_key(press(KeyCode::Down));
        app.handle_key(ctrl('r'));
        assert_eq!(app.floating.as_ref().unwrap().0.title, "History");
        assert_eq!(picker_selected(&app), 1);
    }

    #[test]
    fn ctrl_r_inserts_no_char_and_plain_r_types() {
        let mut app = App::default().with_prompt_history(history_with(&["a"]));
        type_line(&mut app, "ab");
        app.handle_key(ctrl('r'));
        app.handle_key(press(KeyCode::Esc));
        assert_eq!(app.prompt, "ab");
        type_line(&mut app, "r");
        assert_eq!(app.prompt, "abr");
    }

    #[test]
    fn help_lists_jobs_and_select_commands() {
        let mut app = App::default();
        app.handle_key(alt('h'));
        let (window, _) = app.floating.as_ref().expect("help open");
        let help = window.lines.join("\n");
        assert!(help.contains("/jobs\n"));
        assert!(help.contains("/select <job_id>...\n"));
    }

    #[test]
    fn help_lists_ctrl_r_history_picker() {
        let mut app = App::default();
        app.handle_key(alt('h'));
        let (window, _) = app.floating.as_ref().expect("help open");
        assert!(window.lines.join("\n").contains("Ctrl+R history picker"));
    }

    fn recall_app(prompts: &[&str]) -> App {
        App::default().with_prompt_history(history_with(prompts))
    }

    #[test]
    fn bare_up_loads_newest_then_older_and_clamps_at_oldest() {
        let mut app = recall_app(&["a", "b", "c"]);
        type_line(&mut app, "draft");
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "c");
        assert_eq!(app.cursor, 1);
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "b");
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "a");
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "a");
    }

    #[test]
    fn bare_down_walks_back_to_draft_then_is_noop() {
        let mut app = recall_app(&["a", "b"]);
        type_line(&mut app, "draft");
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "b");
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "draft");
        assert_eq!(app.cursor, 5);
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "draft");
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "b");
    }

    #[test]
    fn bare_recall_does_not_refresh_suggestions() {
        let mut app = recall_app(&["/query python"]);
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "/query python");
        assert!(app.suggestions.is_none());
    }

    #[test]
    fn up_down_with_suggestions_move_list_and_do_not_recall() {
        let mut app = recall_app(&["zzz"]);
        app.candidates = vec!["stats".to_owned(), "stash".to_owned()];
        type_line(&mut app, "/st");
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "/st");
        app.handle_key(press(KeyCode::Down));
        assert_eq!(selected(&app), Some(1));
        assert_eq!(app.prompt, "/st");
    }

    #[test]
    fn recall_reaches_every_stored_entry() {
        let mut app = recall_app(&[]);
        for i in 0..=crate::history::HISTORY_MAX {
            app.prompt_history.add(&format!("line {i}")).expect("add");
        }
        for _ in 0..crate::history::HISTORY_MAX {
            app.handle_key(press(KeyCode::Up));
        }
        assert_eq!(app.prompt, "line 1");
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "line 1");
    }

    #[test]
    fn typing_resets_recall() {
        let mut app = recall_app(&["a", "b"]);
        type_line(&mut app, "draft");
        app.handle_key(press(KeyCode::Up));
        type_line(&mut app, "x");
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "bx");
    }

    #[test]
    fn backspace_resets_recall() {
        let mut app = recall_app(&["a", "b"]);
        type_line(&mut app, "draft");
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Backspace));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "");
    }

    #[test]
    fn submit_resets_recall() {
        let mut app = recall_app(&["a", "b"]);
        type_line(&mut app, "draft");
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Enter));
        app.busy = false;
        app.take_pending();
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "");
    }

    #[test]
    fn picker_enter_and_esc_reset_recall() {
        let mut app = recall_app(&["a", "b", "c"]);
        type_line(&mut app, "draft");
        app.handle_key(press(KeyCode::Up));
        app.handle_key(ctrl('r'));
        app.handle_key(press(KeyCode::Down));
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "b");
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "b");

        let mut app = recall_app(&["a", "b", "c"]);
        type_line(&mut app, "draft");
        app.handle_key(press(KeyCode::Up));
        app.handle_key(ctrl('r'));
        app.handle_key(press(KeyCode::Esc));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "c");
    }

    #[test]
    fn cursor_and_vertical_moves_keep_recall_horizontal_do_not() {
        let mut app = recall_app(&["a", "b"]);
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Left));
        app.handle_key(press(KeyCode::Home));
        app.handle_key(press(KeyCode::End));
        app.handle_key(press(KeyCode::Right));
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "a");
    }

    #[test]
    fn startup_prefill_skips_duplicate_on_first_up() {
        let mut app = recall_app(&["a", "b", "c"]).with_prefilled_prompt();
        assert_eq!(app.prompt, "c");
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "b");
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "c");
    }

    #[test]
    fn duplicate_skip_with_single_entry_is_noop() {
        let mut app = recall_app(&["a"]).with_prefilled_prompt();
        app.handle_key(press(KeyCode::Up));
        assert_eq!(app.prompt, "a");
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "a");
    }

    #[test]
    fn empty_history_up_is_noop() {
        let mut app = App::default();
        type_line(&mut app, "x");
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "x");
        assert!(app.response.is_empty());
    }

    #[test]
    fn recall_ignored_when_prompt_not_focused() {
        let mut app = recall_app(&["a", "b"]);
        app.handle_key(alt('2'));
        app.handle_key(press(KeyCode::Up));
        app.handle_key(press(KeyCode::Down));
        assert_eq!(app.prompt, "");
        assert_eq!(app.focus, Focus(1));
    }
}

#[cfg(test)]
mod job_selector_tests {
    use super::*;
    use serde_json::json;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn listing_reply(jobs: &[&str], warnings: &[&str]) -> String {
        let jobs: Vec<Value> = jobs
            .iter()
            .map(|id| json!({"id": id, "title": "T", "company": "C", "location": "L", "status": "new"}))
            .collect();
        json!({"jobs": jobs, "warnings": warnings}).to_string()
    }

    fn listing_app() -> App {
        App {
            in_flight: Some(TOOL_LIST_JOBS),
            busy: true,
            ..App::default()
        }
    }

    fn open_with(ids: &[&str]) -> App {
        let mut app = listing_app();
        app.finish_call(Ok(listing_reply(ids, &[])));
        app
    }

    #[test]
    fn list_reply_opens_selector_with_rows() {
        let app = open_with(&["a", "b"]);
        let selector = app.selector.as_ref().expect("selector open");
        assert_eq!(selector.rows().len(), 2);
        assert!(!selector.confirm_armed());
    }

    #[test]
    fn space_enter_then_y_submits_selected_ids() {
        let mut app = open_with(&["a", "b"]);
        app.handle_key(key(KeyCode::Char(' ')));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.selector.as_ref().is_some_and(|s| s.confirm_armed()));
        app.handle_key(key(KeyCode::Char('y')));
        assert!(app.selector.is_none());
        assert_eq!(
            app.take_pending(),
            Some(Command::SelectJobs {
                ids: vec!["a".to_owned()]
            })
        );
    }

    #[test]
    fn second_enter_submits_like_y() {
        let mut app = open_with(&["a"]);
        app.handle_key(key(KeyCode::Char(' ')));
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Enter));
        assert!(app.selector.is_none());
        assert!(matches!(
            app.take_pending(),
            Some(Command::SelectJobs { .. })
        ));
    }

    #[test]
    fn n_and_esc_in_confirm_line_return_to_list_keeping_selection() {
        for dismiss in [KeyCode::Char('n'), KeyCode::Esc] {
            let mut app = open_with(&["a"]);
            app.handle_key(key(KeyCode::Char(' ')));
            app.handle_key(key(KeyCode::Enter));
            app.handle_key(key(dismiss));
            let selector = app.selector.as_ref().expect("still open");
            assert!(!selector.confirm_armed());
            assert!(selector.is_selected(0));
            assert!(app.take_pending().is_none());
        }
    }

    #[test]
    fn enter_without_selection_does_not_arm() {
        let mut app = open_with(&["a"]);
        app.handle_key(key(KeyCode::Enter));
        assert!(!app.selector.as_ref().is_some_and(|s| s.confirm_armed()));
    }

    #[test]
    fn esc_in_list_closes_without_submitting() {
        let mut app = open_with(&["a"]);
        app.handle_key(key(KeyCode::Char(' ')));
        app.handle_key(key(KeyCode::Esc));
        assert!(app.selector.is_none());
        assert!(app.take_pending().is_none());
    }

    #[test]
    fn empty_list_shows_message_and_warnings_without_selector() {
        let mut app = listing_app();
        app.finish_call(Ok(listing_reply(&[], &["data/work: Directory not found"])));
        assert!(app.selector.is_none());
        let lines: Vec<&str> = app.response.iter().map(String::as_str).collect();
        assert!(
            lines.contains(&"warning: data/work: Directory not found"),
            "{lines:?}"
        );
        assert!(lines.contains(&"no jobs in data/work"), "{lines:?}");
    }

    #[test]
    fn configured_jobs_chord_opens_selector_and_replaces_default() {
        let config: crate::config::Config = toml::from_str("[keys]\njobs = \"ctrl+k\"\n").unwrap();
        let mut app = App::default().with_focus_keys(&config.keys);
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::ALT));
        assert!(app.take_pending().is_none());
        app.handle_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::CONTROL));
        assert_eq!(app.take_pending(), Some(Command::ListJobs));
    }

    #[test]
    fn help_lists_job_selector_chord() {
        let mut app = App::default();
        app.handle_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT));
        let lines = &app.floating.as_ref().expect("help open").0.lines;
        assert!(
            lines.iter().any(|line| line == "Alt+j job selector"),
            "{lines:?}"
        );
    }

    #[test]
    fn submit_with_nothing_confirmable_keeps_overlay_open() {
        let mut app = open_with(&["a"]);
        app.handle_key(key(KeyCode::Enter));
        app.handle_key(key(KeyCode::Char('y')));
        assert!(app.selector.as_ref().is_some_and(|s| !s.confirm_armed()));
        assert!(app.take_pending().is_none());
        assert!(!app.busy);
    }

    #[test]
    fn alt_j_while_busy_queues_nothing() {
        let mut app = App {
            busy: true,
            in_flight: Some(TOOL_CRAWL_LIST),
            ..App::default()
        };
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::ALT));
        assert!(app.take_pending().is_none());
        assert_eq!(app.in_flight, Some(TOOL_CRAWL_LIST));
        assert!(app.busy);
    }

    #[test]
    fn alt_j_queues_list_jobs() {
        let mut app = App::default();
        app.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::ALT));
        assert_eq!(app.take_pending(), Some(Command::ListJobs));
        assert!(app.busy);
    }
}
