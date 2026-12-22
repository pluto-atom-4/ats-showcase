use std::ops::Deref;

pub const RESPONSE_CAP: usize = 10_000;

#[derive(Debug, Default)]
pub struct ResponseLog {
    lines: Vec<String>,
    progress: Option<usize>,
    scroll_offset: usize,
    unseen: bool,
}

impl ResponseLog {
    pub fn push(&mut self, line: String) {
        self.lines.push(line);
        self.grew(1);
        self.trim();
    }

    pub fn extend<I: IntoIterator<Item = String>>(&mut self, lines: I) {
        let before = self.lines.len();
        self.lines.extend(lines);
        self.grew(self.lines.len() - before);
        self.trim();
    }

    /// Distance in entries above the tail; 0 means following the tail.
    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    pub fn has_unseen_output(&self) -> bool {
        self.unseen
    }

    /// Negative `delta` scrolls toward the tail; not clamped above, render clamps.
    #[allow(dead_code)] // wired by #1511
    pub fn scroll_by(&mut self, delta: isize) {
        self.scroll_offset = self.scroll_offset.saturating_add_signed(delta);
        if self.scroll_offset == 0 {
            self.unseen = false;
        }
    }

    pub fn pop(&mut self) -> Option<String> {
        let line = self.lines.pop()?;
        if self.progress == Some(self.lines.len()) {
            self.progress = None;
        }
        self.scroll_offset = self.scroll_offset.saturating_sub(1);
        if self.scroll_offset == 0 {
            self.unseen = false;
        }
        Some(line)
    }

    pub fn set_progress(&mut self, line: String) {
        match self.progress {
            Some(i) if i < self.lines.len() => self.lines[i] = line,
            _ => {
                self.lines.push(line);
                self.progress = Some(self.lines.len() - 1);
                self.grew(1);
            }
        }
        self.trim();
    }

    pub fn clear_progress(&mut self) {
        self.progress = None;
    }

    /// Keeps the viewed lines fixed while scrolled up.
    fn grew(&mut self, added: usize) {
        if added == 0 || self.scroll_offset == 0 {
            return;
        }
        self.scroll_offset += added;
        self.unseen = true;
    }

    fn trim(&mut self) {
        let drained = self.lines.len().saturating_sub(RESPONSE_CAP);
        if drained == 0 {
            return;
        }
        self.lines.drain(..drained);
        self.progress = self.progress.and_then(|i| i.checked_sub(drained));
    }
}

impl Deref for ResponseLog {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.lines
    }
}

impl From<Vec<String>> for ResponseLog {
    fn from(lines: Vec<String>) -> Self {
        let mut log = Self {
            lines,
            ..Self::default()
        };
        log.trim();
        log
    }
}

