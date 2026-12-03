use std::collections::HashMap;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{App, FloatingWindow, Focus, PANES};
use crate::config::{Cell, Direction, LayoutSection, Node};

const NARROW_WIDTH: u16 = 80;

pub fn draw(frame: &mut Frame, app: &App) {
    let areas = pane_areas(frame.area(), &app.layout);
    for (index, pane) in PANES.iter().enumerate() {
        let focused = app.focus == Focus(index);
        frame.render_widget(
            pane_body(app, pane.id).block(pane_block(pane.title, focused)),
            areas[pane.id],
        );
    }
    if let Some((window, _)) = &app.floating {
        draw_floating(frame, window, floating_area(frame.area()));
    }
}

pub fn floating_area(area: Rect) -> Rect {
    let width = area.width.saturating_mul(70) / 100;
    let height = area.height.saturating_mul(70) / 100;
    let x = area.x.saturating_add(area.width.saturating_sub(width) / 2);
    let y = area
        .y
        .saturating_add(area.height.saturating_sub(height) / 2);
    Rect::new(x, y, width, height)
}

fn draw_floating(frame: &mut Frame, window: &FloatingWindow, area: Rect) {
    let block = Block::bordered().title(window.title.as_str());
    let visible = block.inner(area).height;
    let content = u16::try_from(window.lines.len()).unwrap_or(u16::MAX);
    let scroll = window.scroll.min(content.saturating_sub(visible));
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(window.lines.join("\n"))
            .scroll((scroll, 0))
            .block(block),
        area,
    );
}

/// Below `NARROW_WIDTH` a pair layout or a flat layout without direction uses the fixed narrow stack.
pub fn pane_areas(area: Rect, layout: &LayoutSection) -> HashMap<&'static str, Rect> {
    let has_pair = layout
        .panes
        .iter()
        .any(|cell| matches!(cell.node, Node::Group(_)));
    let narrow = area.width < NARROW_WIDTH;
    if narrow && (has_pair || layout.direction.is_none()) {
        return narrow_stack(area);
    }
    let mut areas = HashMap::new();
    split_cells(
        area,
        layout.direction.unwrap_or(Direction::Horizontal),
        &layout.panes,
        &mut areas,
    );
    areas
}

fn narrow_stack(area: Rect) -> HashMap<&'static str, Rect> {
    let rects = Layout::vertical([
        Constraint::Percentage(40),
        Constraint::Percentage(40),
        Constraint::Percentage(20),
    ])
    .split(area);
    ["prompt", "response", "sessions"]
        .into_iter()
        .zip(rects.iter().copied())
        .collect()
}

