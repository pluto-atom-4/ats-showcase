use std::collections::VecDeque;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::HistoryConfig;

pub const HISTORY_MAX: usize = 500;

#[derive(Serialize, Deserialize)]
struct Record {
    prompt: String,
}

/// Submitted prompts, oldest first, persisted as JSON Lines when `path` is set.
#[derive(Debug, Default)]
pub struct JsonlHistory {
    path: Option<PathBuf>,
    entries: VecDeque<String>,
}

impl JsonlHistory {
    /// Returns the history plus a startup warning when the file is unreadable or has corrupt lines.
    pub fn load(path: &Path) -> (Self, Option<String>) {
        let mut history = Self {
            path: Some(path.to_path_buf()),
            entries: VecDeque::new(),
        };
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (history, None),
            Err(e) => {
                // Unset path: saving would overwrite a file we could not read.
                history.path = None;
                let warning = format!(
                    "prompt history unreadable ({}): {e}; not saved this session",
                    path.display()
                );
                return (history, Some(warning));
            }
        };
        let mut corrupt = 0usize;
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            match serde_json::from_str::<Record>(line) {
                Ok(record) => insert_unique(&mut history.entries, record.prompt.trim()),
                Err(_) => corrupt += 1,
            }
        }
        truncate_to_max(&mut history.entries);
        let warning = (corrupt > 0).then(|| {
            format!(
                "prompt history: skipped {corrupt} corrupt line(s) in {}",
                path.display()
            )
        });
        (history, warning)
    }

    #[cfg(test)]
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn add(&mut self, line: &str) -> io::Result<()> {
        let prompt = line.trim();
        if prompt.is_empty() {
            return Ok(());
        }
        insert_unique(&mut self.entries, prompt);
        truncate_to_max(&mut self.entries);
        self.save()
    }

    pub fn latest(&self) -> Option<&str> {
        self.entries.back().map(String::as_str)
    }

    pub fn recent(&self, n: usize) -> Vec<&str> {
        self.entries
            .iter()
            .rev()
            .take(n)
            .map(String::as_str)
            .collect()
    }

    pub fn newest(&self, index: usize) -> Option<&str> {
        self.entries.iter().rev().nth(index).map(String::as_str)
    }

    fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut text = String::new();
        for entry in &self.entries {
            let record = Record {
                prompt: entry.clone(),
            };
            text.push_str(&serde_json::to_string(&record).map_err(io::Error::other)?);
            text.push('\n');
        }
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        fs::write(&tmp, text)?;
        fs::rename(&tmp, path)
    }
}

fn insert_unique(entries: &mut VecDeque<String>, prompt: &str) {
    entries.retain(|entry| entry != prompt);
    entries.push_back(prompt.to_owned());
}

fn truncate_to_max(entries: &mut VecDeque<String>) {
    while entries.len() > HISTORY_MAX {
        entries.pop_front();
    }
}

pub trait HistoryStore: Send {
    /// Trims `line`, moves it to the newest slot, and saves. Empty lines are ignored.
    fn add(&mut self, line: &str) -> io::Result<()>;
    fn latest(&self) -> Option<&str>;
    /// Newest first.
    fn recent(&self, n: usize) -> Vec<&str>;
    /// `index` 0 is the newest entry.
    fn newest(&self, index: usize) -> Option<&str>;
}

impl HistoryStore for JsonlHistory {
    fn add(&mut self, line: &str) -> io::Result<()> {
        JsonlHistory::add(self, line)
    }

    fn latest(&self) -> Option<&str> {
        JsonlHistory::latest(self)
    }

    fn recent(&self, n: usize) -> Vec<&str> {
        JsonlHistory::recent(self, n)
    }

    fn newest(&self, index: usize) -> Option<&str> {
        JsonlHistory::newest(self, index)
    }
}

#[derive(Default)]
pub struct MemoryHistory {
    entries: VecDeque<String>,
}

impl HistoryStore for MemoryHistory {
    fn add(&mut self, line: &str) -> io::Result<()> {
        let prompt = line.trim();
        if prompt.is_empty() {
            return Ok(());
        }
        insert_unique(&mut self.entries, prompt);
        truncate_to_max(&mut self.entries);
        Ok(())
    }

    fn latest(&self) -> Option<&str> {
        self.entries.back().map(String::as_str)
    }

    fn recent(&self, n: usize) -> Vec<&str> {
        self.entries
            .iter()
            .rev()
            .take(n)
            .map(String::as_str)
            .collect()
    }