impl PartialEq<Vec<String>> for ResponseLog {
    fn eq(&self, other: &Vec<String>) -> bool {
        self.lines == *other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(range: std::ops::Range<usize>) -> Vec<String> {
        range.map(|i| i.to_string()).collect()
    }

    #[test]
    fn push_appends() {
        let mut log = ResponseLog::default();
        log.push("a".into());
        log.push("b".into());
        assert_eq!(log.len(), 2);
        assert_eq!(log[1], "b");
    }

    #[test]
    fn push_trims_oldest_at_cap() {
        let mut log = ResponseLog::from(numbered(0..RESPONSE_CAP));
        log.push("new".into());
        assert_eq!(log.len(), RESPONSE_CAP);
        assert_eq!(log[0], "1");
        assert_eq!(log[RESPONSE_CAP - 1], "new");
    }

    #[test]
    fn extend_appends_and_trims() {
        let mut log = ResponseLog::default();
        log.extend(numbered(0..RESPONSE_CAP + 3));
        assert_eq!(log.len(), RESPONSE_CAP);
        assert_eq!(log[0], "3");
    }

    #[test]
    fn pop_returns_last_and_empty_is_none() {
        let mut log = ResponseLog::from(vec!["a".to_string(), "b".to_string()]);
        assert_eq!(log.pop().as_deref(), Some("b"));
        assert_eq!(log.pop().as_deref(), Some("a"));
        assert_eq!(log.pop(), None);
    }

    #[test]
    fn set_progress_pushes_when_unset() {
        let mut log = ResponseLog::default();
        log.push("a".into());
        log.set_progress("p".into());
        assert_eq!(log, vec!["a".to_string(), "p".to_string()]);
    }

    #[test]
    fn set_progress_replaces_in_place() {
        let mut log = ResponseLog::default();
        log.push("a".into());
        log.set_progress("p1".into());
        log.push("b".into());
        log.set_progress("p2".into());
        assert_eq!(
            log,
            vec!["a".to_string(), "p2".to_string(), "b".to_string()]
        );
    }

    #[test]
    fn progress_index_shifts_on_trim() {
        let mut log = ResponseLog::from(vec!["a".to_string(), "b".to_string()]);
        log.set_progress("p".into());
        log.extend(numbered(0..RESPONSE_CAP - 2));
        assert_eq!(log.len(), RESPONSE_CAP);
        assert_eq!(log[0], "b");
        assert_eq!(log[1], "p");
        log.set_progress("q".into());
        assert_eq!(log[1], "q");
        assert_eq!(log.len(), RESPONSE_CAP);
    }

    #[test]
    fn progress_clears_when_its_line_is_dropped() {
        let mut log = ResponseLog::default();
        log.set_progress("p".into());
        log.extend(numbered(0..RESPONSE_CAP));
        assert_eq!(log[0], "0");
        log.set_progress("q".into());
        assert_eq!(log.len(), RESPONSE_CAP);
        assert_eq!(log[0], "1");
        assert_eq!(log[RESPONSE_CAP - 1], "q");
    }

    #[test]
    fn clear_progress_keeps_lines() {
        let mut log = ResponseLog::default();
        log.set_progress("p".into());
        log.clear_progress();
        assert_eq!(log.len(), 1);
        log.set_progress("q".into());
        assert_eq!(log, vec!["p".to_string(), "q".to_string()]);
    }

    #[test]
    fn pop_clears_progress_when_popped() {
        let mut log = ResponseLog::default();
        log.push("a".into());
        log.set_progress("p".into());
        assert_eq!(log.pop().as_deref(), Some("p"));
        log.set_progress("q".into());
        assert_eq!(log, vec!["a".to_string(), "q".to_string()]);
    }

    #[test]
    fn from_vec_trims_to_cap() {
        let log = ResponseLog::from(numbered(0..RESPONSE_CAP + 2));
        assert_eq!(log.len(), RESPONSE_CAP);
        assert_eq!(log[0], "2");
    }

    #[test]
    fn scroll_by_saturates_at_zero_and_is_not_clamped_above() {
        let mut log = ResponseLog::from(numbered(0..2));
        log.scroll_by(-5);
        assert_eq!(log.scroll_offset(), 0);
        log.scroll_by(100);
        assert_eq!(log.scroll_offset(), 100);
        log.scroll_by(-30);
        assert_eq!(log.scroll_offset(), 70);
        log.scroll_by(-500);
        assert_eq!(log.scroll_offset(), 0);
    }

    #[test]
    fn pop_while_scrolled_shifts_offset_and_clears_unseen_at_tail() {
        let mut log = ResponseLog::from(numbered(0..5));
        log.scroll_by(2);
        log.push("new".into());
        assert_eq!(log.scroll_offset(), 3);
        assert_eq!(log.pop().as_deref(), Some("new"));
        assert_eq!(log.scroll_offset(), 2);
        assert!(log.has_unseen_output());
        log.pop();
        log.pop();
        assert_eq!(log.scroll_offset(), 0);
        assert!(!log.has_unseen_output());
    }

    #[test]
    fn push_at_tail_keeps_offset_and_no_unseen() {
        let mut log = ResponseLog::default();
        log.push("a".into());
        log.push("b".into());
        assert_eq!(log.scroll_offset(), 0);
        assert!(!log.has_unseen_output());
    }

    #[test]
    fn push_while_scrolled_keeps_position_and_sets_unseen() {
        let mut log = ResponseLog::from(numbered(0..5));
        log.scroll_by(2);
        log.push("new".into());
        assert_eq!(log.scroll_offset(), 3);
        assert!(log.has_unseen_output());
        log.extend(numbered(0..2));
        assert_eq!(log.scroll_offset(), 5);
        log.set_progress("p".into());
        assert_eq!(log.scroll_offset(), 6);
    }

    #[test]
    fn replacing_progress_while_scrolled_does_not_move_offset() {
        let mut log = ResponseLog::default();
        log.set_progress("p1".into());
        log.scroll_by(1);
        log.set_progress("p2".into());
        assert_eq!(log.scroll_offset(), 1);
        assert!(!log.has_unseen_output());
    }

    #[test]
    fn unseen_clears_when_back_at_tail() {
        let mut log = ResponseLog::from(numbered(0..5));
        log.scroll_by(1);
        log.push("new".into());
        assert!(log.has_unseen_output());
        log.scroll_by(-2);
        assert_eq!(log.scroll_offset(), 0);
        assert!(!log.has_unseen_output());
    }
}
