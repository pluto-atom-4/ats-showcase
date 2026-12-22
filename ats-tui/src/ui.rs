use std::collections::HashMap;
use std::ops::Range;

use crossterm::event::MouseEventKind;
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders as RatatuiBorders, Clear, Paragraph, Wrap};
use ratatui::Frame;

use crate::app::{App, FloatingWindow, Focus, PANES, PROMPT_FOCUS};
use crate::config::{Borders, Cell, Direction, LayoutSection, Node};
use crate::mcp_envelope::Envelope;

const NARROW_WIDTH: u16 = 80;
const NARROW_PANES: [(&str, u16); 3] = [("prompt", 40), ("response", 40), ("sessions", 20)];

pub fn draw(frame: &mut Frame, app: &App) {
    let areas = pane_areas(frame.area(), &app.layout, &app.visible);
    for (index, pane) in PANES.iter().enumerate() {
        let Some(rect) = areas.get(pane.id) else {
            continue;
        };
        let focused = app.focus == Focus(index);
        let mut block = pane_block(pane.title, focused, app.borders, pane.id == "prompt");
        if pane.id == "response" && app.response.has_unseen_output() {
            block = block.title_top(Line::from(" new output ").right_aligned());
        }
        let body = if pane.id == "response" {
            let inner = block.inner(*rect);
            let shown = app
                .response
                .len()
                .saturating_sub(app.response.scroll_offset());
            let offset = tail_offset(&app.response[..shown], inner.width, inner.height);
            pane_body(app, pane.id).scroll((offset, 0))
        } else {
            pane_body(app, pane.id)
        };
        frame.render_widget(body.block(block), *rect);
    }
    if let Some((window, _)) = &app.floating {
        let selected = app.history_picker.as_ref().map(|picker| picker.selected);
        draw_floating(frame, window, selected, floating_area(frame.area()));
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

fn draw_floating(frame: &mut Frame, window: &FloatingWindow, selected: Option<usize>, area: Rect) {
    let block = Block::bordered().title(window.title.as_str());
    let visible = block.inner(area).height;
    let content = u16::try_from(window.lines.len()).unwrap_or(u16::MAX);
    let scroll = window.scroll.min(content.saturating_sub(visible));
    let lines: Vec<Line> = window
        .lines
        .iter()
        .enumerate()
        .map(|(index, text)| {
            let style = if selected == Some(index) {
                Style::new().add_modifier(Modifier::REVERSED)
            } else {
                Style::default()
            };
            Line::styled(text.as_str(), style)
        })
        .collect();
    frame.render_widget(Clear, area);
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)).block(block), area);
}

/// An explicit `direction` always wins; without one, width below `NARROW_WIDTH` uses the narrow stack.
pub fn pane_areas(
    area: Rect,
    layout: &LayoutSection,
    visible: &[&'static str],
) -> HashMap<&'static str, Rect> {
    let narrow = area.width < NARROW_WIDTH;
    if narrow && layout.direction.is_none() {
        return narrow_stack(area, visible);
    }
    let mut areas = HashMap::new();
    split_cells(
        area,
        layout.direction.unwrap_or(Direction::Horizontal),
        &layout.panes,
        visible,
        &mut areas,
    );
    areas
}

const WHEEL_STEP: isize = 3;

pub fn wheel_delta(
    kind: MouseEventKind,
    column: u16,
    row: u16,
    response: Option<Rect>,
) -> Option<isize> {
    if !response?.contains(Position::new(column, row)) {
        return None;
    }
    match kind {
        MouseEventKind::ScrollUp => Some(WHEEL_STEP),
        MouseEventKind::ScrollDown => Some(-WHEEL_STEP),
        _ => None,
    }
}

