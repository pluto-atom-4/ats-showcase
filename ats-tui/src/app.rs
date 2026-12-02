use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

const USAGE_HINT: &str = "usage: stats | query <keyword> [min_score]";

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Stats,
    Query { keyword: String, min_score: i64 },
    Usage,
}

pub fn parse_command(input: &str) -> Command {
    let mut parts = input.split_whitespace();
    let word = parts.next().map(str::to_ascii_lowercase);
    match word.as_deref() {
        Some("stats") if parts.next().is_none() => Command::Stats,
        Some("query") => parse_query(&parts.collect::<Vec<_>>()),
        _ => Command::Usage,
    }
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

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    #[default]
    Prompt,
    Response,
    Sessions,
}

impl Focus {
    fn next(self) -> Self {
        match self {
            Focus::Prompt => Focus::Response,
            Focus::Response => Focus::Sessions,
            Focus::Sessions => Focus::Prompt,
        }
    }
}

#[derive(Debug, Default)]
pub struct App {
    pub focus: Focus,
    pub prompt: String,
    pub response: Vec<String>,
    pub sessions: Vec<String>,
    pub should_quit: bool,
    pub pending: Option<Command>,
}

impl App {
    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('c') {
            self.should_quit = true;
            return;
        }
        match key.code {
            KeyCode::Tab => self.focus = self.focus.next(),
            // Prompt focus owns `q` so it can be typed into the prompt.
            KeyCode::Char('q') if self.focus != Focus::Prompt => self.should_quit = true,
            KeyCode::Enter if self.focus == Focus::Prompt => self.submit(),
            KeyCode::Char(c) if self.focus == Focus::Prompt && !ctrl => self.prompt.push(c),
            KeyCode::Backspace if self.focus == Focus::Prompt => {
                self.prompt.pop();
            }
            _ => {}
        }
    }

    /// Takes the command queued by Enter so the caller can run it.
    pub fn take_pending(&mut self) -> Option<Command> {
        self.pending.take()
    }

    fn submit(&mut self) {
        let line = std::mem::take(&mut self.prompt);
        self.response.push(format!("> {line}"));
        let command = parse_command(&line);
        if command == Command::Usage {
            self.response.push(USAGE_HINT.to_owned());
        }
        self.pending = Some(command);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    #[test]
    fn tab_cycles_focus_prompt_response_sessions() {
        let mut app = App::default();
        assert_eq!(app.focus, Focus::Prompt);
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Response);
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Sessions);
        app.handle_key(press(KeyCode::Tab));
        assert_eq!(app.focus, Focus::Prompt);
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
    fn chars_and_backspace_ignored_when_prompt_unfocused() {
        let mut app = App::default();
        app.prompt = "abc".to_string();
        app.handle_key(press(KeyCode::Tab));
        app.handle_key(press(KeyCode::Char('x')));
        app.handle_key(press(KeyCode::Backspace));
        assert_eq!(app.prompt, "abc");
        assert!(!app.should_quit);
    }

    #[test]
    fn q_is_typed_into_prompt_and_does_not_quit() {
        let mut app = App::default();
        app.handle_key(press(KeyCode::Char('q')));
        assert_eq!(app.prompt, "q");
        assert!(!app.should_quit);
    }

    #[test]
    fn q_quits_when_prompt_unfocused() {
        let mut app = App::default();
        app.handle_key(press(KeyCode::Tab));
        app.handle_key(press(KeyCode::Char('q')));
        assert!(app.should_quit);
        assert_eq!(app.prompt, "");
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
        assert_eq!(parse_command("stats"), Command::Stats);
        assert_eq!(parse_command("  STATS  "), Command::Stats);
        assert_eq!(parse_command("Stats"), Command::Stats);
    }

    #[test]
    fn parse_query_defaults_min_score_to_zero() {
        assert_eq!(
            parse_command("query python"),
            Command::Query {
                keyword: "python".to_owned(),
                min_score: 0
            }
        );
    }

    #[test]
    fn parse_query_reads_min_score() {
        assert_eq!(
            parse_command("QUERY  rust   75 "),
            Command::Query {
                keyword: "rust".to_owned(),
                min_score: 75
            }
        );
    }

    #[test]
    fn parse_query_rejects_bad_arguments() {
        assert_eq!(parse_command("query"), Command::Usage);
        assert_eq!(parse_command("query python abc"), Command::Usage);
        assert_eq!(parse_command("query python -5"), Command::Usage);
        assert_eq!(parse_command("query python 5 extra"), Command::Usage);
    }

    #[test]
    fn parse_unknown_and_empty_input_is_usage() {
        assert_eq!(parse_command(""), Command::Usage);
        assert_eq!(parse_command("   "), Command::Usage);
        assert_eq!(parse_command("stats now"), Command::Usage);
        assert_eq!(parse_command("assess cv.json"), Command::Usage);
    }

    #[test]
    fn enter_in_prompt_queues_command_and_clears_prompt() {
        let mut app = App::default();
        type_line(&mut app, "stats");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "");
        assert_eq!(app.response, vec!["> stats".to_owned()]);
        assert_eq!(app.take_pending(), Some(Command::Stats));
        assert_eq!(app.take_pending(), None);
    }

    #[test]
    fn enter_with_unknown_input_shows_usage_hint() {
        let mut app = App::default();
        type_line(&mut app, "bogus");
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(
            app.response,
            vec![
                "> bogus".to_owned(),
                "usage: stats | query <keyword> [min_score]".to_owned()
            ]
        );
        assert_eq!(app.take_pending(), Some(Command::Usage));
    }

    #[test]
    fn enter_outside_prompt_is_ignored() {
        let mut app = App::default();
        app.prompt = "stats".to_owned();
        app.handle_key(press(KeyCode::Tab));
        app.handle_key(press(KeyCode::Enter));
        assert_eq!(app.prompt, "stats");
        assert!(app.response.is_empty());
        assert_eq!(app.take_pending(), None);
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
}
