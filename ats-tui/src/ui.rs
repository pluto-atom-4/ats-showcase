use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{App, Focus};

const NARROW_WIDTH: u16 = 80;

pub fn draw(frame: &mut Frame, app: &App) {
    let [prompt, response, sessions] = pane_areas(frame.area());

    frame.render_widget(
        Paragraph::new(app.prompt.as_str()).block(pane_block("Prompt", app.focus == Focus::Prompt)),
        prompt,
    );
    frame.render_widget(response_pane(app), response);
    let session_text = if app.sessions.is_empty() {
        "(no sessions)".to_string()
    } else {
        app.sessions.join("\n")
    };
    frame.render_widget(
        Paragraph::new(session_text).block(pane_block("Sessions", app.focus == Focus::Sessions)),
        sessions,
    );
}

pub fn pane_areas(area: Rect) -> [Rect; 3] {
    if area.width < NARROW_WIDTH {
        Layout::vertical([
            Constraint::Percentage(40),
            Constraint::Percentage(40),
            Constraint::Percentage(20),
        ])
        .areas(area)
    } else {
        Layout::horizontal([
            Constraint::Percentage(30),
            Constraint::Percentage(50),
            Constraint::Percentage(20),
        ])
        .areas(area)
    }
}

fn response_pane(app: &App) -> Paragraph<'_> {
    Paragraph::new(app.response.join("\n"))
        .wrap(Wrap { trim: false })
        .block(pane_block("Response", app.focus == Focus::Response))
}

fn pane_block(title: &'static str, focused: bool) -> Block<'static> {
    let style = if focused {
        Style::new().fg(Color::Yellow)
    } else {
        Style::default()
    };
    Block::bordered().title(title).border_style(style)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::widgets::Widget;
    use ratatui::Terminal;

    fn render(app: &App, width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn row_text(buffer: &Buffer, y: u16) -> String {
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    #[test]
    fn wide_terminal_lays_out_three_columns() {
        let [a, b, c] = pane_areas(Rect::new(0, 0, 120, 30));
        assert_eq!((a.x, a.y, a.height), (0, 0, 30));
        assert_eq!(b.x, a.right());
        assert_eq!(c.x, b.right());
        assert_eq!((b.y, c.y), (0, 0));
        assert_eq!(c.right(), 120);
    }

    #[test]
    fn narrow_terminal_stacks_vertically() {
        let [a, b, c] = pane_areas(Rect::new(0, 0, 60, 30));
        assert_eq!((a.x, a.width, a.y), (0, 60, 0));
        assert_eq!(b.y, a.bottom());
        assert_eq!(c.y, b.bottom());
        assert_eq!((b.x, c.x), (0, 0));
    }

    #[test]
    fn width_79_stacks_and_80_is_wide() {
        let [_, b79, _] = pane_areas(Rect::new(0, 0, 79, 30));
        assert_eq!(b79.x, 0);
        let [_, b80, _] = pane_areas(Rect::new(0, 0, 80, 30));
        assert_ne!(b80.x, 0);
    }

    #[test]
    fn wide_render_shows_all_titles_on_top_row() {
        let buffer = render(&App::default(), 120, 30);
        let top = row_text(&buffer, 0);
        assert!(top.contains("Prompt"), "{top}");
        assert!(top.contains("Response"), "{top}");
        assert!(top.contains("Sessions"), "{top}");
    }

    #[test]
    fn narrow_render_shows_all_titles() {
        let buffer = render(&App::default(), 60, 30);
        let all: String = (0..30).map(|y| row_text(&buffer, y)).collect();
        for title in ["Prompt", "Response", "Sessions"] {
            assert!(all.contains(title), "missing {title}");
        }
    }

    #[test]
    fn focused_pane_border_is_highlighted() {
        let app = App {
            focus: Focus::Response,
            ..App::default()
        };
        let buffer = render(&app, 120, 30);
        let [prompt, response, _] = pane_areas(Rect::new(0, 0, 120, 30));
        assert_eq!(buffer[(response.x, response.y)].fg, Color::Yellow);
        assert_ne!(buffer[(prompt.x, prompt.y)].fg, Color::Yellow);
    }

    #[test]
    fn long_response_line_wraps_inside_narrow_pane() {
        let app = App {
            response: vec!["error: MCP handshake failed: connection close".to_string()],
            ..App::default()
        };
        let area = Rect::new(0, 0, 20, 6);
        let mut buffer = Buffer::empty(area);
        response_pane(&app).render(area, &mut buffer);
        let inner: String = (1..5).map(|y| row_text(&buffer, y)).collect();
        assert!(inner.contains("connection close"), "{inner}");
    }

    #[test]
    fn response_and_session_content_render() {
        let app = App {
            response: vec!["assessment line".to_string()],
            sessions: vec!["session-1".to_string()],
            ..App::default()
        };
        let buffer = render(&app, 120, 30);
        let all: String = (0..30).map(|y| row_text(&buffer, y)).collect();
        assert!(all.contains("assessment line"));
        assert!(all.contains("session-1"));
    }
}