fn narrow_stack(area: Rect, visible: &[&'static str]) -> HashMap<&'static str, Rect> {
    let panes: Vec<(&'static str, u16)> = NARROW_PANES
        .into_iter()
        .filter(|(id, _)| visible.contains(id))
        .collect();
    let total: u16 = panes.iter().map(|(_, weight)| weight).sum();
    let mut sizes: Vec<u16> = panes
        .iter()
        .map(|(_, weight)| weight * 100 / total)
        .collect();
    let used: u16 = sizes.iter().sum();
    if let Some(last) = sizes.last_mut() {
        *last += 100 - used;
    }
    let rects = Layout::vertical(sizes.into_iter().map(Constraint::Percentage)).split(area);
    panes
        .iter()
        .zip(rects.iter())
        .map(|((id, _), rect)| (*id, *rect))
        .collect()
}

fn split_cells(
    area: Rect,
    direction: Direction,
    cells: &[Cell],
    visible: &[&'static str],
    out: &mut HashMap<&'static str, Rect>,
) {
    let constraints = cells.iter().map(|cell| Constraint::Percentage(cell.size));
    let layout = match direction {
        Direction::Horizontal => Layout::horizontal(constraints),
        Direction::Vertical => Layout::vertical(constraints),
    };
    for (cell, rect) in cells.iter().zip(layout.split(area).iter()) {
        match &cell.node {
            Node::Group(children) => {
                split_cells(*rect, Direction::Vertical, children, visible, out);
            }
            Node::Pane(id) => {
                if visible.contains(id) {
                    out.insert(*id, *rect);
                }
            }
        }
    }
}

fn tail_offset(lines: &[String], width: u16, height: u16) -> u16 {
    let width = usize::from(width.max(1));
    let rows: usize = lines.iter().map(|line| wrapped_rows(line, width)).sum();
    u16::try_from(rows.saturating_sub(usize::from(height))).unwrap_or(u16::MAX)
}

// Mirrors Wrap { trim: false } by char count; wide glyphs can under-count rows.
fn wrapped_rows(line: &str, width: usize) -> usize {
    let mut rows = 1;
    let mut col = 0;
    for token in line.split_inclusive(' ') {
        let word = token.trim_end_matches(' ').chars().count();
        let len = token.chars().count();
        if col > 0 && col + len > width && word <= width {
            rows += 1;
            col = 0;
        }
        for _ in 0..len {
            if col == width {
                rows += 1;
                col = 0;
            }
            col += 1;
        }
    }
    rows
}

fn pane_body<'a>(app: &'a App, id: &str) -> Paragraph<'a> {
    match id {
        "prompt" => prompt_body(app),
        "response" => {
            let lines: Vec<Line<'a>> = app
                .response
                .iter()
                .flat_map(|entry| entry.split('\n'))
                .map(response_line)
                .collect();
            Paragraph::new(lines).wrap(Wrap { trim: false })
        }
        "sessions" if app.sessions.is_empty() => Paragraph::new("(no sessions)"),
        "sessions" => Paragraph::new(app.sessions.join("\n")),
        // ids must match PANES entries; an unknown id renders blank
        _ => Paragraph::new(""),
    }
}

const COMMAND_STYLE: Style = Style::new().fg(Color::Cyan);
const ELAPSED_STYLE: Style = Style::new().fg(Color::Yellow);
const ENDED_STYLE: Style = Style::new().fg(Color::Magenta);
const ELAPSED_PREFIX: &str = " for ";
const ENDED_SEPARATOR: &str = " · ";
const ENDED_PREFIX: &str = "done ";

fn response_line(line: &str) -> Line<'_> {
    let mut spans = Vec::new();
    let mut cursor = 0;
    for (range, style) in highlight_ranges(line) {
        if range.start > cursor {
            spans.push(Span::raw(&line[cursor..range.start]));
        }
        spans.push(Span::styled(&line[range.clone()], style));
        cursor = range.end;
    }
    if cursor < line.len() {
        spans.push(Span::raw(&line[cursor..]));
    }
    Line::from(spans)
}

// Ranges are returned in order and never overlap; text outside them stays unstyled.
fn highlight_ranges(line: &str) -> Vec<(Range<usize>, Style)> {
    let mut ranges = Vec::new();
    if let Some(body) = line.strip_prefix("> ") {
        let start = line.len() - body.trim_start().len();
        let end = line[start..]
            .find(char::is_whitespace)
            .map_or(line.len(), |i| start + i);
        if line[start..end].starts_with('/') {
            ranges.push((start..end, COMMAND_STYLE));
        }
    }
    let ended = line
        .rfind(ENDED_SEPARATOR)
        .filter(|&sep| line[sep + ENDED_SEPARATOR.len()..].starts_with(ENDED_PREFIX));
    if let Some(sep) = ended {
        if let Some(for_at) = line[..sep].find(ELAPSED_PREFIX) {
            let elapsed_start = for_at + ELAPSED_PREFIX.len();
            ranges.push((elapsed_start..sep, ELAPSED_STYLE));
        }
        ranges.push((sep + ENDED_SEPARATOR.len()..line.len(), ENDED_STYLE));
    }
    ranges
}

pub fn render_envelope(env: &Envelope, show_python: bool) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if env.ok {
        if let Some(result) = &env.result {
            if let Some(summary) = &result.summary {
                lines.push(Line::from(summary.clone()));
            }
            if let Some(path) = &result.output_path {
                lines.push(Line::from(format!("output: {path}")));
            }
        }
    } else if let Some(error) = &env.error {
        let code = error.code.as_deref().unwrap_or("error");
        let message = error.message.as_deref().unwrap_or("(no message)");
        lines.push(Line::from(format!("error [{code}]: {message}")));
    }
    if show_python {
        lines.extend(
            env.log
                .iter()
                .filter(|r| r.target == "mcp::python")
                .map(|r| Line::from(format!("[{}] {}", r.level, r.message))),
        );
    }
    lines
}