fn split_cells(
    area: Rect,
    direction: Direction,
    cells: &[Cell],
    out: &mut HashMap<&'static str, Rect>,
) {
    let constraints = cells.iter().map(|cell| Constraint::Percentage(cell.size));
    let layout = match direction {
        Direction::Horizontal => Layout::horizontal(constraints),
        Direction::Vertical => Layout::vertical(constraints),
    };
    for (cell, rect) in cells.iter().zip(layout.split(area).iter()) {
        match &cell.node {
            Node::Pane(id) => {
                out.insert(*id, *rect);
            }
            Node::Group(children) => split_cells(*rect, Direction::Vertical, children, out),
        }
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
    use crate::config::Config;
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
        let layout = LayoutSection::builtin();
        let areas = pane_areas(Rect::new(0, 0, width, height), &layout);
        ["prompt", "response", "sessions"].map(|id| areas[id])
    }

    fn layout_from(body: &str) -> LayoutSection {
        toml::from_str::<Config>(body)
            .expect("valid layout")
            .into_layout()
    }

    const PAIR: &str = r#"
[layout]
direction = "horizontal"
panes = [
  { name = "sessions", size = 25 },
  { size = 75, panes = [
    { name = "response", size = 85 },
    { name = "prompt", size = 15 },
  ] },
]
"#;

    const FLAT_50_30_20: &str = r#"
[layout]
panes = [
  { name = "prompt", size = 50 },
  { name = "response", size = 30 },
  { name = "sessions", size = 20 },
]
"#;

    fn with_direction(direction: &str) -> String {
        FLAT_50_30_20.replace(
            "[layout]",
            &format!("[layout]\ndirection = \"{direction}\""),
        )
    }

    #[test]
    fn pair_shape_at_wide_width_puts_sessions_left_and_pair_right() {
        let areas = pane_areas(Rect::new(0, 0, 120, 30), &layout_from(PAIR));
        assert_eq!(areas["sessions"], Rect::new(0, 0, 30, 30));
        let (response, prompt) = (areas["response"], areas["prompt"]);
        assert_eq!((response.x, response.width), (30, 90));
        assert_eq!((prompt.x, prompt.width), (30, 90));
        assert_eq!((response.y, prompt.bottom()), (0, 30));
        assert_eq!(response.bottom(), prompt.y);
    }

    #[test]
    fn pair_shape_at_79_uses_narrow_stack() {
        let areas = pane_areas(Rect::new(0, 0, 79, 30), &layout_from(PAIR));
        assert_eq!(areas["prompt"], Rect::new(0, 0, 79, 12));
        assert_eq!(areas["response"], Rect::new(0, 12, 79, 12));
        assert_eq!(areas["sessions"], Rect::new(0, 24, 79, 6));
    }

    #[test]
    fn pair_shape_at_80_uses_configured_sizes() {
        let areas = pane_areas(Rect::new(0, 0, 80, 30), &layout_from(PAIR));
        assert_eq!(areas["sessions"], Rect::new(0, 0, 20, 30));
        assert_eq!(areas["response"].x, 20);
    }

    #[test]
    fn direction_override_vertical_on_wide_terminal() {
        let areas = pane_areas(
            Rect::new(0, 0, 120, 30),
            &layout_from(&with_direction("vertical")),
        );
        assert_eq!(areas["prompt"], Rect::new(0, 0, 120, 15));
        assert_eq!(areas["response"], Rect::new(0, 15, 120, 9));
        assert_eq!(areas["sessions"], Rect::new(0, 24, 120, 6));
    }

    #[test]
    fn direction_override_horizontal_on_narrow_terminal() {
        let areas = pane_areas(
            Rect::new(0, 0, 60, 30),
            &layout_from(&with_direction("horizontal")),
        );
        assert_eq!(areas["prompt"], Rect::new(0, 0, 30, 30));
        assert_eq!(areas["response"], Rect::new(30, 0, 18, 30));
        assert_eq!(areas["sessions"], Rect::new(48, 0, 12, 30));
    }

    #[test]
    fn flat_without_direction_keeps_width_auto_switch() {
        let layout = layout_from(FLAT_50_30_20);
        let narrow = pane_areas(Rect::new(0, 0, 79, 30), &layout);
        assert_eq!(narrow["prompt"], Rect::new(0, 0, 79, 12));
        let wide = pane_areas(Rect::new(0, 0, 80, 30), &layout);
        assert_eq!(wide["prompt"], Rect::new(0, 0, 40, 30));
        assert_eq!(wide["sessions"], Rect::new(64, 0, 16, 30));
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

    #[test]
    fn floating_area_is_centered_seventy_percent() {
        assert_eq!(
            floating_area(Rect::new(0, 0, 100, 50)),
            Rect::new(15, 7, 70, 35)
        );
    }

    #[test]
    fn floating_area_narrow_and_tiny_rects_do_not_panic() {
        assert_eq!(
            floating_area(Rect::new(0, 0, 10, 10)),
            Rect::new(1, 1, 7, 7)
        );
        assert_eq!(floating_area(Rect::new(0, 0, 3, 40)).width, 2);
        assert_eq!(floating_area(Rect::new(0, 0, 0, 0)), Rect::new(0, 0, 0, 0));
        assert_eq!(floating_area(Rect::new(0, 0, 1, 1)), Rect::new(0, 0, 0, 0));
        let huge = floating_area(Rect::new(u16::MAX, u16::MAX, u16::MAX, u16::MAX));
        assert!(huge.width <= u16::MAX && huge.height <= u16::MAX);
    }

    fn area_row(buffer: &Buffer, area: Rect, y: u16) -> String {
        (area.x..area.right())
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    fn floating_app(lines: &[String]) -> App {
        let mut app = App {
            response: (0..20).map(|i| format!("resp {i:02}")).collect(),
            ..App::default()
        };
        app.open_floating("Demo", &lines.join("\n"));
        app
    }

    #[test]
    fn floating_draw_shows_title_and_first_line_and_clears_panes() {
        let app = floating_app(&["first line".to_string()]);
        let area = floating_area(Rect::new(0, 0, 120, 30));
        let buffer = render(&app, 120, 30);
        assert!(area_row(&buffer, area, area.y).contains("Demo"));
        assert!(area_row(&buffer, area, area.y + 1).contains("first line"));
        for y in (area.y + 2)..(area.bottom() - 1) {
            let interior: String = (area.x + 1..area.right() - 1)
                .map(|x| buffer[(x, y)].symbol())
                .collect();
            assert!(interior.trim().is_empty(), "row {y}: {interior:?}");
        }
    }

    #[test]
    fn floating_scroll_is_clamped_at_render_time() {
        let lines: Vec<String> = (0..30).map(|i| format!("line {i:02}")).collect();
        let mut app = floating_app(&lines);
        app.floating.as_mut().unwrap().0.scroll = 100;
        let area = floating_area(Rect::new(0, 0, 120, 30));
        let buffer = render(&app, 120, 30);
        let first = area_row(&buffer, area, area.y + 1);
        assert!(first.contains("line 11"), "{first}");
        let last = area_row(&buffer, area, area.bottom() - 2);
        assert!(last.contains("line 29"), "{last}");
    }

    #[test]
    fn floating_draw_on_tiny_terminal_does_not_panic() {
        let app = floating_app(&["x".to_string()]);
        let _ = render(&app, 3, 3);
    }
}