    fn newest(&self, index: usize) -> Option<&str> {
        self.entries.iter().rev().nth(index).map(String::as_str)
    }
}

pub fn build_history(
    config: &HistoryConfig,
    root: &Path,
) -> (Box<dyn HistoryStore>, Option<String>) {
    let (history, warning) = JsonlHistory::load(&config.history_file(root));
    (Box::new(history), warning)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("ats-tui-history-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir.join("ats-tui.history")
    }

    fn assert_history_contract(store: &mut dyn HistoryStore) {
        assert!(store.latest().is_none());
        assert!(store.recent(10).is_empty());
        assert!(store.newest(0).is_none());

        store.add("   ").unwrap();
        assert!(store.latest().is_none());

        store.add("  a  ").unwrap();
        assert_eq!(store.latest(), Some("a"));
        store.add("b").unwrap();
        store.add("a").unwrap();
        assert_eq!(store.recent(10), vec!["a", "b"]);
        assert_eq!(store.recent(1), vec!["a"]);
        assert_eq!(store.newest(0), Some("a"));
        assert_eq!(store.newest(1), Some("b"));
        assert_eq!(store.newest(2), None);

        for i in 0..(HISTORY_MAX + 3) {
            store.add(&format!("line {i}")).unwrap();
        }
        let all = store.recent(usize::MAX);
        assert_eq!(all.len(), HISTORY_MAX);
        assert_eq!(all[0], format!("line {}", HISTORY_MAX + 2));
        assert_eq!(all[HISTORY_MAX - 1], "line 3");
        assert_eq!(store.newest(HISTORY_MAX - 1), Some("line 3"));
        assert_eq!(store.newest(HISTORY_MAX), None);
    }

    #[test]
    fn jsonl_in_memory_satisfies_history_contract() {
        let mut history = JsonlHistory::in_memory();
        assert_history_contract(&mut history);
    }

    #[test]
    fn memory_history_satisfies_history_contract() {
        let mut history = MemoryHistory::default();
        assert_history_contract(&mut history);
    }

    #[test]
    fn add_trims_and_ignores_blank_lines() {
        let mut history = JsonlHistory::in_memory();
        history.add("   ").unwrap();
        history.add("  query python  ").unwrap();
        assert_eq!(history.recent(10), vec!["query python"]);
    }

    #[test]
    fn repeat_moves_entry_to_newest_without_duplicating() {
        let mut history = JsonlHistory::in_memory();
        history.add("a").unwrap();
        history.add("b").unwrap();
        history.add("a").unwrap();
        assert_eq!(history.recent(10), vec!["a", "b"]);
        assert_eq!(history.latest(), Some("a"));
    }

    #[test]
    fn dedupe_is_case_sensitive() {
        let mut history = JsonlHistory::in_memory();
        history.add("Query").unwrap();
        history.add("query").unwrap();
        assert_eq!(history.recent(10), vec!["query", "Query"]);
    }

    #[test]
    fn cap_evicts_oldest_entries() {
        let mut history = JsonlHistory::in_memory();
        for i in 0..=HISTORY_MAX {
            history.add(&format!("line {i}")).unwrap();
        }
        let all = history.recent(usize::MAX);
        assert_eq!(all.len(), HISTORY_MAX);
        assert_eq!(all[0], format!("line {HISTORY_MAX}"));
        assert_eq!(all[HISTORY_MAX - 1], "line 1");
    }

    #[test]
    fn recent_is_newest_first_and_bounded() {
        let mut history = JsonlHistory::in_memory();
        for word in ["a", "b", "c"] {
            history.add(word).unwrap();
        }
        assert_eq!(history.recent(2), vec!["c", "b"]);
        assert!(JsonlHistory::in_memory().latest().is_none());
    }

    #[test]
    fn newest_indexes_from_most_recent_and_ends_at_oldest() {
        let mut history = JsonlHistory::in_memory();
        for word in ["a", "b", "c"] {
            history.add(word).unwrap();
        }
        assert_eq!(history.newest(0), Some("c"));
        assert_eq!(history.newest(2), Some("a"));
        assert_eq!(history.newest(3), None);
    }

    #[test]
    fn add_persists_and_reload_round_trips() {
        let path = scratch("round-trip");
        let (mut history, warning) = JsonlHistory::load(&path);
        assert!(warning.is_none());
        history.add("first").unwrap();
        history.add("second").unwrap();
        let (reloaded, warning) = JsonlHistory::load(&path);
        assert!(warning.is_none());
        assert_eq!(reloaded.recent(10), vec!["second", "first"]);
    }

    #[test]
    fn missing_file_loads_empty_without_warning() {
        let path = scratch("missing");
        let (history, warning) = JsonlHistory::load(&path);
        assert!(history.recent(10).is_empty());
        assert!(warning.is_none());
    }

    #[test]
    fn non_utf8_file_is_not_overwritten_by_submit() {
        let path = scratch("non-utf8");
        let bytes: &[u8] = b"{\"prompt\":\"ok\"}\n\xff\xfe garbage\n";
        fs::write(&path, bytes).unwrap();
        let (mut history, warning) = JsonlHistory::load(&path);
        assert!(warning.is_some());
        assert!(history.add("new entry").is_ok());
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(history.latest(), Some("new entry"));
    }

    #[test]
    fn corrupt_line_is_skipped_with_warning() {
        let path = scratch("corrupt");
        fs::write(
            &path,
            "{\"prompt\":\"keep one\"}\nnot json at all\n\n{\"prompt\":\"keep two\"}\n",
        )
        .unwrap();
        let (history, warning) = JsonlHistory::load(&path);
        assert_eq!(history.recent(10), vec!["keep two", "keep one"]);
        let warning = warning.expect("corrupt line warning");
        assert!(warning.contains("1 corrupt line"), "{warning}");
    }

    #[test]
    fn unreadable_path_loads_empty_with_warning() {
        let path = scratch("unreadable");
        fs::create_dir_all(&path).unwrap();
        let (history, warning) = JsonlHistory::load(&path);
        assert!(history.recent(10).is_empty());
        let warning = warning.expect("unreadable warning");
        assert!(warning.contains("not saved this session"), "{warning}");
    }

    #[test]
    fn failed_save_keeps_entry_in_memory() {
        let path = scratch("failed-save");
        let mut history = JsonlHistory {
            path: Some(path.parent().unwrap().join("no-such-dir").join("h")),
            entries: VecDeque::new(),
        };
        assert!(history.add("kept").is_err());
        assert_eq!(history.latest(), Some("kept"));
    }

    #[test]
    fn load_applies_cap_and_dedupe() {
        let path = scratch("load-cap");
        let mut text = String::new();
        for i in 0..(HISTORY_MAX + 3) {
            text.push_str(&format!("{{\"prompt\":\"p{i}\"}}\n"));
        }
        text.push_str("{\"prompt\":\"p3\"}\n");
        fs::write(&path, text).unwrap();
        let (history, warning) = JsonlHistory::load(&path);
        assert!(warning.is_none());
        assert_eq!(history.recent(usize::MAX).len(), HISTORY_MAX);
        assert_eq!(history.latest(), Some("p3"));
    }

    #[test]
    fn directory_path_warns_and_is_never_overwritten() {
        let path = scratch("dir-path");
        fs::create_dir_all(&path).unwrap();
        let (mut history, warning) = JsonlHistory::load(&path);
        let warning = warning.expect("unreadable warning");
        assert!(warning.contains("unreadable"), "{warning}");
        assert!(history.add("x").is_ok());
        assert!(path.is_dir());
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        assert!(!PathBuf::from(tmp).exists());
    }

    #[test]
    fn memory_history_dedupes_trims_and_caps_at_history_max() {
        let mut history = MemoryHistory::default();
        history.add("  a  ").unwrap();
        history.add("b").unwrap();
        history.add("a").unwrap();
        assert_eq!(history.recent(10), vec!["a", "b"]);
        assert_eq!(history.latest(), Some("a"));
        for i in 0..=HISTORY_MAX {
            history.add(&format!("line {i}")).unwrap();
        }
        let all = history.recent(usize::MAX);
        assert_eq!(all.len(), HISTORY_MAX);
        assert_eq!(all[0], format!("line {HISTORY_MAX}"));
    }

    #[test]
    fn build_history_uses_config_path_relative_to_root() {
        let root = scratch("build-root").parent().unwrap().to_path_buf();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(root.join("data/h.history"), "{\"prompt\":\"from disk\"}\n").unwrap();
        let config = HistoryConfig {
            path: "data/h.history".to_owned(),
        };
        let (history, warning) = build_history(&config, &root);
        assert!(warning.is_none());
        assert_eq!(history.recent(10), vec!["from disk"]);
    }

    #[test]
    fn build_history_missing_file_gives_empty_and_no_warning() {
        let root = scratch("build-missing").parent().unwrap().to_path_buf();
        let (history, warning) = build_history(&HistoryConfig::default(), &root);
        assert!(warning.is_none());
        assert!(history.recent(10).is_empty());
    }
}