// The input line comes first so list rows that overflow the pane are clipped, never the input.
fn prompt_body(app: &App) -> Paragraph<'_> {
    let mut input = input_line(app);
    if let Some(hint) = app.param_hint() {
        let (open, close) = if hint.required {
            ("<", ">")
        } else {
            ("[", "]")
        };
        input.spans.push(Span::styled(
            format!("{open}{}{close}", hint.name),
            Style::new().add_modifier(Modifier::DIM),
        ));
    }
    let mut lines = vec![input];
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

const PROMPT_MARKER: &str = "\u{276f} ";

// Char index, not byte: the cursor cell is the char under it, or a reversed space at the end.
fn input_line(app: &App) -> Line<'_> {
    let mut spans = vec![Span::raw(PROMPT_MARKER)];
    if app.focus != PROMPT_FOCUS {
        spans.push(Span::raw(app.prompt.as_str()));
        return Line::from(spans);
    }
    let before: String = app.prompt.chars().take(app.cursor).collect();
    let mut rest = app.prompt.chars().skip(app.cursor);
    let under = rest.next().unwrap_or(' ');
    let after: String = rest.collect();
    spans.extend([
        Span::raw(before),
        Span::styled(
            under.to_string(),
            Style::new().add_modifier(Modifier::REVERSED),
        ),
        Span::raw(after),
    ]);
    Line::from(spans)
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

