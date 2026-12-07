use std::fs::OpenOptions;
use std::io;
use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use log::{Level, LevelFilter};

pub trait KeyLog {
    fn record(&mut self, key: &KeyEvent);
}

#[derive(Default)]
pub struct NoKeyLog;

impl KeyLog for NoKeyLog {
    fn record(&mut self, _key: &KeyEvent) {}
}

/// Sends each press to the global `log` logger that `install_file_logger` sets up.
pub struct FileKeyLog;

impl KeyLog for FileKeyLog {
    fn record(&mut self, key: &KeyEvent) {
        log::debug!(target: "ats_tui::app", "key {}", describe(key));
    }
}

/// Typed characters are redacted to `Char(_)` so the log never holds typed text.
pub fn describe(key: &KeyEvent) -> String {
    let code = match key.code {
        KeyCode::Char(_) => "Char(_)".to_owned(),
        other => format!("{other:?}"),
    };
    format!("code={code} mods={}", describe_modifiers(key.modifiers))
}

fn describe_modifiers(modifiers: KeyModifiers) -> String {
    if modifiers.is_empty() {
        return "NONE".to_owned();
    }
    modifiers
        .iter_names()
        .map(|(name, _)| name)
        .collect::<Vec<_>>()
        .join("|")
}

fn file_dispatch(path: &Path, level: LevelFilter) -> io::Result<fern::Dispatch> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    Ok(fern::Dispatch::new()
        .format(|out, message, record| {
            out.finish(format_args!(
                "[{} {} {}] {}",
                chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ"),
                record.level(),
                record.target(),
                message
            ))
        })
        .level(LevelFilter::Off)
        .level_for("ats_tui", level)
        .chain(file))
}

/// Appends to `path` and installs the global logger; a file that fails to open installs nothing.
pub fn install_file_logger(path: &Path, level: LevelFilter) -> io::Result<()> {
    file_dispatch(path, level)?
        .apply()
        .map_err(io::Error::other)
}

fn logs_key_presses(level: LevelFilter) -> bool {
    level >= LevelFilter::Debug
}

/// Picks the key log for `[log].level`: records only at debug and trace.
pub fn for_level(level: LevelFilter) -> Box<dyn KeyLog> {
    if logs_key_presses(level) {
        Box::new(FileKeyLog)
    } else {
        Box::new(NoKeyLog)
    }
}

/// Writes one record from the MCP server; `target` is the bare envelope target.
pub fn write_record(level: Level, target: &str, message: &str, fields: &[(&str, &str)]) {
    let (target, line) = record_line(target, message, fields);
    log::log!(target: target.as_str(), level, "{line}");
}

fn record_line(bare: &str, message: &str, fields: &[(&str, &str)]) -> (String, String) {
    let fields: String = fields.iter().map(|(k, v)| format!(" {k}={v}")).collect();
    (record_target(bare), format!("{message}{fields}"))
}

