use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::widgets::{Block, Clear, List, ListItem, ListState};
use ratatui::Frame;

use crate::selection::{JobRow, SelectorState};

/// Returns the 90% area centred in `area`; the rect never leaves `area`.
pub fn centred_area(area: Rect) -> Rect {
    let width = area.width.saturating_mul(90) / 100;
    let height = area.height.saturating_mul(90) / 100;
    let x = area.x.saturating_add(area.width.saturating_sub(width) / 2);
    let y = area
        .y
        .saturating_add(area.height.saturating_sub(height) / 2);
    Rect::new(x, y, width, height)
}

pub fn draw(frame: &mut Frame, state: &SelectorState, confirm_armed: bool) {
    let area = centred_area(frame.area());
    frame.render_widget(Clear, area);
    let block = Block::bordered().title("Jobs");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [list_area, confirm_area] =
        Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(inner);

    let items: Vec<ListItem> = state
        .rows()
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let mark = if state.is_selected(index) { "x" } else { " " };
            ListItem::new(format!("[{mark}] {}", format_row(row)))
        })
        .collect();
    let list = List::new(items).highlight_style(Style::new().add_modifier(Modifier::REVERSED));
    let mut list_state = ListState::default().with_selected(Some(state.cursor()));
    frame.render_stateful_widget(list, list_area, &mut list_state);

    let count = (0..state.rows().len())
        .filter(|&index| state.is_selected(index))
        .count();
    if confirm_armed && count > 0 {
        frame.render_widget(format!("Confirm {count} selected? [Y/N]"), confirm_area);
    }
}

fn format_row(row: &JobRow) -> String {
    let date = match row.posted_date.as_deref() {
        Some(d) if !d.is_empty() => d,
        _ => "-",
    };
    format!(
        "{} | {} | {} | {} | {}",
        fit(date, 15),
        fit(&row.title, 70),
        fit(&row.company, 20),
        fit(&row.location, 20),
        fit(&row.status, 15),
    )
}

fn fit(text: &str, width: usize) -> String {
    let truncated: String = text.chars().take(width).collect();
    format!("{truncated:<width$}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;
    use ratatui::Terminal;

    #[test]
    fn centred_area_is_centred_ninety_percent() {
        assert_eq!(
            centred_area(Rect::new(0, 0, 100, 50)),
            Rect::new(5, 2, 90, 45)
        );
    }

    #[test]
    fn centred_area_offsets_with_parent_origin() {
        assert_eq!(
            centred_area(Rect::new(10, 4, 100, 50)),
            Rect::new(15, 6, 90, 45)
        );
    }

    #[test]
    fn centred_area_tiny_and_extreme_rects_stay_inside() {
        assert!(centred_area(Rect::new(0, 0, 1, 1)).width <= 1);
        let max = Rect::new(u16::MAX - 10, u16::MAX - 10, 10, 10);
        let inner = centred_area(max);
        assert!(inner.x >= max.x && inner.y >= max.y);
        let _ = centred_area(Rect::new(u16::MAX, u16::MAX, u16::MAX, u16::MAX));
    }

    fn row(id: &str) -> JobRow {
        JobRow {
            id: id.to_string(),
            posted_date: Some("2026-01-02".to_string()),
            title: format!("Title {id}"),
            company: "Acme".to_string(),
            location: "Remote".to_string(),
            status: "new".to_string(),
        }
    }

    fn line(buffer: &Buffer, y: u16) -> String {
        (0..buffer.area.width)
            .map(|x| buffer[(x, y)].symbol())
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn draw_marks_selected_rows_and_shows_confirm_last() {
        let mut state = SelectorState::new(vec![row("a"), row("b")]);
        state.toggle_at_cursor();
        state.move_cursor(1);
        let mut terminal = Terminal::new(TestBackend::new(100, 10)).unwrap();
        terminal.draw(|frame| draw(frame, &state, true)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let area = centred_area(buffer.area);
        let first = line(&buffer, area.y + 1);
        let second = line(&buffer, area.y + 2);
        let confirm = line(&buffer, area.y + area.height - 2);
        assert!(first.contains("[x] 2026-01-02"), "{first}");
        assert!(second.contains("[ ] 2026-01-02"), "{second}");
        assert!(confirm.contains("Confirm 1 selected? [Y/N]"), "{confirm}");
    }

    #[test]
    fn draw_without_selection_leaves_confirm_row_blank() {
        let state = SelectorState::new(vec![row("a")]);
        let mut terminal = Terminal::new(TestBackend::new(100, 10)).unwrap();
        terminal.draw(|frame| draw(frame, &state, true)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let area = centred_area(buffer.area);
        assert!(!line(&buffer, area.y + area.height - 2).contains("[Y/N]"));
    }

    #[test]
    fn draw_hides_confirm_line_until_armed() {
        let mut state = SelectorState::new(vec![row("a")]);
        state.toggle_at_cursor();
        let mut terminal = Terminal::new(TestBackend::new(100, 10)).unwrap();
        terminal.draw(|frame| draw(frame, &state, false)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let area = centred_area(buffer.area);
        assert!(!line(&buffer, area.y + area.height - 2).contains("[Y/N]"));
    }

    #[test]
    fn format_row_pads_fields_pipe_separated() {
        let r = row("a");
        let expected = format!(
            "{:<15} | {:<70} | {:<20} | {:<20} | {:<15}",
            "2026-01-02", "Title a", "Acme", "Remote", "new"
        );
        assert_eq!(format_row(&r), expected);
        assert_eq!(format_row(&r).chars().count(), 152);
    }

    #[test]
    fn format_row_truncates_by_chars_not_bytes() {
        let mut r = row("a");
        r.title = "é".repeat(75);
        r.company = "x".repeat(25);
        let line = format_row(&r);
        let fields: Vec<&str> = line.split(" | ").collect();
        assert_eq!(fields[1], "é".repeat(70));
        assert_eq!(fields[2], "x".repeat(20));
    }

    #[test]
    fn format_row_missing_or_empty_date_is_dash() {
        let mut r = row("a");
        r.posted_date = None;
        assert!(format_row(&r).starts_with(&format!("{:<15} | ", "-")));
        r.posted_date = Some(String::new());
        assert!(format_row(&r).starts_with(&format!("{:<15} | ", "-")));
    }
}
