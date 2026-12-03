use std::collections::HashMap;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{App, Focus, PaneDef, PANES};

const NARROW_WIDTH: u16 = 80;

pub fn draw(frame: &mut Frame, app: &App) {
    let areas = pane_areas(frame.area(), PANES);
    for (index, pane) in PANES.iter().enumerate() {
        let focused = app.focus == Focus(index);
        frame.render_widget(
            pane_body(app, pane.id).block(pane_block(pane.title, focused)),
            areas[pane.id],
        );
    }
}

pub fn pane_areas(area: Rect, panes: &[PaneDef]) -> HashMap<&'static str, Rect> {
    let wide = area.width >= NARROW_WIDTH;
    let constraints = split_constraints(panes.len(), wide);
    let layout = if wide {
        Layout::horizontal(constraints)
    } else {
        Layout::vertical(constraints)
    };
    panes
        .iter()
        .map(|pane| pane.id)
        .zip(layout.split(area).iter().copied())
        .collect()
}

fn split_constraints(count: usize, wide: bool) -> Vec<Constraint> {
    match (count, wide) {
        (3, true) => vec![
            Constraint::Percentage(30),
            Constraint::Percentage(50),
            Constraint::Percentage(20),
        ],
        (3, false) => vec![
            Constraint::Percentage(40),
            Constraint::Percentage(40),
            Constraint::Percentage(20),
        ],
        _ => vec![Constraint::Ratio(1, count.max(1) as u32); count],
    }
}

fn pane_body<'a>(app: &'a App, id: &str) -> Paragraph<'a> {
    match id {
        "prompt" => prompt_body(app),
        "response" => Paragraph::new(app.response.join("\n")).wrap(Wrap { trim: false }),
        "sessions" if app.sessions.is_empty() => Paragraph::new("(no sessions)"),
        "sessions" => Paragraph::new(app.sessions.join("\n")),
        // ids must match PANES entries; an unknown id renders blank
        _ => Paragraph::new(""),
    }
}

// The input line comes first so list rows that overflow the pane are clipped, never the input.
fn prompt_body(app: &App) -> Paragraph<'_> {
    let mut lines = vec![Line::from(app.prompt.as_str())];
    if let Some(list) = &app.suggestions {
        lines.extend(list.matches.iter().enumerate().map(|(row, m)| {
            suggestion_line(
                &app.candidates[m.index],
                &m.highlights,
                row == list.selected,
            )
        }));
    }
    Paragraph::new(lines)
}

fn suggestion_line(candidate: &str, highlights: &[usize], selected: bool) -> Line<'static> {
    let marker = if selected { "> " } else { "  " };
    let mut spans = vec![Span::raw(marker)];
    spans.extend(candidate.chars().enumerate().map(|(i, c)| {
        let style = if highlights.contains(&i) {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        Span::styled(c.to_string(), style)
    }));
    Line::from(spans)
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

    fn default_areas(width: u16, height: u16) -> [Rect; 3] {
        let areas = pane_areas(Rect::new(0, 0, width, height), PANES);
        ["prompt", "response", "sessions"].map(|id| areas[id])
    }

    #[test]
    fn wide_terminal_lays_out_three_columns() {
        let [a, b, c] = default_areas(120, 30);
        assert_eq!((a.x, a.y, a.height), (0, 0, 30));
        assert_eq!(b.x, a.right());
        assert_eq!(c.x, b.right());
        assert_eq!((b.y, c.y), (0, 0));
        assert_eq!(c.right(), 120);
    }

    #[test]
    fn narrow_terminal_stacks_vertically() {
        let [a, b, c] = default_areas(60, 30);
        assert_eq!((a.x, a.width, a.y), (0, 60, 0));
        assert_eq!(b.y, a.bottom());
        assert_eq!(c.y, b.bottom());
        assert_eq!((b.x, c.x), (0, 0));
    }

    #[test]
    fn width_79_stacks_and_80_is_wide() {
        let [_, b79, _] = default_areas(79, 30);
        assert_eq!(b79.x, 0);
        let [_, b80, _] = default_areas(80, 30);
        assert_ne!(b80.x, 0);
    }

    #[test]
    fn default_panes_keep_exact_geometry_at_79_and_80() {
        assert_eq!(
            default_areas(79, 30),
            [
                Rect::new(0, 0, 79, 12),
                Rect::new(0, 12, 79, 12),
                Rect::new(0, 24, 79, 6),
            ]
        );
        assert_eq!(
            default_areas(80, 30),
            [
                Rect::new(0, 0, 24, 30),
                Rect::new(24, 0, 40, 30),
                Rect::new(64, 0, 16, 30),
            ]
        );
    }

    #[test]
    fn four_pane_list_gets_even_split_keyed_by_id() {
        const FOUR: &[PaneDef] = &[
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
            PaneDef {
                id: "notes",
                title: "Notes",
            },
        ];
        let areas = pane_areas(Rect::new(0, 0, 120, 30), FOUR);
        assert_eq!(areas.len(), 4);
        assert_eq!(areas["notes"], Rect::new(90, 0, 30, 30));
        assert_eq!(areas["prompt"], Rect::new(0, 0, 30, 30));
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
            focus: Focus(1),
            ..App::default()
        };
        let buffer = render(&app, 120, 30);
        let [prompt, response, _] = default_areas(120, 30);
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
        pane_body(&app, "response")
            .block(pane_block("Response", false))
            .render(area, &mut buffer);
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

    fn prompt_app(prompt: &str) -> App {
        let mut app = App {
            prompt: prompt.to_owned(),
            ..App::default()
        };
        app.refresh_suggestions();
        app
    }

    #[test]
    fn narrow_prompt_pane_shows_suggestion_with_marker() {
        let app = prompt_app("qu");
        let area = Rect::new(0, 0, 20, 6);
        let mut buffer = Buffer::empty(area);
        pane_body(&app, "prompt")
            .block(pane_block("Prompt", true))
            .render(area, &mut buffer);
        assert!(row_text(&buffer, 1).starts_with("│qu"));
        assert!(
            row_text(&buffer, 2).contains("> query"),
            "{}",
            row_text(&buffer, 2)
        );
        assert!(buffer[(3, 2)].modifier.contains(Modifier::BOLD));
        assert!(!(1..5).any(|y| row_text(&buffer, y).contains("stats")));
    }

    #[test]
    fn one_row_prompt_pane_draws_input_and_no_list_row() {
        let app = prompt_app("qu");
        let area = Rect::new(0, 0, 20, 3);
        let mut buffer = Buffer::empty(area);
        pane_body(&app, "prompt")
            .block(pane_block("Prompt", false))
            .render(area, &mut buffer);
        assert!(row_text(&buffer, 1).starts_with("│qu"));
        assert!(!row_text(&buffer, 1).contains("query"));
        assert!(!row_text(&buffer, 2).contains("query"));
    }
}
