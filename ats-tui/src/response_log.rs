use std::ops::Deref;

#[allow(dead_code)]
pub const RESPONSE_CAP: usize = 10_000;

#[allow(dead_code)]
#[derive(Debug, Default)]
pub struct ResponseLog {
    lines: Vec<String>,
    progress: Option<usize>,
}

#[allow(dead_code)]
impl ResponseLog {
    pub fn push(&mut self, line: String) {
        self.lines.push(line);
        self.trim();
    }

    pub fn extend<I: IntoIterator<Item = String>>(&mut self, lines: I) {
        self.lines.extend(lines);
        self.trim();
    }

    pub fn pop(&mut self) -> Option<String> {
        let line = self.lines.pop()?;
        if self.progress == Some(self.lines.len()) {
            self.progress = None;
        }
        Some(line)
    }

    pub fn set_progress(&mut self, line: String) {
        match self.progress {
            Some(i) if i < self.lines.len() => self.lines[i] = line,
            _ => {
                self.lines.push(line);
                self.progress = Some(self.lines.len() - 1);
            }
        }
        self.trim();
    }

    pub fn clear_progress(&mut self) {
        self.progress = None;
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
            progress: None,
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
}