fn pane_block(
    title: &'static str,
    focused: bool,
    borders: Borders,
    horizontal_rules: bool,
) -> Block<'static> {
    let style = if focused {
        Style::new().fg(Color::Yellow)
    } else {
        Style::default()
    };
    match borders {
        Borders::Lines => Block::bordered().title(title).border_style(style),
        Borders::Contrast if horizontal_rules => Block::new()
            .borders(RatatuiBorders::TOP | RatatuiBorders::BOTTOM)
            .title(title)
            .title_style(style),
        Borders::Contrast => Block::new().title(title).title_style(style),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::response_log::ResponseLog;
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

    const ALL_VISIBLE: [&str; 3] = ["prompt", "response", "sessions"];

    fn two_pane_layout() -> LayoutSection {
        use crate::config::Cell;
        LayoutSection {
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

    fn response_then_prompt_layout() -> LayoutSection {
        LayoutSection {
            direction: None,
            panes: vec![
                Cell {
                    size: 50,
                    node: Node::Pane("response"),
                },
                Cell {
                    size: 50,
                    node: Node::Pane("prompt"),
                },
            ],
        }
    }

    fn default_areas(width: u16, height: u16) -> [Rect; 3] {
        let layout = LayoutSection::builtin();
        let areas = pane_areas(Rect::new(0, 0, width, height), &layout, &ALL_VISIBLE);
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
        let areas = pane_areas(Rect::new(0, 0, 120, 30), &layout_from(PAIR), &ALL_VISIBLE);
        assert_eq!(areas["sessions"], Rect::new(0, 0, 30, 30));
        let (response, prompt) = (areas["response"], areas["prompt"]);
        assert_eq!((response.x, response.width), (30, 90));
        assert_eq!((prompt.x, prompt.width), (30, 90));
        assert_eq!((response.y, prompt.bottom()), (0, 30));
        assert_eq!(response.bottom(), prompt.y);
    }

    #[test]
    fn pair_shape_at_79_honors_direction_and_tiles_area() {
        let area = Rect::new(0, 0, 79, 30);
        let areas = pane_areas(area, &layout_from(PAIR), &ALL_VISIBLE);
        let (sessions, response, prompt) = (areas["sessions"], areas["response"], areas["prompt"]);
        assert_eq!(sessions, Rect::new(0, 0, 20, 30));
        assert_eq!((response.x, response.width), (20, 59));
        assert_eq!((prompt.x, prompt.width), (20, 59));
        assert_eq!(response.y, 0);
        assert_eq!(response.bottom(), prompt.y);
        assert_eq!(prompt.bottom(), 30);
        assert_eq!(sessions.width + response.width, area.width);
    }

    #[test]
    fn pair_shape_at_80_uses_configured_sizes() {
        let areas = pane_areas(Rect::new(0, 0, 80, 30), &layout_from(PAIR), &ALL_VISIBLE);
        assert_eq!(areas["sessions"], Rect::new(0, 0, 20, 30));
        assert_eq!(areas["response"].x, 20);
    }

    #[test]
    fn direction_override_vertical_on_wide_terminal() {
        let areas = pane_areas(
            Rect::new(0, 0, 120, 30),
            &layout_from(&with_direction("vertical")),
            &ALL_VISIBLE,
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
            &ALL_VISIBLE,
        );
        assert_eq!(areas["prompt"], Rect::new(0, 0, 30, 30));
        assert_eq!(areas["response"], Rect::new(30, 0, 18, 30));
        assert_eq!(areas["sessions"], Rect::new(48, 0, 12, 30));
    }

    #[test]
    fn flat_without_direction_keeps_width_auto_switch() {
        let layout = layout_from(FLAT_50_30_20);
        let narrow = pane_areas(Rect::new(0, 0, 79, 30), &layout, &ALL_VISIBLE);
        assert_eq!(narrow["prompt"], Rect::new(0, 0, 79, 12));
        let wide = pane_areas(Rect::new(0, 0, 80, 30), &layout, &ALL_VISIBLE);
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

    const BORDER_GLYPHS: [&str; 6] = ["┌", "┐", "└", "┘", "│", "─"];

    fn has_border_glyph(buffer: &Buffer) -> bool {
        (0..buffer.area.height).any(|y| {
            let row = row_text(buffer, y);
            BORDER_GLYPHS.iter().any(|glyph| row.contains(glyph))
        })
    }

    #[test]
    fn contrast_mode_draws_horizontal_rules_only_on_prompt() {
        let app = App {
            response: vec!["assessment line".to_string()].into(),
            ..App::default()
        }
        .with_borders(Borders::Contrast);
        let buffer = render(&app, 120, 30);
        let [prompt, response, _] = default_areas(120, 30);
        let rule_on_row =
            |y: u16, from: u16| (from..prompt.right()).all(|x| buffer[(x, y)].symbol() == "─");
        let title_end = prompt.x + "Prompt".len() as u16 + 1;
        assert!(rule_on_row(prompt.y, title_end));
        assert!(rule_on_row(prompt.bottom() - 1, prompt.x));
        assert!((response.y..response.bottom()).all(|y| {
            !(response.x..response.right()).any(|x| buffer[(x, y)].symbol() == "─")
        }));
        let vertical_or_corner = ["│", "┌", "┐", "└", "┘"];
        assert!(!(0..30).any(|y| {
            let row = row_text(&buffer, y);
            vertical_or_corner.iter().any(|glyph| row.contains(glyph))
        }));
        let all: String = (0..30).map(|y| row_text(&buffer, y)).collect();
        assert!(all.contains("assessment line"));
    }

    #[test]
    fn contrast_mode_marks_focused_title_yellow() {
        let app = App {
            focus: Focus(1),
            ..App::default()
        }
        .with_borders(Borders::Contrast);
        let buffer = render(&app, 120, 30);
        let [prompt, response, _] = default_areas(120, 30);
        assert_eq!(buffer[(response.x, response.y)].symbol(), "R");
        assert_eq!(buffer[(response.x, response.y)].fg, Color::Yellow);
        assert_eq!(buffer[(prompt.x, prompt.y)].symbol(), "P");
        assert_ne!(buffer[(prompt.x, prompt.y)].fg, Color::Yellow);
    }

    #[test]
    fn contrast_mode_keeps_title_row_clear_of_body() {
        let app = App {
            response: vec!["assessment line".to_string()].into(),
            ..App::default()
        }
        .with_borders(Borders::Contrast);
        let buffer = render(&app, 120, 30);
        let [_, response, _] = default_areas(120, 30);
        assert!(!row_text(&buffer, response.y).contains("assessment"));
        assert!(row_text(&buffer, response.y + 1).contains("assessment"));
    }

    #[test]
    fn lines_mode_keeps_bordered_panes() {
        let buffer = render(&App::default(), 120, 30);
        assert!(has_border_glyph(&buffer));
    }

    #[test]
    fn floating_overlay_keeps_border_in_contrast_mode() {
        let mut app = App::default().with_borders(Borders::Contrast);
        app.open_floating("Help", "some text");
        let buffer = render(&app, 120, 30);
        assert!(has_border_glyph(&buffer));
        let overlay = floating_area(Rect::new(0, 0, 120, 30));
        assert_eq!(buffer[(overlay.x, overlay.y)].symbol(), "┌");
    }

    #[test]
    fn long_response_line_wraps_inside_narrow_pane() {
        let app = App {
            response: vec!["error: MCP handshake failed: connection close".to_string()].into(),
            ..App::default()
        };
        let area = Rect::new(0, 0, 20, 6);
        let mut buffer = Buffer::empty(area);
        pane_body(&app, "response")
            .block(pane_block("Response", false, Borders::Lines, false))
            .render(area, &mut buffer);
        let inner: String = (1..5).map(|y| row_text(&buffer, y)).collect();
        assert!(inner.contains("connection close"), "{inner}");
    }

    #[test]
    fn tail_offset_counts_wrapped_rows() {
        let lines = vec!["abcdefghij".to_string(), "x".to_string()];
        assert_eq!(tail_offset(&lines, 4, 2), 2);
        assert_eq!(tail_offset(&lines, 20, 5), 0);
    }

    #[test]
    fn tail_offset_saturates_past_u16() {
        let lines = vec!["x".to_string(); 70_000];
        assert_eq!(tail_offset(&lines, 80, 1), u16::MAX);
    }

    #[test]
    fn response_pane_shows_tail_when_results_overflow() {
        let layout = LayoutSection {
            direction: Some(Direction::Vertical),
            ..response_then_prompt_layout()
        };
        let app = App {
            response: (1..=3)
                .map(|i| format!("first {i}"))
                .chain((1..=3).map(|i| format!("second {i}")))
                .collect::<Vec<String>>()
                .into(),
            ..App::default()
        }
        .with_layout(layout.clone());
        let areas = pane_areas(Rect::new(0, 0, 120, 12), &layout, &["prompt", "response"]);
        let response = areas["response"];
        let buffer = render(&app, 120, 12);
        let visible: String = (response.y + 1..response.bottom() - 1)
            .map(|y| row_text(&buffer, y))
            .collect();
        assert!(visible.contains("second 3"), "{visible}");
    }

    #[test]
    fn response_and_session_content_render() {
        let app = App {
            response: vec!["assessment line".to_string()].into(),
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
            .block(pane_block("Prompt", true, Borders::Lines, false))
            .render(area, &mut buffer);
        assert!(row_text(&buffer, 1).starts_with("│❯ qu"));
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
            .block(pane_block("Prompt", false, Borders::Lines, false))
            .render(area, &mut buffer);
        assert!(row_text(&buffer, 1).starts_with("│❯ qu"));
        assert!(!row_text(&buffer, 1).contains("query"));
        assert!(!row_text(&buffer, 2).contains("query"));
    }

    fn hinted_app(prompt: &str) -> App {
        let serde_json::Value::Object(schema) = serde_json::json!({
            "type": "object",
            "properties": {
                "keyword": {"type": "string"},
                "min_score": {"type": "integer"}
            },
            "required": ["keyword"]
        }) else {
            unreachable!("schema literal is an object");
        };
        let tool = rmcp::model::Tool::new("query_jobs", "test", std::sync::Arc::new(schema));
        let mut app = prompt_app_with_cursor(prompt, prompt.chars().count(), Focus(0));
        app.set_catalog(crate::tool_catalog::ToolCatalog::from_tools(&[tool]));
        app
    }

    fn prompt_input_row(app: &App) -> (String, u16, Buffer) {
        let buffer = render(app, 120, 30);
        let [prompt, _, _] = default_areas(120, 30);
        let y = prompt.y + 1;
        (row_text(&buffer, y), y, buffer)
    }

    #[test]
    fn required_param_hint_renders_dim_in_angle_brackets() {
        let (row, y, buffer) = prompt_input_row(&hinted_app("/query "));
        assert!(row.contains("<keyword>"), "{row}");
        let x = row.chars().position(|c| c == '<').unwrap() as u16;
        assert!(buffer[(x, y)].modifier.contains(Modifier::DIM));
    }

    #[test]
    fn optional_param_hint_renders_in_square_brackets() {
        let (row, _, _) = prompt_input_row(&hinted_app("/query foo "));
        assert!(row.contains("[min_score]"), "{row}");
        assert!(!row.contains('<'), "{row}");
    }

    #[test]
    fn param_hint_absent_without_trailing_space_or_params() {
        let (row, _, _) = prompt_input_row(&hinted_app("/query"));
        assert!(!row.contains('<') && !row.contains('['), "{row}");
        let (row, _, _) = prompt_input_row(&hinted_app("/query foo 50 "));
        assert!(!row.contains('<') && !row.contains('['), "{row}");
    }

    fn prompt_app_with_cursor(prompt: &str, cursor: usize, focus: Focus) -> App {
        App {
            prompt: prompt.to_owned(),
            cursor,
            focus,
            ..App::default()
        }
    }

    #[test]
    fn cursor_cell_is_reversed_mid_string() {
        let app = prompt_app_with_cursor("qu", 1, Focus(0));
        let buffer = render(&app, 120, 30);
        let [prompt, _, _] = default_areas(120, 30);
        let cell = &buffer[(prompt.x + 4, prompt.y + 1)];
        assert_eq!(cell.symbol(), "u");
        assert!(cell.modifier.contains(Modifier::REVERSED));
        assert!(!buffer[(prompt.x + 3, prompt.y + 1)]
            .modifier
            .contains(Modifier::REVERSED));
    }

    #[test]
    fn cursor_at_end_is_reversed_space() {
        let app = prompt_app_with_cursor("qu", 2, Focus(0));
        let buffer = render(&app, 120, 30);
        let [prompt, _, _] = default_areas(120, 30);
        let cell = &buffer[(prompt.x + 5, prompt.y + 1)];
        assert_eq!(cell.symbol(), " ");
        assert!(cell.modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn cursor_not_drawn_when_prompt_unfocused() {
        let app = prompt_app_with_cursor("qu", 1, Focus(1));
        let buffer = render(&app, 120, 30);
        let [prompt, _, _] = default_areas(120, 30);
        assert!(!buffer[(prompt.x + 4, prompt.y + 1)]
            .modifier
            .contains(Modifier::REVERSED));
    }

    #[test]
    fn input_row_starts_with_marker_focused_and_unfocused() {
        for focus in [Focus(0), Focus(1)] {
            let app = prompt_app_with_cursor("qu", 0, focus);
            let (row, _, _) = prompt_input_row(&app);
            assert!(row.contains("\u{276f} qu"), "{row}");
        }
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
        let _ = floating_area(Rect::new(u16::MAX, u16::MAX, u16::MAX, u16::MAX));
    }

    fn area_row(buffer: &Buffer, area: Rect, y: u16) -> String {
        (area.x..area.right())
            .map(|x| buffer[(x, y)].symbol())
            .collect()
    }

    fn floating_app(lines: &[String]) -> App {
        let mut app = App {
            response: (0..20)
                .map(|i| format!("resp {i:02}"))
                .collect::<Vec<String>>()
                .into(),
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

    #[test]
    fn draw_does_not_panic_with_two_pane_layout() {
        let app = App::default().with_layout(two_pane_layout());
        let buffer = render(&app, 120, 30);
        let all: String = (0..30).map(|y| row_text(&buffer, y)).collect();
        assert!(all.contains("Prompt"), "{all}");
        assert!(all.contains("Response"), "{all}");
        assert!(!all.contains("Sessions"), "{all}");
    }

    #[test]
    fn narrow_stack_returns_only_visible_panes() {
        let area = Rect::new(0, 0, 60, 30);
        let cases: [&[&'static str]; 4] = [
            &["prompt"],
            &["prompt", "sessions"],
            &["response", "sessions"],
            &ALL_VISIBLE,
        ];
        for visible in cases {
            let areas = narrow_stack(area, visible);
            assert_eq!(areas.len(), visible.len(), "{visible:?}");
            let rects: Vec<Rect> = visible.iter().map(|id| areas[*id]).collect();
            assert_eq!(rects[0].y, area.y, "{visible:?}");
            for pair in rects.windows(2) {
                assert_eq!(pair[0].bottom(), pair[1].y, "{visible:?}");
            }
            assert_eq!(rects.last().unwrap().bottom(), area.bottom(), "{visible:?}");
            assert_eq!(
                rects.iter().map(|rect| rect.height).sum::<u16>(),
                area.height,
                "{visible:?}"
            );
        }
    }

    #[test]
    fn narrow_stack_with_no_visible_panes_is_empty() {
        let areas = narrow_stack(Rect::new(0, 0, 60, 30), &[]);
        assert!(areas.is_empty());
    }

    #[test]
    fn wide_explicit_direction_layout_omits_hidden_pane_rect() {
        let layout = layout_from(&with_direction("horizontal"));
        let areas = pane_areas(Rect::new(0, 0, 120, 30), &layout, &["prompt", "response"]);
        assert_eq!(areas.len(), 2);
        assert!(!areas.contains_key("sessions"));
        assert_eq!(areas["prompt"], Rect::new(0, 0, 60, 30));
        assert_eq!(areas["response"], Rect::new(60, 0, 36, 30));
    }

    #[test]
    fn runtime_hidden_pane_is_absent_from_rendered_frame() {
        let mut app = App::default();
        app.hide_pane("sessions");
        let buffer = render(&app, 120, 30);
        let all: String = (0..30).map(|y| row_text(&buffer, y)).collect();
        assert!(!all.contains("Sessions"), "{all}");
        assert!(!all.contains("(no sessions)"), "{all}");
        assert!(all.contains("Prompt"), "{all}");
        assert!(all.contains("Response"), "{all}");
    }

    #[test]
    fn flat_two_pane_layout_renders_response_and_prompt_titles() {
        let app = App::default().with_layout(response_then_prompt_layout());
        let buffer = render(&app, 120, 30);
        let half = |range: std::ops::Range<usize>| -> String {
            (0..30)
                .map(|y| {
                    row_text(&buffer, y)
                        .chars()
                        .skip(range.start)
                        .take(range.len())
                        .collect::<String>()
                })
                .collect()
        };
        let (left, right) = (half(0..60), half(60..120));
        assert!(
            left.contains("Response") && !left.contains("Prompt"),
            "{left}"
        );
        assert!(
            right.contains("Prompt") && !right.contains("Response"),
            "{right}"
        );
    }

    use crate::mcp_envelope::{EnvelopeError, EnvelopeResult, LogRecord};

    fn success_envelope(output_path: Option<&str>, log: Vec<LogRecord>) -> Envelope {
        Envelope {
            schema_version: 1,
            ok: true,
            result: Some(EnvelopeResult {
                summary: Some("3 jobs found".to_string()),
                output_path: output_path.map(str::to_string),
            }),
            error: None,
            log,
        }
    }

    fn record(level: &str, target: &str, message: &str) -> LogRecord {
        LogRecord {
            level: level.to_string(),
            target: target.to_string(),
            message: message.to_string(),
            fields: None,
        }
    }

    fn python_log() -> Vec<LogRecord> {
        vec![
            record("INFO", "mcp::python", "started"),
            record("WARN", "ats.search", "other"),
        ]
    }

    fn line_texts(lines: &[Line<'_>]) -> Vec<String> {
        lines
            .iter()
            .map(|line| {
                line.spans
                    .iter()
                    .map(|span| span.content.as_ref())
                    .collect()
            })
            .collect()
    }

    #[test]
    fn render_envelope_success_shows_summary_and_output_path() {
        let env = success_envelope(Some("/tmp/out.json"), vec![]);
        let lines = render_envelope(&env, false);
        assert_eq!(
            line_texts(&lines),
            ["3 jobs found", "output: /tmp/out.json"]
        );
    }

    #[test]
    fn render_envelope_success_without_output_path_omits_line() {
        let env = success_envelope(None, vec![]);
        let lines = render_envelope(&env, false);
        assert_eq!(line_texts(&lines), ["3 jobs found"]);
    }

    #[test]
    fn render_envelope_error_shows_single_line() {
        let env = Envelope {
            schema_version: 1,
            ok: false,
            result: None,
            error: Some(EnvelopeError {
                code: Some("E_TIMEOUT".to_string()),
                message: Some("backend timed out".to_string()),
            }),
            log: vec![],
        };
        let lines = render_envelope(&env, false);
        assert_eq!(lines.len(), 1);
        assert_eq!(line_texts(&lines), ["error [E_TIMEOUT]: backend timed out"]);
    }

    #[test]
    fn render_envelope_hides_python_lines_without_show_python() {
        let env = success_envelope(None, python_log());
        let lines = render_envelope(&env, false);
        assert_eq!(line_texts(&lines), ["3 jobs found"]);
    }

    #[test]
    fn render_envelope_shows_python_lines_with_show_python() {
        let env = success_envelope(None, python_log());
        let lines = render_envelope(&env, true);
        let texts = line_texts(&lines);
        assert_eq!(texts, ["3 jobs found", "[INFO] started"]);
        assert!(!texts.iter().any(|text| text.contains("other")));
    }

    #[test]
    fn envelope_render_toggles_python_lines_with_show_python() {
        let env = success_envelope(None, python_log());
        let draw_lines = |show_python: bool| -> String {
            let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();
            terminal
                .draw(|frame| {
                    let paragraph = Paragraph::new(render_envelope(&env, show_python));
                    frame.render_widget(paragraph, frame.area());
                })
                .unwrap();
            let buffer = terminal.backend().buffer();
            (0..6).map(|y| row_text(buffer, y)).collect()
        };
        assert!(!draw_lines(false).contains("[INFO] started"));
        assert!(draw_lines(true).contains("[INFO] started"));
    }

    #[test]
    fn history_picker_highlights_selected_row() {
        use crate::app::HistoryPicker;
        let entries: Vec<String> = ["alpha", "bravo", "charlie"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let app = App {
            floating: Some((
                FloatingWindow {
                    title: "History".to_owned(),
                    lines: entries.clone(),
                    scroll: 0,
                },
                Focus(0),
            )),
            history_picker: Some(HistoryPicker {
                query: String::new(),
                entries,
                selected: 1,
            }),
            ..App::default()
        };
        let buffer = render(&app, 120, 30);
        let area = floating_area(Rect::new(0, 0, 120, 30));
        let first_row = area.y + 1;
        let text_x = area.x + 1;
        assert_eq!(buffer[(text_x, first_row + 1)].symbol(), "b");
        assert!(buffer[(text_x, first_row + 1)]
            .modifier
            .contains(Modifier::REVERSED));
        assert!(!buffer[(text_x, first_row)]
            .modifier
            .contains(Modifier::REVERSED));
        assert!(!buffer[(text_x, first_row + 2)]
            .modifier
            .contains(Modifier::REVERSED));
    }

    fn styled_parts(line: &str) -> Vec<(String, Option<Color>)> {
        response_line(line)
            .spans
            .iter()
            .map(|span| (span.content.to_string(), span.style.fg))
            .collect()
    }

    #[test]
    fn response_line_colors_command_token() {
        assert_eq!(
            styled_parts("> /stats"),
            vec![
                ("> ".to_string(), None),
                ("/stats".to_string(), Some(Color::Cyan)),
            ]
        );
    }

    #[test]
    fn response_line_colors_elapsed_and_ended_time() {
        assert_eq!(
            styled_parts("crawl_list for 9m 38s · done 06:12:01 PM"),
            vec![
                ("crawl_list for ".to_string(), None),
                ("9m 38s".to_string(), Some(Color::Yellow)),
                (" · ".to_string(), None),
                ("done 06:12:01 PM".to_string(), Some(Color::Magenta)),
            ]
        );
    }

    #[test]
    fn response_line_leaves_plain_text_unstyled() {
        assert_eq!(
            styled_parts("error: boom"),
            vec![("error: boom".to_string(), None)]
        );
    }

    fn response_numbered(count: usize) -> ResponseLog {
        (0..count)
            .map(|i| format!("row-{i:03}"))
            .collect::<Vec<_>>()
            .into()
    }

    fn response_text(buffer: &Buffer, rect: Rect) -> String {
        (rect.y..rect.bottom())
            .map(|y| area_row(buffer, rect, y))
            .collect()
    }

    #[test]
    fn response_pane_follows_tail_by_default() {
        let app = App {
            response: response_numbered(100),
            ..App::default()
        };
        let buffer = render(&app, 120, 30);
        let [_, response, _] = default_areas(120, 30);
        let text = response_text(&buffer, response);
        assert!(text.contains("row-099"));
        assert!(!text.contains("row-000"));
    }

    #[test]
    fn response_pane_renders_from_scroll_offset() {
        let mut app = App {
            response: response_numbered(100),
            ..App::default()
        };
        app.response.scroll_by(10);
        let buffer = render(&app, 120, 30);
        let [_, response, _] = default_areas(120, 30);
        let text = response_text(&buffer, response);
        assert!(text.contains("row-089"));
        assert!(!text.contains("row-099"));
    }

    #[test]
    fn response_pane_shows_new_output_cue_until_tail() {
        let mut app = App {
            response: response_numbered(100),
            ..App::default()
        };
        app.response.scroll_by(10);
        app.response.push("row-new".to_string());
        let [_, response, _] = default_areas(120, 30);
        let buffer = render(&app, 120, 30);
        assert!(response_text(&buffer, response).contains("new output"));
        app.response.scroll_by(-11);
        let buffer = render(&app, 120, 30);
        assert!(!response_text(&buffer, response).contains("new output"));
    }

    #[test]
    fn response_pane_offset_past_content_renders_top() {
        let mut app = App {
            response: response_numbered(100),
            ..App::default()
        };
        app.response.scroll_by(1_000);
        let buffer = render(&app, 120, 30);
        let [_, response, _] = default_areas(120, 30);
        let text = response_text(&buffer, response);
        assert!(text.contains("row-000"));
        assert!(!text.contains("row-099"));
    }

    #[test]
    fn wheel_up_inside_response_scrolls_by_step() {
        let response = Some(Rect::new(10, 5, 20, 10));
        assert_eq!(
            wheel_delta(MouseEventKind::ScrollUp, 15, 8, response),
            Some(WHEEL_STEP)
        );
    }

    #[test]
    fn wheel_down_on_last_inside_cell_scrolls_back() {
        let response = Some(Rect::new(10, 5, 20, 10));
        assert_eq!(
            wheel_delta(MouseEventKind::ScrollDown, 29, 14, response),
            Some(-WHEEL_STEP)
        );
    }

    #[test]
    fn wheel_outside_response_edges_is_ignored() {
        let response = Some(Rect::new(10, 5, 20, 10));
        for (column, row) in [(30, 8), (15, 15), (9, 8), (15, 4)] {
            assert_eq!(
                wheel_delta(MouseEventKind::ScrollUp, column, row, response),
                None,
                "point ({column},{row})"
            );
        }
    }

    #[test]
    fn non_wheel_mouse_events_inside_response_are_ignored() {
        use crossterm::event::MouseButton;
        let response = Some(Rect::new(10, 5, 20, 10));
        assert_eq!(
            wheel_delta(MouseEventKind::Down(MouseButton::Left), 15, 8, response),
            None
        );
        assert_eq!(wheel_delta(MouseEventKind::Moved, 15, 8, response), None);
    }

    #[test]
    fn wheel_without_response_area_is_ignored() {
        assert_eq!(wheel_delta(MouseEventKind::ScrollUp, 0, 0, None), None);
    }

    #[test]
    fn wheel_over_response_pane_in_wide_layout_scrolls() {
        let areas = pane_areas(Rect::new(0, 0, 120, 30), &layout_from(PAIR), &ALL_VISIBLE);
        let response = areas.get("response").copied();
        let center = response.unwrap();
        let (column, row) = (center.x + center.width / 2, center.y + center.height / 2);
        assert_eq!(
            wheel_delta(MouseEventKind::ScrollUp, column, row, response),
            Some(WHEEL_STEP)
        );
    }
}
