use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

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
            KeyCode::Char(c) if self.focus == Focus::Prompt && !ctrl => self.prompt.push(c),
            KeyCode::Backspace if self.focus == Focus::Prompt => {
                self.prompt.pop();
            }
            _ => {}
        }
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
