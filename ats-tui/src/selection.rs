use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRow {
    pub id: String,
    pub posted_date: Option<String>,
    pub title: String,
    pub company: String,
    pub location: String,
    pub status: String,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SelectorState {
    rows: Vec<JobRow>,
    selected: BTreeSet<usize>,
    cursor: usize,
    confirm_pending: bool,
}

impl SelectorState {
    pub fn new(rows: Vec<JobRow>) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }

    pub fn rows(&self) -> &[JobRow] {
        &self.rows
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_selected(&self, index: usize) -> bool {
        self.selected.contains(&index)
    }

    pub fn move_cursor(&mut self, delta: isize) {
        if self.rows.is_empty() {
            self.cursor = 0;
            return;
        }
        let max = (self.rows.len() - 1) as isize;
        self.cursor = (self.cursor as isize + delta).clamp(0, max) as usize;
    }

    pub fn toggle_at_cursor(&mut self) {
        if self.rows.is_empty() {
            return;
        }
        if !self.selected.remove(&self.cursor) {
            self.selected.insert(self.cursor);
        }
        self.confirm_pending = false;
    }

    /// Arms confirm only when at least one row is selected.
    pub fn request_confirm(&mut self) -> bool {
        self.confirm_pending = !self.selected.is_empty();
        self.confirm_pending
    }

    pub fn confirm_armed(&self) -> bool {
        self.confirm_pending
    }

    pub fn disarm(&mut self) {
        self.confirm_pending = false;
    }

    /// Clears the armed confirm and the whole selection.
    // Reserved for cancel key binding; test-only today.
    #[allow(dead_code)]
    pub fn cancel(&mut self) {
        self.confirm_pending = false;
        self.selected.clear();
    }

    /// Returns selected ids in row order; `None` unless confirm was armed.
    pub fn confirm(&mut self) -> Option<Vec<String>> {
        if !self.confirm_pending || self.selected.is_empty() {
            return None;
        }
        self.confirm_pending = false;
        Some(
            self.selected
                .iter()
                .map(|&i| self.rows[i].id.clone())
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    fn state(ids: &[&str]) -> SelectorState {
        SelectorState::new(ids.iter().map(|id| row(id)).collect())
    }

    #[test]
    fn toggle_at_cursor_selects_then_deselects() {
        let mut s = state(&["a", "b"]);
        s.toggle_at_cursor();
        assert!(s.is_selected(0));
        assert!(!s.is_selected(1));
        s.toggle_at_cursor();
        assert!(!s.is_selected(0));
    }

    #[test]
    fn move_cursor_clamps_to_list_bounds() {
        let mut s = state(&["a", "b"]);
        s.move_cursor(5);
        assert_eq!(s.cursor(), 1);
        s.move_cursor(-9);
        assert_eq!(s.cursor(), 0);
    }

    #[test]
    fn toggle_clears_pending_confirm() {
        let mut s = state(&["a"]);
        s.toggle_at_cursor();
        assert!(s.request_confirm());
        s.toggle_at_cursor();
        assert_eq!(s.confirm(), None);
    }

    #[test]
    fn request_confirm_needs_a_selection() {
        let mut s = state(&["a"]);
        assert!(!s.request_confirm());
        assert_eq!(s.confirm(), None);
    }

    #[test]
    fn confirm_returns_selected_ids_in_row_order_once() {
        let mut s = state(&["a", "b", "c"]);
        s.move_cursor(2);
        s.toggle_at_cursor();
        s.move_cursor(-2);
        s.toggle_at_cursor();
        assert!(s.request_confirm());
        assert_eq!(s.confirm(), Some(vec!["a".to_string(), "c".to_string()]));
        assert_eq!(s.confirm(), None);
    }

    #[test]
    fn cancel_clears_selection_and_pending_confirm() {
        let mut s = state(&["a", "b"]);
        s.toggle_at_cursor();
        assert!(s.request_confirm());
        s.cancel();
        assert!(!s.is_selected(0));
        assert_eq!(s.confirm(), None);
    }

    #[test]
    fn request_confirm_arms_and_disarm_keeps_selection() {
        let mut s = state(&["a"]);
        s.toggle_at_cursor();
        assert!(!s.confirm_armed());
        assert!(s.request_confirm());
        assert!(s.confirm_armed());
        s.disarm();
        assert!(!s.confirm_armed());
        assert!(s.is_selected(0));
        assert_eq!(s.confirm(), None);
    }

    #[test]
    fn empty_list_is_safe_for_every_method() {
        let mut s = SelectorState::new(Vec::new());
        s.toggle_at_cursor();
        s.move_cursor(1);
        assert_eq!(s.cursor(), 0);
        assert!(!s.is_selected(0));
        assert!(!s.request_confirm());
        assert_eq!(s.confirm(), None);
        s.cancel();
        assert!(s.rows().is_empty());
    }
}
