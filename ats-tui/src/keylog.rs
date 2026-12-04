use std::fs::OpenOptions;
use std::io;
use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use log::LevelFilter;

use crate::config::DebugConfig;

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

/// Appends to `path` and installs the global logger; a file that fails to open installs nothing.
pub fn install_file_logger(path: &Path) -> io::Result<()> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    fern::Dispatch::new()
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
        .level_for("ats_tui", LevelFilter::Debug)
        .chain(file)
        .apply()
        .map_err(io::Error::other)
}

/// Picks the key log for `[debug]`: a no-op unless `log_keys` is set and the file opens.
pub fn for_config(debug: &DebugConfig, root: &Path) -> Box<dyn KeyLog> {
    if !debug.log_keys {
        return Box::new(NoKeyLog);
    }
    let path = debug.log_file(root);
    match install_file_logger(&path) {
        Ok(()) => Box::new(FileKeyLog),
        Err(err) => {
            eprintln!("warning: cannot open key log {}: {err}", path.display());
            Box::new(NoKeyLog)
        }
    }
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
        assert!(install_file_logger(&dir).is_err());
        let missing = dir.join("ats-tui-no-such-dir-keylog").join("keys.log");
        assert!(install_file_logger(&missing).is_err());
        let config = DebugConfig {
            log_keys: true,
            log_path: Some(missing.display().to_string()),
        };
        let _ = for_config(&config, &dir);
    }

    #[test]
    fn file_logger_writes_redacted_press_line_only() {
        let dir = std::env::temp_dir().join(format!("ats-tui-keylog-on-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.log");
        install_file_logger(&path).unwrap();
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
    fn log_keys_off_creates_no_file() {
        let dir = std::env::temp_dir().join(format!("ats-tui-keylog-off-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("keys.log");
        let config = DebugConfig {
            log_keys: false,
            log_path: Some(path.display().to_string()),
        };
        let _ = for_config(&config, &dir);
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
