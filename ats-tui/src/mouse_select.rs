use crossterm::event::{MouseButton, MouseEventKind};
use ratatui::buffer::{Buffer, CellWidth};
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};

#[derive(Default)]
pub struct Selection {
    anchor: Option<(u16, u16)>,
    head: Option<(u16, u16)>,
    dragging: bool,
}

impl Selection {
    pub fn handle(&mut self, kind: MouseEventKind, col: u16, row: u16) {
        let pos = (col, row);
        match kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.anchor = Some(pos);
                self.head = Some(pos);
                self.dragging = true;
            }
            MouseEventKind::Down(MouseButton::Right) => {
                self.anchor = None;
                self.head = None;
                self.dragging = false;
            }
            MouseEventKind::Up(MouseButton::Right) => {}
            MouseEventKind::Drag(MouseButton::Left) if self.dragging => {
                self.head = Some(pos);
            }
            MouseEventKind::Up(MouseButton::Left) => {
                self.head = Some(pos);
                if self.anchor == self.head {
                    self.anchor = None;
                    self.head = None;
                }
                self.dragging = false;
            }
            _ => {}
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// Returns the selected span as (col, row) pairs ordered by (row, col).
    pub fn range(&self) -> Option<((u16, u16), (u16, u16))> {
        let a = self.anchor?;
        let b = self.head?;
        let (start, end) = if (a.1, a.0) <= (b.1, b.0) {
            (a, b)
        } else {
            (b, a)
        };
        Some((start, end))
    }
}

/// Reverses the style of every cell covered by the selection, clamped to the buffer area.
pub fn paint(buf: &mut Buffer, sel: &Selection) {
    let Some((start, end)) = sel.range() else {
        return;
    };
    let area = buf.area;
    let style = Style::default().add_modifier(Modifier::REVERSED);
    let (start_row, end_row) = (start.1, end.1);
    let first_row = start_row.max(area.y);
    let last_row = end_row.min(area.bottom().saturating_sub(1));
    for y in first_row..=last_row {
        let (lo, hi) = row_span(y, start, end);
        paint_row(buf, area, y, lo, hi, style);
    }
}

/// Returns the on-screen text under the selection, one line per row, or `None` without a range.
pub fn selected_text(buf: &Buffer, sel: &Selection) -> Option<String> {
    let (start, end) = sel.range()?;
    let area = buf.area;
    let first_row = start.1.max(area.y);
    let last_row = end.1.min(area.bottom().saturating_sub(1));
    let mut lines = Vec::new();
    for y in first_row..=last_row {
        let (lo, hi) = row_span(y, start, end);
        lines.push(row_text(buf, area, y, lo, hi));
    }
    Some(lines.join("\n"))
}

fn row_text(buf: &Buffer, area: Rect, y: u16, lo: u16, hi: u16) -> String {
    let first = lo.max(area.x);
    let last = hi.min(area.right().saturating_sub(1));
    if first > last {
        return String::new();
    }
    let mut text = String::new();
    let mut x = first;
    while x <= last {
        let Some(cell) = buf.cell((x, y)) else {
            break;
        };
        text.push_str(cell.symbol());
        x = x.saturating_add(cell.cell_width().max(1));
    }
    text.trim_end_matches(' ').to_string()
}

/// Column span (inclusive) covered on row `y`, given the normalised selection ends.
fn row_span(y: u16, start: (u16, u16), end: (u16, u16)) -> (u16, u16) {
    let (start_col, start_row) = start;
    let (end_col, end_row) = end;
    if start_row == end_row {
        (start_col.min(end_col), start_col.max(end_col))
    } else if y == start_row {
        (start_col, u16::MAX)
    } else if y == end_row {
        (0, end_col)
    } else {
        (0, u16::MAX)
    }
}