fn record_target(bare: &str) -> String {
    format!("ats_tui::{bare}")
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crossterm::event::{KeyEventKind, KeyEventState};

    use super::*;
    use crate::app::App;

    #[derive(Clone, Default)]
    struct Spy(Rc<RefCell<Vec<KeyEvent>>>);

    impl KeyLog for Spy {
        fn record(&mut self, key: &KeyEvent) {
            self.0.borrow_mut().push(*key);
        }
    }

    fn with_kind(code: KeyCode, modifiers: KeyModifiers, kind: KeyEventKind) -> KeyEvent {
        KeyEvent {
            code,
            modifiers,
            kind,
            state: KeyEventState::NONE,
        }
    }

    fn spy_app() -> (App, Spy) {
        let spy = Spy::default();
        let app = App::default().with_key_log(Box::new(spy.clone()));
        (app, spy)
    }

    #[test]
    fn typed_char_is_redacted_and_keeps_modifiers() {
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT);
        assert_eq!(describe(&key), "code=Char(_) mods=ALT");
    }

    #[test]
    fn named_keys_log_by_name() {
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(describe(&enter), "code=Enter mods=NONE");
        let f5 = KeyEvent::new(KeyCode::F(5), KeyModifiers::NONE);
        assert_eq!(describe(&f5), "code=F(5) mods=NONE");
        let up = KeyEvent::new(KeyCode::Up, KeyModifiers::CONTROL | KeyModifiers::SHIFT);
        assert_eq!(describe(&up), "code=Up mods=SHIFT|CONTROL");
    }

    #[test]
    fn app_logs_press_only() {
        let (mut app, spy) = spy_app();
        for kind in [
            KeyEventKind::Press,
            KeyEventKind::Repeat,
            KeyEventKind::Release,
        ] {
            app.handle_key(with_kind(KeyCode::Char('a'), KeyModifiers::NONE, kind));
        }
        assert_eq!(spy.0.borrow().len(), 1);
    }

    #[test]
    fn app_logs_press_while_floating_window_is_open() {
        let (mut app, spy) = spy_app();
        app.open_floating("Help", "text");
        app.handle_key(KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE));
        assert_eq!(spy.0.borrow().len(), 1);
        assert!(app.floating.is_some());
    }

    #[test]
    fn app_logs_ctrl_c_before_quit() {
        let (mut app, spy) = spy_app();
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
        assert_eq!(spy.0.borrow().len(), 1);
    }

    #[test]
    fn default_app_key_log_is_noop_and_keys_still_type() {
        let mut app = App::default();
        app.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE));
        assert_eq!(app.prompt, "a");
    }

    #[test]
    fn open_failure_returns_error_for_missing_dir_and_directory_path() {
        let dir = std::env::temp_dir();
        assert!(install_file_logger(&dir, LevelFilter::Debug).is_err());
        let missing = dir.join("ats-tui-no-such-dir-keylog").join("keys.log");
        assert!(install_file_logger(&missing, LevelFilter::Debug).is_err());
    }

    #[test]
    fn key_presses_logged_only_at_debug_or_trace() {
        assert!(!logs_key_presses(LevelFilter::Off));
        assert!(!logs_key_presses(LevelFilter::Error));
        assert!(!logs_key_presses(LevelFilter::Warn));
        assert!(!logs_key_presses(LevelFilter::Info));
        assert!(logs_key_presses(LevelFilter::Debug));
        assert!(logs_key_presses(LevelFilter::Trace));
    }

    #[test]
    fn file_filter_passes_key_press_only_at_debug_or_trace() {
        let dir = std::env::temp_dir().join(format!("ats-tui-keylog-gate-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.log");
        for (level, debug, trace) in [
            (LevelFilter::Info, false, false),
            (LevelFilter::Debug, true, false),
            (LevelFilter::Trace, true, true),
        ] {
            let (_, logger) = file_dispatch(&path, level).unwrap().into_log();
            let debug_meta = log::Metadata::builder()
                .level(Level::Debug)
                .target("ats_tui::app")
                .build();
            let trace_meta = log::Metadata::builder()
                .level(Level::Trace)
                .target("ats_tui::app")
                .build();
            assert_eq!(logger.enabled(&debug_meta), debug, "{level:?} debug");
            assert_eq!(logger.enabled(&trace_meta), trace, "{level:?} trace");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn info_outcome_record_is_one_info_line_without_path() {
        let dir =
            std::env::temp_dir().join(format!("ats-tui-keylog-info-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.log");
        let (_, logger) = file_dispatch(&path, LevelFilter::Trace).unwrap().into_log();
        let (target, line) = record_line("mcp", "get_stats", &[("outcome", "ok")]);
        logger.log(
            &log::Record::builder()
                .level(Level::Info)
                .target(&target)
                .args(format_args!("{line}"))
                .build(),
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 1, "{text}");
        let written = text.lines().next().unwrap();
        assert!(
            written.ends_with("INFO ats_tui::mcp] get_stats outcome=ok"),
            "{written}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trace_python_record_is_written_at_trace_level() {
        let dir =
            std::env::temp_dir().join(format!("ats-tui-keylog-trace-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.log");
        let (_, logger) = file_dispatch(&path, LevelFilter::Trace).unwrap().into_log();
        let trace_meta = log::Metadata::builder()
            .level(Level::Trace)
            .target("ats_tui::mcp::python")
            .build();
        assert!(logger.enabled(&trace_meta));
        let (target, line) = record_line("mcp::python", "solve step", &[]);
        logger.log(
            &log::Record::builder()
                .level(Level::Trace)
                .target(&target)
                .args(format_args!("{line}"))
                .build(),
        );
        let text = std::fs::read_to_string(&path).unwrap();
        let written = text.lines().next().expect("one line");
        assert!(
            written.ends_with("TRACE ats_tui::mcp::python] solve step"),
            "{written}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn record_target_prefixes_bare_envelope_target() {
        assert_eq!(record_target("mcp"), "ats_tui::mcp");
        assert_eq!(record_target("mcp::python"), "ats_tui::mcp::python");
    }

    #[test]
    fn file_logger_writes_redacted_press_line_only() {
        let dir = std::env::temp_dir().join(format!("ats-tui-keylog-on-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.log");
        install_file_logger(&path, LevelFilter::Debug).unwrap();
        let mut key_log = FileKeyLog;
        key_log.record(&KeyEvent::new(KeyCode::Char('x'), KeyModifiers::ALT));
        let text = std::fs::read_to_string(&path).unwrap();
        let line = text.lines().next().expect("one line");
        assert!(line.starts_with('['), "{line}");
        assert!(
            line.ends_with("DEBUG ats_tui::app] key code=Char(_) mods=ALT"),
            "{line}"
        );
        assert_eq!(text.lines().count(), 1, "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn info_level_key_logger_is_noop() {
        let dir = std::env::temp_dir().join(format!("ats-tui-keylog-info-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.log");
        let (_, logger) = file_dispatch(&path, LevelFilter::Info).unwrap().into_log();
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let mut key_log = for_level(LevelFilter::Info);
        key_log.record(&key);
        logger.log(
            &log::Record::builder()
                .level(Level::Debug)
                .target("ats_tui::app")
                .args(format_args!("key {}", describe(&key)))
                .build(),
        );
        assert!(!path.exists() || std::fs::read_to_string(&path).unwrap().is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