fn paint_row(buf: &mut Buffer, area: Rect, y: u16, lo: u16, hi: u16, style: Style) {
    let first = lo.max(area.x);
    let last = hi.min(area.right().saturating_sub(1));
    if first > last {
        return;
    }
    for x in first..=last {
        if let Some(cell) = buf.cell_mut((x, y)) {
            cell.set_style(style);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn down(s: &mut Selection, c: u16, r: u16) {
        s.handle(MouseEventKind::Down(MouseButton::Left), c, r);
    }
    fn drag(s: &mut Selection, c: u16, r: u16) {
        s.handle(MouseEventKind::Drag(MouseButton::Left), c, r);
    }
    fn up(s: &mut Selection, c: u16, r: u16) {
        s.handle(MouseEventKind::Up(MouseButton::Left), c, r);
    }

    #[test]
    fn down_drag_up_gives_range() {
        let mut s = Selection::default();
        down(&mut s, 2, 1);
        drag(&mut s, 5, 3);
        up(&mut s, 5, 3);
        assert_eq!(s.range(), Some(((2, 1), (5, 3))));
    }

    #[test]
    fn reversed_drag_is_normalised() {
        let mut s = Selection::default();
        down(&mut s, 7, 4);
        drag(&mut s, 1, 2);
        up(&mut s, 1, 2);
        assert_eq!(s.range(), Some(((1, 2), (7, 4))));
    }

    #[test]
    fn plain_click_clears() {
        let mut s = Selection::default();
        down(&mut s, 3, 3);
        up(&mut s, 3, 3);
        assert_eq!(s.range(), None);
        assert!(!s.dragging);
    }

    #[test]
    fn right_click_clears_selection_and_dragging() {
        let mut s = Selection::default();
        down(&mut s, 1, 1);
        drag(&mut s, 4, 1);
        s.handle(MouseEventKind::Down(MouseButton::Right), 9, 9);
        assert_eq!(s.range(), None);
        assert!(!s.dragging);
    }

    #[test]
    fn right_release_does_not_set_selection() {
        let mut s = Selection::default();
        s.handle(MouseEventKind::Up(MouseButton::Right), 9, 9);
        assert_eq!(s.range(), None);
        assert!(!s.dragging);
    }

    #[test]
    fn wheel_is_ignored() {
        let mut s = Selection::default();
        down(&mut s, 1, 1);
        drag(&mut s, 4, 1);
        let before = (s.anchor, s.head, s.dragging);
        s.handle(MouseEventKind::ScrollUp, 9, 9);
        s.handle(MouseEventKind::ScrollDown, 9, 9);
        assert_eq!((s.anchor, s.head, s.dragging), before);
    }

    #[test]
    fn new_down_replaces_previous_selection() {
        let mut s = Selection::default();
        down(&mut s, 0, 0);
        drag(&mut s, 5, 5);
        up(&mut s, 5, 5);
        down(&mut s, 2, 2);
        assert_eq!(s.range(), Some(((2, 2), (2, 2))));
        drag(&mut s, 3, 2);
        up(&mut s, 3, 2);
        assert_eq!(s.range(), Some(((2, 2), (3, 2))));
    }

    #[test]
    fn drag_without_down_is_ignored() {
        let mut s = Selection::default();
        drag(&mut s, 4, 4);
        assert_eq!(s.range(), None);
    }

    fn reversed_cells(buf: &Buffer) -> Vec<(u16, u16)> {
        let mut out = Vec::new();
        for y in buf.area.y..buf.area.bottom() {
            for x in buf.area.x..buf.area.right() {
                if buf[(x, y)].modifier.contains(Modifier::REVERSED) {
                    out.push((x, y));
                }
            }
        }
        out
    }

    #[test]
    fn paint_noop_without_range() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        paint(&mut buf, &Selection::default());
        assert!(reversed_cells(&buf).is_empty());
    }

    #[test]
    fn paint_single_row_span() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 6, 3));
        let mut s = Selection::default();
        down(&mut s, 4, 1);
        drag(&mut s, 2, 1);
        up(&mut s, 2, 1);
        paint(&mut buf, &s);
        assert_eq!(reversed_cells(&buf), vec![(2, 1), (3, 1), (4, 1)]);
    }

    #[test]
    fn paint_multi_row_span() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 4));
        let mut s = Selection::default();
        down(&mut s, 2, 0);
        drag(&mut s, 1, 2);
        up(&mut s, 1, 2);
        paint(&mut buf, &s);
        assert_eq!(
            reversed_cells(&buf),
            vec![
                (2, 0),
                (3, 0),
                (0, 1),
                (1, 1),
                (2, 1),
                (3, 1),
                (0, 2),
                (1, 2),
            ]
        );
    }

    #[test]
    fn paint_clamps_to_buffer_area() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 3, 2));
        let mut s = Selection::default();
        down(&mut s, 1, 1);
        drag(&mut s, 9, 5);
        up(&mut s, 9, 5);
        paint(&mut buf, &s);
        assert_eq!(reversed_cells(&buf), vec![(1, 1), (2, 1)]);
    }

    fn buffer_with(lines: &[&str]) -> Buffer {
        Buffer::with_lines(lines.iter().copied())
    }

    fn select(anchor: (u16, u16), head: (u16, u16)) -> Selection {
        let mut s = Selection::default();
        down(&mut s, anchor.0, anchor.1);
        drag(&mut s, head.0, head.1);
        up(&mut s, head.0, head.1);
        s
    }

    #[test]
    fn selected_text_none_without_range() {
        let buf = buffer_with(&["hello"]);
        assert_eq!(selected_text(&buf, &Selection::default()), None);
    }

    #[test]
    fn selected_text_single_row() {
        let buf = buffer_with(&["hello world"]);
        let s = select((6, 0), (10, 0));
        assert_eq!(selected_text(&buf, &s), Some("world".to_string()));
    }

    #[test]
    fn selected_text_multi_row() {
        let buf = buffer_with(&["alpha", "beta", "gamma"]);
        let s = select((2, 0), (1, 2));
        assert_eq!(selected_text(&buf, &s), Some("pha\nbeta\nga".to_string()));
    }

    #[test]
    fn selected_text_reversed_drag_matches_forward() {
        let buf = buffer_with(&["alpha", "beta", "gamma"]);
        let forward = selected_text(&buf, &select((2, 0), (1, 2)));
        let reversed = selected_text(&buf, &select((1, 2), (2, 0)));
        assert_eq!(forward, reversed);
    }

    #[test]
    fn selected_text_clamps_to_buffer() {
        let buf = buffer_with(&["abc", "def"]);
        let s = select((1, 1), (9, 5));
        assert_eq!(selected_text(&buf, &s), Some("ef".to_string()));
    }

    #[test]
    fn selected_text_wide_chars_have_no_padding() {
        let buf = buffer_with(&["日本語x"]);
        let s = select((0, 0), (6, 0));
        assert_eq!(selected_text(&buf, &s), Some("日本語x".to_string()));
    }

    #[test]
    fn selected_text_trims_trailing_spaces() {
        let buf = buffer_with(&["ab   ", "cd   "]);
        let s = select((0, 0), (4, 1));
        assert_eq!(selected_text(&buf, &s), Some("ab\ncd".to_string()));
    }
}
