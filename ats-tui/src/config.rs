use std::io;
use std::path::{Component, Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::de::{self, Deserializer};
use serde::Deserialize;
use thiserror::Error;
use toml::{Table, Value};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(from = "ConfigFile")]
pub struct Config {
    pub test_section: TestSection,
    pub layout: Option<LayoutSection>,
    pub borders: Borders,
    pub suggest: SuggestConfig,
    pub keys: KeysConfig,
    pub log: LogConfig,
    pub history: HistoryConfig,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ConfigFile {
    test_section: TestSection,
    layout: LayoutFile,
    suggest: SuggestConfig,
    keys: KeysConfig,
    log: LogConfig,
    history: HistoryConfig,
}

impl From<ConfigFile> for Config {
    fn from(file: ConfigFile) -> Self {
        Self {
            test_section: file.test_section,
            layout: Some(file.layout.layout),
            borders: file.layout.borders,
            suggest: file.suggest,
            keys: file.keys,
            log: file.log,
            history: file.history,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        ConfigFile::default().into()
    }
}

/// A single key press: modifiers plus one key code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub modifiers: KeyModifiers,
    pub code: KeyCode,
}

impl Chord {
    pub const DEFAULT_HELP: Chord = Chord {
        modifiers: KeyModifiers::ALT,
        code: KeyCode::Char('h'),
    };

    const fn alt_digit(digit: char) -> Chord {
        Chord {
            modifiers: KeyModifiers::ALT,
            code: KeyCode::Char(digit),
        }
    }

    /// Parses `mod+...+key` case-insensitively; reserved chords are rejected at deserialize time.
    pub fn parse(text: &str) -> Result<Chord, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("empty key chord".to_owned());
        }
        let tokens: Vec<&str> = text.split('+').map(str::trim).collect();
        let (key, modifier_tokens) = tokens.split_last().expect("split yields one token");
        let mut modifiers = KeyModifiers::NONE;
        for token in modifier_tokens {
            modifiers |= match token.to_ascii_lowercase().as_str() {
                "alt" => KeyModifiers::ALT,
                "ctrl" => KeyModifiers::CONTROL,
                "shift" => KeyModifiers::SHIFT,
                "" => return Err(format!("empty token in key chord `{text}`")),
                _ => return Err(format!("unknown modifier `{token}`")),
            };
        }
        Ok(Chord {
            modifiers,
            code: parse_key(key, text)?,
        })
    }

    /// Matches one press; letters ignore case and SHIFT, BackTab counts as Tab+SHIFT, other modifiers exact.
    pub fn matches(&self, key: &KeyEvent) -> bool {
        normalize(key.code, key.modifiers) == normalize(self.code, self.modifiers)
    }

    /// Title-case display such as `Alt+h`; round-trips through `parse`.
    pub fn label(&self) -> String {
        let mut parts = Vec::new();
        if self.modifiers.contains(KeyModifiers::CONTROL) {
            parts.push("Ctrl".to_owned());
        }
        if self.modifiers.contains(KeyModifiers::ALT) {
            parts.push("Alt".to_owned());
        }
        if self.modifiers.contains(KeyModifiers::SHIFT) {
            parts.push("Shift".to_owned());
        }
        parts.push(key_label(self.code));
        parts.join("+")
    }

    fn reserved_for(&self) -> Option<&'static str> {
        let ctrl = self.modifiers.contains(KeyModifiers::CONTROL);
        let alt = self.modifiers.contains(KeyModifiers::ALT);
        let types_text = self.modifiers.difference(KeyModifiers::SHIFT).is_empty();
        let shift_only = self.modifiers == KeyModifiers::SHIFT;
        match self.code {
            KeyCode::Char('c') if ctrl => Some("quit"),
            KeyCode::Char('q') if alt => Some("quit"),
            KeyCode::Char(c) if alt && c.is_ascii_digit() => Some("pane focus"),
            // Shift+letter is bindable; it takes that capital away from the prompt.
            KeyCode::Char(c) if types_text && !(shift_only && c.is_ascii_alphabetic()) => {
                Some("prompt text entry")
            }
            KeyCode::Enter if types_text => Some("prompt submit"),
            KeyCode::Tab if !shift_only => Some("suggestion accept"),
            KeyCode::Esc => Some("suggestion dismiss"),
            KeyCode::Backspace => Some("prompt editing"),
            _ => None,
        }
    }
}

fn parse_key(token: &str, text: &str) -> Result<KeyCode, String> {
    match token.to_ascii_lowercase().as_str() {
        "" => Err(format!("missing key in key chord `{text}`")),
        "esc" => Ok(KeyCode::Esc),
        "tab" => Ok(KeyCode::Tab),
        "backspace" => Ok(KeyCode::Backspace),
        "enter" => Ok(KeyCode::Enter),
        "alt" | "ctrl" | "shift" => Err(format!("missing key after modifier `{token}`")),
        _ => {
            let mut chars = token.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_graphic() => {
                    Ok(KeyCode::Char(c.to_ascii_lowercase()))
                }
                _ => Err(format!("unknown key `{token}`")),
            }
        }
    }
}

// crossterm reports shifted letters as uppercase Char and Shift+Tab as BackTab.
fn normalize(code: KeyCode, modifiers: KeyModifiers) -> (KeyCode, KeyModifiers) {
    match code {
        KeyCode::Char(c) if c.is_ascii_alphabetic() => (
            KeyCode::Char(c.to_ascii_lowercase()),
            modifiers.difference(KeyModifiers::SHIFT),
        ),
        KeyCode::BackTab => (KeyCode::Tab, modifiers | KeyModifiers::SHIFT),
        _ => (code, modifiers),
    }
}

fn key_label(code: KeyCode) -> String {
    match code {
        KeyCode::Char(c) => c.to_string(),
        KeyCode::Esc => "Esc".to_owned(),
        KeyCode::Tab => "Tab".to_owned(),
        KeyCode::Backspace => "Backspace".to_owned(),
        KeyCode::Enter => "Enter".to_owned(),
        other => format!("{other:?}"),
    }
}

impl<'de> Deserialize<'de> for Chord {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let chord = Chord::parse(&text).map_err(<D::Error as de::Error>::custom)?;
        reject_reserved(chord)
    }
}

fn reject_reserved<E: de::Error>(chord: Chord) -> Result<Chord, E> {
    match chord.reserved_for() {
        Some(binding) => Err(E::custom(format!(
            "{} is reserved for {binding}",
            chord.label()
        ))),
        None => Ok(chord),
    }
}

/// A pane focus chord: its own `Alt+digit` default, or any chord that is not reserved.
fn focus_chord<'de, D: Deserializer<'de>>(deserializer: D, digit: char) -> Result<Chord, D::Error> {
    let text = String::deserialize(deserializer)?;
    let chord = Chord::parse(&text).map_err(<D::Error as de::Error>::custom)?;
    if chord == Chord::alt_digit(digit) {
        return Ok(chord);
    }
    reject_reserved(chord)
}

// serde's `deserialize_with` takes no extra arguments, so each focus field needs its own wrapper.
fn focus_prompt_chord<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Chord, D::Error> {
    focus_chord(deserializer, '1')
}

fn focus_response_chord<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Chord, D::Error> {
    focus_chord(deserializer, '2')
}

fn focus_sessions_chord<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Chord, D::Error> {
    focus_chord(deserializer, '3')
}

/// The `[keys]` table.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct KeysConfig {
    pub help: Chord,
    #[serde(deserialize_with = "focus_prompt_chord")]
    pub focus_prompt: Chord,
    #[serde(deserialize_with = "focus_response_chord")]
    pub focus_response: Chord,
    #[serde(deserialize_with = "focus_sessions_chord")]
    pub focus_sessions: Chord,
    pub jobs: Chord,
}

impl Default for KeysConfig {
    fn default() -> Self {
        Self {
            help: Chord::DEFAULT_HELP,
            focus_prompt: Chord::alt_digit('1'),
            focus_response: Chord::alt_digit('2'),
            focus_sessions: Chord::alt_digit('3'),
            jobs: Chord {
                modifiers: KeyModifiers::ALT,
                code: KeyCode::Char('j'),
            },
        }
    }
}

/// Rejects two keys sharing one chord; the error names both keys and sets `key` to the later one.
fn check_key_clashes(keys: &KeysConfig) -> Result<(), (&'static str, String)> {
    let bindings = [
        ("keys.help", keys.help),
        ("keys.focus_prompt", keys.focus_prompt),
        ("keys.focus_response", keys.focus_response),
        ("keys.focus_sessions", keys.focus_sessions),
        ("keys.jobs", keys.jobs),
    ];
    for (i, (name, chord)) in bindings.iter().enumerate() {
        if let Some((other, _)) = bindings[..i].iter().find(|(_, other)| other == chord) {
            return Err((
                name,
                format!("{other} and {name} are both bound to {}", chord.label()),
            ));
        }
    }
    Ok(())
}

const DEFAULT_LOG_FILE: &str = "ats-tui.log";

const DEFAULT_LOG_LEVEL: &str = "info";
const LOG_LEVELS: [&str; 5] = ["error", "warn", "info", "debug", "trace"];

/// The `[log]` table.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct LogConfig {
    #[serde(deserialize_with = "deserialize_log_level")]
    pub level: String,
    pub path: String,
}

impl Default for LogConfig {
    fn default() -> Self {
        Self {
            level: DEFAULT_LOG_LEVEL.to_owned(),
            path: DEFAULT_LOG_FILE.to_owned(),
        }
    }
}

impl LogConfig {
    /// Resolves `path` against `root`; an absolute path is kept as-is.
    pub fn log_file(&self, root: &Path) -> PathBuf {
        root.join(&self.path)
    }
}

fn deserialize_log_level<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let text = String::deserialize(deserializer)?;
    let lower = text.to_ascii_lowercase();
    if LOG_LEVELS.contains(&lower.as_str()) {
        Ok(lower)
    } else {
        Err(de::Error::custom(format!(
            "unknown log level `{text}`, expected one of: {}",
            LOG_LEVELS.join(", ")
        )))
    }
}

const DEFAULT_HISTORY_FILE: &str = "ats-tui.history";

/// The `[history]` table.
#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct HistoryConfig {
    #[serde(deserialize_with = "deserialize_history_path")]
    pub path: String,
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            path: DEFAULT_HISTORY_FILE.to_owned(),
        }
    }
}

impl HistoryConfig {
    /// Resolves `path` against `root`; an absolute path is kept as-is.
    pub fn history_file(&self, root: &Path) -> PathBuf {
        root.join(&self.path)
    }
}

fn deserialize_history_path<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<String, D::Error> {
    let text = String::deserialize(deserializer)?;
    let has_parent = Path::new(&text)
        .components()
        .any(|component| component == Component::ParentDir);
    if text.is_empty() || has_parent {
        Err(de::Error::custom(
            "history.path must be non-empty and must not contain '..'",
        ))
    } else {
        Ok(text)
    }
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct SuggestConfig {
    /// Unknown names fall back to DEFAULT_MATCHER in matcher::build_matcher.
    pub matcher: String,
}

impl Default for SuggestConfig {
    fn default() -> Self {
        Self {
            matcher: crate::matcher::DEFAULT_MATCHER.to_string(),
        }
    }
}

impl Config {
    pub fn into_layout(self) -> LayoutSection {
        self.layout.unwrap_or_else(LayoutSection::builtin)
    }
}

#[derive(Debug, Deserialize, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct TestSection {
    #[serde(default)]
    pub value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Borders {
    #[default]
    Lines,
    Contrast,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutSection {
    pub direction: Option<Direction>,
    pub panes: Vec<Cell>,
}

#[derive(Debug, PartialEq, Eq)]
struct LayoutFile {
    layout: LayoutSection,
    borders: Borders,
}

impl Default for LayoutFile {
    fn default() -> Self {
        Self {
            layout: LayoutSection::builtin(),
            borders: Borders::default(),
        }
    }
}

impl<'de> Deserialize<'de> for LayoutFile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        parse_layout(&raw).map_err(<D::Error as de::Error>::custom)
    }
}

/// One slot of a group: a pane or a pair, sized as a percentage of its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cell {
    pub size: u16,
    pub node: Node,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Pane(&'static str),
    Group(Vec<Cell>),
}

const PANE_NAMES: [&str; 3] = ["prompt", "response", "sessions"];
const SHAPE_MSG: &str =
    "layout panes must be 3 entries in a row, 2 entries `response` then `prompt`, \
    or 2 entries: one pane and one pair";
const DIRECTION_MSG: &str = "direction must be \"horizontal\" or \"vertical\"";
const BORDERS_MSG: &str = "borders must be \"lines\" or \"contrast\"";

impl LayoutSection {
    pub fn builtin() -> Self {
        Self {
            direction: None,
            panes: vec![
                Cell {
                    size: 30,
                    node: Node::Pane("prompt"),
                },
                Cell {
                    size: 50,
                    node: Node::Pane("response"),
                },
                Cell {
                    size: 20,
                    node: Node::Pane("sessions"),
                },
            ],
        }
    }
}

/// Validates in fixed order (shape, unknown keys, names, sizes, sums, direction, borders); first error wins.
fn parse_layout(raw: &Value) -> Result<LayoutFile, String> {
    let table = raw.as_table().ok_or("layout must be a table")?;
    let Some(panes) = table.get("panes") else {
        reject_unknown_keys(table, &LAYOUT_KEYS, "layout")?;
        if table.contains_key("direction") {
            return Err(SHAPE_MSG.to_owned());
        }
        return Ok(LayoutFile {
            layout: LayoutSection::builtin(),
            borders: parse_borders(table)?,
        });
    };
    let entries = panes.as_array().ok_or(SHAPE_MSG)?;
    let nodes = shape(entries)?;
    reject_unknown_layout_keys(table, &nodes)?;
    let mut seen: Vec<&'static str> = Vec::new();
    for leaf in leaf_tables(&nodes) {
        let name = pane_name(leaf)?;
        if seen.contains(&name) {
            return Err(format!("pane `{name}` appears more than once"));
        }
        seen.push(name);
    }
    let panes = nodes
        .iter()
        .map(build_cell)
        .collect::<Result<Vec<_>, _>>()?;
    if sum_of(&panes) != 100 {
        return Err(format!("root sizes sum to {}, need 100", sum_of(&panes)));
    }
    for cell in &panes {
        if let Node::Group(children) = &cell.node {
            if sum_of(children) != 100 {
                return Err(format!("pair sizes sum to {}, need 100", sum_of(children)));
            }
        }
    }
    let direction = parse_direction(table, &panes)?;
    Ok(LayoutFile {
        layout: LayoutSection { direction, panes },
        borders: parse_borders(table)?,
    })
}

const LAYOUT_KEYS: [&str; 3] = ["panes", "direction", "borders"];
const PANE_KEYS: [&str; 2] = ["name", "size"];
const PAIR_KEYS: [&str; 2] = ["size", "panes"];

fn reject_unknown_layout_keys(table: &Table, nodes: &[RawNode]) -> Result<(), String> {
    reject_unknown_keys(table, &LAYOUT_KEYS, "layout")?;
    for node in nodes {
        match node {
            RawNode::Single(pane) => reject_unknown_keys(pane, &PANE_KEYS, "layout pane")?,
            RawNode::Pair(pair, kids) => {
                reject_unknown_keys(pair, &PAIR_KEYS, "layout pair")?;
                for kid in kids {
                    reject_unknown_keys(kid, &PANE_KEYS, "layout pair pane")?;
                }
            }
        }
    }
    Ok(())
}

fn reject_unknown_keys(table: &Table, allowed: &[&str], place: &str) -> Result<(), String> {
    match table.keys().find(|key| !allowed.contains(&key.as_str())) {
        None => Ok(()),
        Some(key) => Err(format!(
            "unknown key `{key}` in {place}, allowed: {}",
            allowed.join(", ")
        )),
    }
}

enum RawNode<'a> {
    Single(&'a Table),
    Pair(&'a Table, [&'a Table; 2]),
}

fn shape(entries: &[Value]) -> Result<Vec<RawNode<'_>>, String> {
    let tables = entries
        .iter()
        .map(|entry| entry.as_table().ok_or(SHAPE_MSG))
        .collect::<Result<Vec<_>, _>>()?;
    let pairs = tables.iter().filter(|t| t.contains_key("panes")).count();
    match (tables.len(), pairs) {
        (3, 0) => Ok(tables.into_iter().map(RawNode::Single).collect()),
        (2, 0) => {
            check_flat_two(&tables)?;
            Ok(tables.into_iter().map(RawNode::Single).collect())
        }
        (2, 1) => tables
            .into_iter()
            .map(|table| match table.get("panes") {
                None => Ok(RawNode::Single(table)),
                Some(children) => Ok(RawNode::Pair(table, pair_children(children)?)),
            })
            .collect(),
        _ => Err(SHAPE_MSG.to_owned()),
    }
}

fn check_flat_two(tables: &[&Table]) -> Result<(), String> {
    let names: Vec<Option<&str>> = tables
        .iter()
        .map(|table| table.get("name").and_then(Value::as_str))
        .collect();
    if !names.contains(&Some("prompt")) {
        return Err("layout must include the `prompt` pane".to_owned());
    }
    if names != [Some("response"), Some("prompt")] {
        return Err("2-pane layout must be `response` then `prompt`".to_owned());
    }
    Ok(())
}

fn pair_children(value: &Value) -> Result<[&Table; 2], String> {
    let kids = value
        .as_array()
        .ok_or(SHAPE_MSG)?
        .iter()
        .map(|kid| {
            kid.as_table()
                .filter(|t| !t.contains_key("panes"))
                .ok_or(SHAPE_MSG)
        })
        .collect::<Result<Vec<_>, _>>()?;
    <[&Table; 2]>::try_from(kids).map_err(|_| SHAPE_MSG.to_owned())
}

fn leaf_tables<'a>(nodes: &[RawNode<'a>]) -> Vec<&'a Table> {
    nodes
        .iter()
        .flat_map(|node| match node {
            RawNode::Single(table) => vec![*table],
            RawNode::Pair(_, kids) => kids.to_vec(),
        })
        .collect()
}

fn pane_name(table: &Table) -> Result<&'static str, String> {
    let value = table.get("name").ok_or("pane name missing")?;
    PANE_NAMES
        .iter()
        .copied()
        .find(|known| value.as_str() == Some(*known))
        .ok_or_else(|| format!("unknown pane name {value}, expected prompt, response or sessions"))
}

fn build_cell(node: &RawNode) -> Result<Cell, String> {
    match node {
        RawNode::Single(table) => leaf_cell(table),
        RawNode::Pair(table, kids) => {
            let [first, second] = *kids;
            let label = format!("pair `{}` and `{}`", pane_name(first)?, pane_name(second)?);
            Ok(Cell {
                size: size_of(table, &label)?,
                node: Node::Group(vec![leaf_cell(first)?, leaf_cell(second)?]),
            })
        }
    }
}

fn leaf_cell(table: &Table) -> Result<Cell, String> {
    let name = pane_name(table)?;
    Ok(Cell {
        size: size_of(table, &format!("pane `{name}`"))?,
        node: Node::Pane(name),
    })
}

fn size_of(table: &Table, label: &str) -> Result<u16, String> {
    table
        .get("size")
        .and_then(Value::as_integer)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|size| (1..=100).contains(size))
        .ok_or_else(|| format!("size of {label} must be a whole number from 1 to 100"))
}

fn parse_borders(table: &Table) -> Result<Borders, String> {
    match table.get("borders").map(Value::as_str) {
        None | Some(Some("lines")) => Ok(Borders::Lines),
        Some(Some("contrast")) => Ok(Borders::Contrast),
        Some(_) => Err(BORDERS_MSG.to_owned()),
    }
}

fn sum_of(cells: &[Cell]) -> u32 {
    cells.iter().map(|cell| u32::from(cell.size)).sum()
}

fn parse_direction(table: &Table, panes: &[Cell]) -> Result<Option<Direction>, String> {
    let direction = match table.get("direction").map(Value::as_str) {
        None => None,
        Some(Some("horizontal")) => Some(Direction::Horizontal),
        Some(Some("vertical")) => Some(Direction::Vertical),
        Some(_) => return Err(DIRECTION_MSG.to_owned()),
    };
    let has_pair = panes.iter().any(|cell| matches!(cell.node, Node::Group(_)));
    if direction.is_none() && has_pair {
        return Err("pair layout needs direction = \"horizontal\" or \"vertical\"".to_owned());
    }
    Ok(direction)
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config file not found: {}", .0.display())]
    MissingExplicit(PathBuf),
    #[error("cannot read config {}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("invalid config {}: {source}", path.display())]
    Syntax {
        path: PathBuf,
        source: Box<toml::de::Error>,
    },
    #[error("invalid config {}, key `{key}`: {source}", path.display())]
    Field {
        path: PathBuf,
        key: String,
        source: Box<toml::de::Error>,
    },
}

/// Reads and parses one TOML config file; a missing file is `MissingExplicit`.
pub fn load(path: &Path) -> Result<Config, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|source| match source.kind() {
        io::ErrorKind::NotFound => ConfigError::MissingExplicit(path.to_path_buf()),
        _ => ConfigError::Io {
            path: path.to_path_buf(),
            source,
        },
    })?;
    let de = toml::Deserializer::parse(&text).map_err(|source| ConfigError::Syntax {
        path: path.to_path_buf(),
        source: Box::new(source),
    })?;
    let config: Config =
        serde_path_to_error::deserialize(de).map_err(|err| ConfigError::Field {
            path: path.to_path_buf(),
            key: err.path().to_string(),
            source: Box::new(err.into_inner()),
        })?;
    // Checked after deserializing: a Value-backed parse drops the span text that field errors carry.
    if text
        .parse::<Table>()
        .is_ok_and(|table| matches!(table.get("debug"), Some(Value::Table(_))))
    {
        return Err(ConfigError::Field {
            path: path.to_path_buf(),
            key: "debug".to_owned(),
            source: Box::new(<toml::de::Error as de::Error>::custom(
                "the [debug] table was renamed to [log]",
            )),
        });
    }
    check_key_clashes(&config.keys).map_err(|(key, message)| ConfigError::Field {
        path: path.to_path_buf(),
        key: key.to_owned(),
        source: Box::new(<toml::de::Error as de::Error>::custom(message)),
    })?;
    Ok(config)
}

/// Loads the explicit path or the default; bad input yields defaults plus a message.
pub fn load_or_default(
    explicit: Option<&Path>,
    default: &Path,
) -> Result<(Config, Option<String>), ConfigError> {
    match load(explicit.unwrap_or(default)) {
        Ok(config) => Ok((config, None)),
        Err(ConfigError::MissingExplicit(_)) if explicit.is_none() => Ok((Config::default(), None)),
        Err(err @ ConfigError::MissingExplicit(_)) => Err(err),
        Err(err) => Ok((Config::default(), Some(err.to_string()))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempDir(PathBuf);

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("ats-tui-config-{}-{n}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn write(&self, name: &str, body: &str) -> PathBuf {
            let path = self.path(name);
            std::fs::write(&path, body).unwrap();
            path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn temp_dirs_with_same_tag_do_not_collide() {
        let a = TempDir::new("sametag");
        let b = TempDir::new("sametag");
        assert_ne!(a.0, b.0);
        assert!(a.0.is_dir());
        assert!(b.0.is_dir());
    }

    #[test]
    fn load_missing_explicit_file_is_missing_explicit() {
        let dir = TempDir::new("missing");
        let err = load(&dir.path("nope.toml")).unwrap_err();
        assert!(matches!(err, ConfigError::MissingExplicit(p) if p.ends_with("nope.toml")));
    }

    #[test]
    fn load_valid_file_populates_test_section() {
        let dir = TempDir::new("valid");
        let path = dir.write("ok.toml", "[test_section]\nvalue = \"hi\"\n");
        let config = load(&path).unwrap();
        assert_eq!(config.test_section.value.as_deref(), Some("hi"));
    }

    #[test]
    fn load_or_default_invalid_toml_falls_back_with_message() {
        let dir = TempDir::new("badtoml");
        let path = dir.write("bad.toml", "[test_section\n");
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        let message = message.expect("message for invalid toml");
        assert!(message.contains("bad.toml"), "{message}");
    }

    #[test]
    fn load_or_default_no_explicit_no_default_file_is_silent_default() {
        let dir = TempDir::new("nodefault");
        let (config, message) = load_or_default(None, &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(message, None);
    }

    #[test]
    fn load_or_default_present_default_file_is_loaded_silently() {
        let dir = TempDir::new("presentdefault");
        let default = dir.write("default.toml", "[test_section]\nvalue = \"d\"\n");
        let (config, message) = load_or_default(None, &default).unwrap();
        assert_eq!(config.test_section.value.as_deref(), Some("d"));
        assert_eq!(message, None);
    }

    #[test]
    fn load_or_default_missing_explicit_file_is_missing_explicit() {
        let dir = TempDir::new("explicitmissing");
        let err =
            load_or_default(Some(&dir.path("nope.toml")), &dir.path("default.toml")).unwrap_err();
        assert!(matches!(err, ConfigError::MissingExplicit(_)));
    }

    #[test]
    fn load_or_default_wrong_type_message_names_file_section_and_key() {
        let dir = TempDir::new("wrongtype");
        let path = dir.write("typed.toml", "[test_section]\nvalue = 5\n");
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        let message = message.expect("message for wrong type");
        assert!(message.contains("typed.toml"), "{message}");
        assert!(message.contains("test_section"), "{message}");
        assert!(message.contains("value"), "{message}");
    }

    #[test]
    fn top_level_unknown_key_and_table_still_ignored() {
        let dir = TempDir::new("toplevel");
        let body = "top = 1\n[other]\nx = 2\n[test_section]\nvalue = \"v\"\n";
        let path = dir.write("toplevel.toml", body);
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config.test_section.value.as_deref(), Some("v"));
        assert_eq!(message, None);
    }

    fn assert_unknown_key_rejected(tag: &str, body: &str, section: &str, key: &str) {
        let dir = TempDir::new(tag);
        let file = format!("{tag}.toml");
        let path = dir.write(&file, body);
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        let message = message.expect("message for unknown key");
        assert!(message.contains(&file), "{message}");
        assert!(message.contains(section), "{message}");
        assert!(message.contains(key), "{message}");
    }

    #[test]
    fn test_section_unknown_key_is_rejected() {
        assert_unknown_key_rejected(
            "testsection",
            "[test_section]\nvalue = \"v\"\nextra = true\n",
            "test_section",
            "extra",
        );
    }

    #[test]
    fn suggest_matcher_unknown_key_is_rejected() {
        assert_unknown_key_rejected(
            "suggestmatchr",
            "[suggest]\nmatchr = \"x\"\n",
            "suggest",
            "matchr",
        );
    }

    #[test]
    fn keys_unknown_key_is_rejected() {
        assert_unknown_key_rejected("keysfocus", "[keys]\nfocus = \"alt+f\"\n", "keys", "focus");
    }

    const FLAT_PANES: &str = r#"{ name = "prompt", size = 30 }, { name = "response", size = 50 }, { name = "sessions", size = 20 }"#;

    #[test]
    fn layout_unknown_key_is_rejected() {
        let dir = TempDir::new("layoutdirecton");
        let body = format!("[layout]\ndirecton = \"horizontal\"\npanes = [{FLAT_PANES}]\n");
        let path = dir.write("layoutdirecton.toml", &body);
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        let message = message.expect("message for unknown layout key");
        assert!(message.contains("layoutdirecton.toml"), "{message}");
        assert!(message.contains("in layout,"), "{message}");
        assert!(message.contains("directon"), "{message}");
        assert!(message.contains("panes, direction"), "{message}");
    }

    #[test]
    fn layout_pane_unknown_key_is_rejected() {
        let body = "[layout]\ndirection = \"horizontal\"\npanes = [{ name = \"prompt\", size = 30, sise = 1 }, { name = \"response\", size = 50 }, { name = \"sessions\", size = 20 }]\n";
        assert_unknown_key_rejected("layoutpanesise", body, "layout pane", "sise");
    }

    #[test]
    fn layout_pair_unknown_key_is_rejected() {
        let dir = TempDir::new("layoutpairdirn");
        let body = "[layout]\ndirection = \"horizontal\"\npanes = [{ name = \"sessions\", size = 25 }, { size = 75, dirn = 1, panes = [{ name = \"response\", size = 85 }, { name = \"prompt\", size = 15 }] }]\n";
        let path = dir.write("layoutpairdirn.toml", body);
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        let message = message.expect("message for unknown pair key");
        assert!(message.contains("layoutpairdirn.toml"), "{message}");
        assert!(message.contains("in layout pair,"), "{message}");
        assert!(message.contains("dirn"), "{message}");
    }

    #[test]
    fn layout_pair_child_unknown_key_is_rejected() {
        let body = "[layout]\ndirection = \"horizontal\"\npanes = [{ name = \"sessions\", size = 25 }, { size = 75, panes = [{ name = \"response\", size = 85, extra = 1 }, { name = \"prompt\", size = 15 }] }]\n";
        assert_unknown_key_rejected("layoutchildextra", body, "layout pair pane", "extra");
    }

    #[test]
    fn config_default_equals_defaults() {
        assert_eq!(
            Config::default(),
            Config {
                test_section: TestSection { value: None },
                layout: Some(LayoutSection::builtin()),
                borders: Borders::Lines,
                suggest: SuggestConfig {
                    matcher: crate::matcher::DEFAULT_MATCHER.to_string(),
                },
                keys: KeysConfig::default(),
                log: LogConfig::default(),
                history: HistoryConfig::default(),
            }
        );
    }

    #[test]
    fn log_level_defaults_to_info() {
        assert_eq!(LogConfig::default().level, "info");
        assert_eq!(Config::default().log.level, "info");
    }

    #[test]
    fn log_level_parses_all_five_case_insensitively() {
        for (input, expected) in [
            ("ERROR", "error"),
            ("Warn", "warn"),
            ("info", "info"),
            ("DeBug", "debug"),
            ("trace", "trace"),
        ] {
            let body = format!("[log]\nlevel = \"{input}\"\n");
            let config: Config = toml::from_str(&body).unwrap();
            assert_eq!(config.log.level, expected);
        }
    }

    #[test]
    fn log_unknown_level_is_rejected() {
        let err = toml::from_str::<Config>("[log]\nlevel = \"verbose\"\n").unwrap_err();
        let message = err.to_string();
        assert!(message.contains("unknown log level `verbose`"), "{message}");
        assert!(
            message.contains("expected one of: error, warn, info, debug, trace"),
            "{message}"
        );
    }

    #[test]
    fn log_table_without_level_is_info() {
        let config: Config = toml::from_str("[log]\npath = \"x.log\"\n").unwrap();
        assert_eq!(config.log.level, "info");
        assert_eq!(config.log.path, "x.log");
    }

    #[test]
    fn log_unknown_key_is_rejected() {
        assert_unknown_key_rejected("logkeylevl", "[log]\nlevl = \"info\"\n", "log", "levl");
    }

    #[test]
    fn leftover_debug_table_names_log() {
        let dir = TempDir::new("leftoverdebug");
        let path = dir.write("leftover.toml", "[debug]\nlog_keys = true\n");
        let err = load(&path).unwrap_err();
        let message = err.to_string();
        assert!(message.contains("[debug]"), "{message}");
        assert!(message.contains("[log]"), "{message}");
        assert!(message.contains("leftover.toml"), "{message}");
    }

    #[test]
    fn log_path_resolves_against_root() {
        let root = Path::new("/repo");
        assert_eq!(
            LogConfig::default().log_file(root),
            root.join("ats-tui.log")
        );
        let relative = LogConfig {
            level: "debug".to_owned(),
            path: "logs/ats.log".to_owned(),
        };
        assert_eq!(relative.log_file(root), root.join("logs/ats.log"));
        let absolute = std::env::temp_dir().join("ats.log");
        let absolute_cfg = LogConfig {
            level: "info".to_owned(),
            path: absolute.display().to_string(),
        };
        assert_eq!(absolute_cfg.log_file(root), absolute);
    }

    #[test]
    fn history_path_resolves_against_root() {
        let root = Path::new("/repo");
        assert_eq!(
            HistoryConfig::default().history_file(root),
            root.join("ats-tui.history")
        );
        let relative = HistoryConfig {
            path: "data/history.txt".to_owned(),
        };
        assert_eq!(relative.history_file(root), root.join("data/history.txt"));
        let absolute = std::env::temp_dir().join("ats.history");
        let absolute_cfg = HistoryConfig {
            path: absolute.display().to_string(),
        };
        assert_eq!(absolute_cfg.history_file(root), absolute);
    }

    #[test]
    fn history_default_path_is_ats_tui_history() {
        assert_eq!(Config::default().history.path, "ats-tui.history");
    }

    #[test]
    fn history_section_parses_path() {
        let config: Config = toml::from_str("[history]\npath = \"x.history\"\n").unwrap();
        assert_eq!(config.history.path, "x.history");
    }

    #[test]
    fn history_empty_path_is_rejected() {
        let err = toml::from_str::<Config>("[history]\npath = \"\"\n").unwrap_err();
        assert!(
            err.to_string()
                .contains("history.path must be non-empty and must not contain '..'"),
            "{err}"
        );
    }

    #[test]
    fn history_parent_dir_component_is_rejected() {
        for path in ["../x", "a/../b"] {
            let body = format!("[history]\npath = \"{path}\"\n");
            let err = toml::from_str::<Config>(&body).unwrap_err();
            assert!(
                err.to_string().contains("must not contain '..'"),
                "{path}: {err}"
            );
        }
    }

    #[test]
    fn history_unknown_key_is_rejected() {
        assert_unknown_key_rejected(
            "historykeypth",
            "[history]\npth = \"x\"\n",
            "history",
            "pth",
        );
    }

    #[test]
    fn suggest_matcher_defaults_to_nucleo() {
        assert_eq!(
            Config::default().suggest.matcher,
            crate::matcher::DEFAULT_MATCHER
        );
    }

    #[test]
    fn suggest_section_parses_matcher() {
        let config: Config = toml::from_str("[suggest]\nmatcher = \"substring\"\n").unwrap();
        assert_eq!(config.suggest.matcher, "substring");
    }

    #[test]
    fn absent_suggest_section_equals_default() {
        let config: Config = toml::from_str("").unwrap();
        assert_eq!(config.suggest, SuggestConfig::default());
    }

    #[test]
    fn suggest_section_without_matcher_key_is_nucleo() {
        let config: Config = toml::from_str("[suggest]\n").unwrap();
        assert_eq!(config.suggest.matcher, crate::matcher::DEFAULT_MATCHER);
    }

    #[test]
    fn suggest_matcher_wrong_type_names_path() {
        let dir = TempDir::new("suggesttype");
        let path = dir.write("suggest.toml", "[suggest]\nmatcher = 5\n");
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        let message = message.expect("message for wrong suggest type");
        assert!(message.contains("suggest.toml"), "{message}");
        assert!(message.contains("suggest.matcher"), "{message}");
    }

    fn section(direction: Option<&str>, panes: &str) -> String {
        let direction = direction
            .map(|d| format!("direction = \"{d}\"\n"))
            .unwrap_or_default();
        format!("[layout]\n{direction}panes = [{panes}]\n")
    }

    #[test]
    fn absent_layout_section_equals_default_layout() {
        let config: Config = toml::from_str("").unwrap();
        assert_eq!(config.layout, Config::default().layout);
        assert_eq!(config.into_layout(), LayoutSection::builtin());
    }

    #[test]
    fn layout_section_validation_table() {
        const PAIR: &str = r#"{ name = "sessions", size = 25 }, { size = 75, panes = [{ name = "response", size = 85 }, { name = "prompt", size = 15 }] }"#;
        let cases: Vec<(&str, String, Option<&str>)> = vec![
            ("good flat", section(Some("horizontal"), FLAT_PANES), None),
            ("good flat no direction", section(None, FLAT_PANES), None),
            ("good pair", section(Some("horizontal"), PAIR), None),
            (
                "root sum 90",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = 30 }, { name = "response", size = 50 }, { name = "sessions", size = 10 }"#,
                ),
                Some("root sizes sum to 90"),
            ),
            (
                "pair sum 95",
                section(
                    Some("horizontal"),
                    r#"{ name = "sessions", size = 25 }, { size = 75, panes = [{ name = "response", size = 85 }, { name = "prompt", size = 10 }] }"#,
                ),
                Some("pair sizes sum to 95"),
            ),
            (
                "size 0",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = 30 }, { name = "response", size = 0 }, { name = "sessions", size = 20 }"#,
                ),
                Some("`response`"),
            ),
            (
                "size 101",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = 101 }, { name = "response", size = 50 }, { name = "sessions", size = 20 }"#,
                ),
                Some("`prompt`"),
            ),
            (
                "negative size",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = -5 }, { name = "response", size = 50 }, { name = "sessions", size = 20 }"#,
                ),
                Some("`prompt`"),
            ),
            (
                "float size",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = 30.0 }, { name = "response", size = 50 }, { name = "sessions", size = 20 }"#,
                ),
                Some("`prompt`"),
            ),
            (
                "unknown pane name",
                section(
                    Some("horizontal"),
                    r#"{ name = "notes", size = 30 }, { name = "response", size = 50 }, { name = "sessions", size = 20 }"#,
                ),
                Some("unknown pane name"),
            ),
            (
                "duplicate pane name",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = 30 }, { name = "prompt", size = 50 }, { name = "sessions", size = 20 }"#,
                ),
                Some("appears more than once"),
            ),
            (
                "missing pane name",
                section(
                    Some("horizontal"),
                    r#"{ size = 30 }, { name = "response", size = 50 }, { name = "sessions", size = 20 }"#,
                ),
                Some("pane name missing"),
            ),
            (
                "pair without direction",
                section(None, PAIR),
                Some("pair layout needs direction"),
            ),
            (
                "invalid direction",
                section(Some("diagonal"), FLAT_PANES),
                Some("direction must be"),
            ),
            (
                "flat two response then prompt",
                section(Some("horizontal"), TWO_PANE),
                None,
            ),
            (
                "flat two prompt then response",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = 50 }, { name = "response", size = 50 }"#,
                ),
                Some("2-pane layout must be `response` then `prompt`"),
            ),
            (
                "flat two without prompt",
                section(
                    Some("horizontal"),
                    r#"{ name = "response", size = 50 }, { name = "sessions", size = 50 }"#,
                ),
                Some("layout must include the `prompt` pane"),
            ),
            (
                "pair inside pair",
                section(
                    Some("horizontal"),
                    r#"{ name = "sessions", size = 25 }, { size = 75, panes = [{ name = "response", size = 85 }, { size = 15, panes = [{ name = "prompt", size = 100 }] }] }"#,
                ),
                Some("layout panes must be"),
            ),
            (
                "two pairs",
                section(
                    Some("horizontal"),
                    r#"{ size = 50, panes = [{ name = "response", size = 50 }, { name = "prompt", size = 50 }] }, { size = 50, panes = [{ name = "sessions", size = 100 }, { name = "sessions", size = 100 }] }"#,
                ),
                Some("layout panes must be"),
            ),
        ];
        for (label, body, expected) in cases {
            match (toml::from_str::<Config>(&body), expected) {
                (Ok(_), None) => {}
                (Err(err), Some(substr)) => {
                    assert!(err.to_string().contains(substr), "{label}: {err}");
                }
                (result, expected) => panic!("{label}: expected {expected:?}, got {result:?}"),
            }
        }
    }

    fn parse_section(body: &str) -> Result<LayoutSection, String> {
        toml::from_str::<Config>(body)
            .map(|config| config.layout.expect("layout section"))
            .map_err(|err| err.to_string())
    }

    const TWO_PANE: &str = r#"{ name = "response", size = 60 }, { name = "prompt", size = 40 }"#;

    #[test]
    fn flat_two_pane_response_then_prompt_parses() {
        let layout = parse_section(&section(Some("horizontal"), TWO_PANE)).unwrap();
        assert_eq!(layout.direction, Some(Direction::Horizontal));
        assert_eq!(
            layout.panes,
            vec![
                Cell {
                    size: 60,
                    node: Node::Pane("response"),
                },
                Cell {
                    size: 40,
                    node: Node::Pane("prompt"),
                },
            ]
        );
    }

    #[test]
    fn flat_two_pane_prompt_then_response_is_rejected() {
        let panes = r#"{ name = "prompt", size = 40 }, { name = "response", size = 60 }"#;
        let err = parse_section(&section(Some("horizontal"), panes)).unwrap_err();
        assert!(
            err.contains("2-pane layout must be `response` then `prompt`"),
            "{err}"
        );
    }

    #[test]
    fn mixed_one_pane_and_pair_with_duplicate_name_is_rejected() {
        let panes = r#"{ name = "sessions", size = 25 }, { size = 75, panes = [{ name = "response", size = 85 }, { name = "sessions", size = 15 }] }"#;
        let err = parse_section(&section(Some("horizontal"), panes)).unwrap_err();
        assert!(
            err.contains("pane `sessions` appears more than once"),
            "{err}"
        );
    }

    #[test]
    fn flat_two_pane_without_prompt_is_rejected() {
        let panes = r#"{ name = "response", size = 60 }, { name = "sessions", size = 40 }"#;
        let err = parse_section(&section(Some("horizontal"), panes)).unwrap_err();
        assert!(
            err.contains("layout must include the `prompt` pane"),
            "{err}"
        );
    }

    #[test]
    fn flat_two_pane_sessions_then_prompt_is_rejected() {
        let panes = r#"{ name = "sessions", size = 60 }, { name = "prompt", size = 40 }"#;
        let err = parse_section(&section(Some("horizontal"), panes)).unwrap_err();
        assert!(
            err.contains("2-pane layout must be `response` then `prompt`"),
            "{err}"
        );
    }

    #[test]
    fn flat_two_pane_sizes_must_sum_to_100() {
        let panes = r#"{ name = "response", size = 60 }, { name = "prompt", size = 30 }"#;
        let err = parse_section(&section(Some("horizontal"), panes)).unwrap_err();
        assert!(err.contains("root sizes sum to 90"), "{err}");
    }

    #[test]
    fn flat_two_pane_unknown_key_is_rejected() {
        let body = "[layout]\ndirection = \"horizontal\"\npanes = [{ name = \"response\", size = 60, sise = 1 }, { name = \"prompt\", size = 40 }]\n";
        assert_unknown_key_rejected("layoutflatsise", body, "layout pane", "sise");
    }

    #[test]
    fn invalid_layout_section_gives_builtin_and_one_message() {
        let dir = TempDir::new("badlayout");
        let body = section(None, r#"{ name = "notes", size = 100 }"#);
        let path = dir.write("layout.toml", &body);
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config.into_layout(), LayoutSection::builtin());
        let message = message.expect("one message for invalid layout");
        assert!(message.contains("layout.toml"), "{message}");
        assert!(message.contains("layout"), "{message}");
    }

    #[test]
    fn empty_panes_list_in_layout_gives_builtin_and_shape_msg() {
        let dir = TempDir::new("emptypanes");
        let path = dir.write("layout.toml", &section(None, ""));
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config.into_layout(), LayoutSection::builtin());
        let message = message.expect("one message for empty panes");
        assert_eq!(message.lines().last(), Some(SHAPE_MSG), "{message}");
    }

    fn borders_body(value: &str) -> String {
        format!("[layout]\nborders = {value}\n")
    }

    #[test]
    fn borders_lines_parses() {
        let config: Config = toml::from_str(&borders_body("\"lines\"")).unwrap();
        assert_eq!(config.borders, Borders::Lines);
    }

    #[test]
    fn borders_contrast_parses() {
        let config: Config = toml::from_str(&borders_body("\"contrast\"")).unwrap();
        assert_eq!(config.borders, Borders::Contrast);
    }

    #[test]
    fn borders_absent_defaults_to_lines() {
        let config: Config = toml::from_str(&section(Some("horizontal"), FLAT_PANES)).unwrap();
        assert_eq!(config.borders, Borders::Lines);
        assert_eq!(Config::default().borders, Borders::Lines);
    }

    #[test]
    fn borders_rejects_unknown_value() {
        let err = toml::from_str::<Config>(&borders_body("\"dots\"")).unwrap_err();
        assert!(err.to_string().contains(BORDERS_MSG), "{err}");
    }

    #[test]
    fn borders_rejects_non_string_values() {
        for value in ["1", "true", "[\"lines\"]"] {
            let err = toml::from_str::<Config>(&borders_body(value)).unwrap_err();
            assert!(err.to_string().contains(BORDERS_MSG), "{value}: {err}");
        }
    }

    #[test]
    fn borders_only_layout_table_falls_back_to_builtin() {
        let config: Config = toml::from_str(&borders_body("\"contrast\"")).unwrap();
        assert_eq!(config.borders, Borders::Contrast);
        assert_eq!(config.into_layout(), LayoutSection::builtin());
    }

    #[test]
    fn borders_alongside_panes_parses() {
        let body = format!("[layout]\nborders = \"contrast\"\npanes = [{TWO_PANE}]\n");
        let config: Config = toml::from_str(&body).unwrap();
        assert_eq!(config.borders, Borders::Contrast);
        assert_eq!(config.layout.expect("layout section").panes.len(), 2);
    }

    #[test]
    fn borders_only_table_still_rejects_unknown_key() {
        let body = "[layout]\nborders = \"lines\"\nextra = 1\n";
        assert_unknown_key_rejected("borders_extra", body, "layout", "extra");
    }

    fn keys_message(tag: &str, body: &str) -> String {
        let dir = TempDir::new(tag);
        let path = dir.write("keys.toml", body);
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config, Config::default());
        message.expect("message for bad keys")
    }

    fn assert_reserved(tag: &str, value: &str, label: &str, reason: &str) {
        let message = keys_message(tag, &format!("[keys]\nhelp = \"{value}\"\n"));
        assert!(message.contains("keys.help"), "{message}");
        assert!(message.contains(label), "{message}");
        assert!(message.contains(reason), "{message}");
    }

    #[test]
    fn chord_parses_alt_h() {
        assert_eq!(Chord::parse("alt+h"), Ok(Chord::DEFAULT_HELP));
    }

    #[test]
    fn chord_parses_alt_j() {
        assert_eq!(
            Chord::parse("alt+j"),
            Ok(Chord {
                modifiers: KeyModifiers::ALT,
                code: KeyCode::Char('j'),
            })
        );
    }

    #[test]
    fn chord_parses_multiple_modifiers_case_insensitively() {
        let expected = Chord {
            modifiers: KeyModifiers::CONTROL | KeyModifiers::SHIFT,
            code: KeyCode::Char('x'),
        };
        assert_eq!(Chord::parse("ctrl+shift+x"), Ok(expected));
        assert_eq!(Chord::parse(" Shift + CTRL + X "), Ok(expected));
    }

    #[test]
    fn chord_parses_named_keys() {
        assert_eq!(Chord::parse("esc").unwrap().code, KeyCode::Esc);
        assert_eq!(Chord::parse("TAB").unwrap().code, KeyCode::Tab);
        assert_eq!(Chord::parse("backspace").unwrap().code, KeyCode::Backspace);
        assert_eq!(Chord::parse("alt+enter").unwrap().code, KeyCode::Enter);
    }

    #[test]
    fn chord_parse_malformed_names_bad_token() {
        assert!(Chord::parse("nope").unwrap_err().contains("nope"));
        assert!(Chord::parse("").is_err());
        assert!(Chord::parse("alt+").is_err());
        assert!(Chord::parse("alt").unwrap_err().contains("alt"));
        assert!(Chord::parse("hyper+h").unwrap_err().contains("hyper"));
    }

    #[test]
    fn keys_help_malformed_names_keys_help_path() {
        let message = keys_message("nope", "[keys]\nhelp = \"nope\"\n");
        assert!(message.contains("keys.help"), "{message}");
        assert!(message.contains("nope"), "{message}");
        let message = keys_message("empty", "[keys]\nhelp = \"\"\n");
        assert!(message.contains("keys.help"), "{message}");
    }

    #[test]
    fn collision_ctrl_c_is_rejected() {
        assert_reserved("ctrlc", "ctrl+c", "Ctrl+c", "quit");
    }

    #[test]
    fn collision_alt_q_is_rejected() {
        assert_reserved("altq", "alt+q", "Alt+q", "quit");
    }

    #[test]
    fn collision_alt_digit_is_rejected() {
        assert_reserved("alt3", "alt+3", "Alt+3", "pane focus");
    }

    #[test]
    fn collision_tab_is_rejected() {
        assert_reserved("tab", "tab", "Tab", "suggestion accept");
    }

    #[test]
    fn collision_esc_is_rejected() {
        assert_reserved("esc", "esc", "Esc", "suggestion dismiss");
    }

    #[test]
    fn collision_plain_char_is_rejected() {
        assert_reserved("plainh", "h", "h", "prompt text entry");
    }

    #[test]
    fn collision_backspace_is_rejected() {
        assert_reserved("backspace", "backspace", "Backspace", "prompt editing");
    }

    #[test]
    fn collision_enter_is_rejected() {
        assert_reserved("enter", "enter", "Enter", "prompt submit");
    }

    #[test]
    fn collision_shift_enter_is_rejected() {
        assert_reserved("shiftenter", "shift+enter", "Shift+Enter", "prompt submit");
    }

    #[test]
    fn alt_and_ctrl_enter_stay_bindable() {
        assert_eq!(Chord::parse("alt+enter").unwrap().code, KeyCode::Enter);
        assert_eq!(Chord::parse("ctrl+enter").unwrap().code, KeyCode::Enter);
        let config: Config = toml::from_str("[keys]\nhelp = \"ctrl+enter\"\n").unwrap();
        assert_eq!(config.keys.help.code, KeyCode::Enter);
        let config: Config = toml::from_str("[keys]\nhelp = \"alt+enter\"\n").unwrap();
        assert_eq!(config.keys.help.code, KeyCode::Enter);
    }

    fn focus_key_body(key: &str, chord: &str) -> String {
        format!("[keys]\n{key} = \"{chord}\"\n")
    }

    #[test]
    fn focus_keys_default_to_alt_digits_and_accept_custom_chords() {
        assert_eq!(
            KeysConfig::default().focus_prompt,
            Chord::parse("alt+1").unwrap()
        );
        assert_eq!(
            KeysConfig::default().focus_response,
            Chord::parse("alt+2").unwrap()
        );
        assert_eq!(
            KeysConfig::default().focus_sessions,
            Chord::parse("alt+3").unwrap()
        );
        let config: Config = toml::from_str(&focus_key_body("focus_response", "alt+r")).unwrap();
        assert_eq!(config.keys.focus_response, Chord::parse("alt+r").unwrap());
        assert_eq!(config.keys.focus_prompt, Chord::parse("alt+1").unwrap());
        let config: Config = toml::from_str(&focus_key_body("focus_response", "alt+2")).unwrap();
        assert_eq!(config.keys.focus_response, Chord::parse("alt+2").unwrap());
    }

    #[test]
    fn focus_key_with_another_panes_alt_digit_is_rejected() {
        for (key, chord) in [
            ("focus_response", "alt+1"),
            ("focus_sessions", "alt+2"),
            ("focus_prompt", "alt+3"),
        ] {
            let message = keys_message(key, &focus_key_body(key, chord));
            assert!(message.contains(&format!("keys.{key}")), "{message}");
            assert!(message.contains("reserved for pane focus"), "{message}");
        }
    }

    #[test]
    fn focus_key_with_unused_alt_digit_is_rejected_as_reserved() {
        let message = keys_message("focus_prompt", &focus_key_body("focus_prompt", "alt+4"));
        assert!(message.contains("keys.focus_prompt"), "{message}");
        assert!(message.contains("reserved for pane focus"), "{message}");
        assert!(!message.contains("another pane"), "{message}");
    }

    #[test]
    fn duplicate_focus_chords_name_both_keys() {
        let body = "[keys]\nfocus_prompt = \"alt+r\"\nfocus_response = \"alt+r\"\n";
        let message = keys_message("dupfocus", body);
        assert!(message.contains("keys.focus_prompt"), "{message}");
        assert!(message.contains("keys.focus_response"), "{message}");
    }

    #[test]
    fn focus_chord_equal_to_help_is_rejected_naming_both_keys() {
        let body = "[keys]\nhelp = \"alt+r\"\nfocus_sessions = \"alt+r\"\n";
        let message = keys_message("helpfocus", body);
        assert!(message.contains("keys.help"), "{message}");
        assert!(message.contains("keys.focus_sessions"), "{message}");
    }

    #[test]
    fn hidden_pane_focus_chord_still_counts_in_clash_check() {
        let body = format!(
            "{}[keys]\nfocus_sessions = \"alt+r\"\nfocus_response = \"alt+r\"\n",
            section(Some("horizontal"), TWO_PANE)
        );
        let message = keys_message("hiddenclash", &body);
        assert!(message.contains("keys.focus_sessions"), "{message}");
        assert!(message.contains("keys.focus_response"), "{message}");
    }

    #[test]
    fn keys_jobs_override_parses_and_clashes_are_rejected() {
        let config: Config = toml::from_str("[keys]\njobs = \"ctrl+k\"\n").unwrap();
        assert_eq!(config.keys.jobs, Chord::parse("ctrl+k").unwrap());
        assert_eq!(KeysConfig::default().jobs, Chord::parse("alt+j").unwrap());
        let message = keys_message("jobsclash", "[keys]\njobs = \"alt+h\"\n");
        assert!(message.contains("keys.jobs"), "{message}");
        assert!(message.contains("keys.help"), "{message}");
    }

    #[test]
    fn absent_keys_section_equals_default() {
        let config: Config = toml::from_str("").unwrap();
        assert_eq!(config.keys, KeysConfig::default());
        let config: Config = toml::from_str("[keys]\n").unwrap();
        assert_eq!(config.keys.help, Chord::DEFAULT_HELP);
    }

    #[test]
    fn keys_help_override_parses() {
        let config: Config = toml::from_str("[keys]\nhelp = \"ctrl+shift+x\"\n").unwrap();
        assert_eq!(
            config.keys.help,
            Chord {
                modifiers: KeyModifiers::CONTROL | KeyModifiers::SHIFT,
                code: KeyCode::Char('x'),
            }
        );
    }

    #[test]
    fn chord_matches_exact_press_and_label_round_trips() {
        let help = Chord::DEFAULT_HELP;
        assert!(help.matches(&KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT)));
        assert!(!help.matches(&KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE)));
        assert!(!help.matches(&KeyEvent::new(
            KeyCode::Char('h'),
            KeyModifiers::ALT | KeyModifiers::CONTROL,
        )));
        assert_eq!(help.label(), "Alt+h");
        for text in [
            "alt+h",
            "ctrl+shift+x",
            "alt+esc",
            "alt+backspace",
            "alt+enter",
        ] {
            let chord = Chord::parse(text).unwrap();
            assert_eq!(Chord::parse(&chord.label()), Ok(chord), "{text}");
        }
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn shift_letter_chord_is_bindable_and_matches_uppercase_press() {
        let chord = Chord::parse("shift+h").unwrap();
        assert_eq!(chord.code, KeyCode::Char('h'));
        assert_eq!(chord.modifiers, KeyModifiers::SHIFT);
        assert!(chord.matches(&press(KeyCode::Char('H'), KeyModifiers::SHIFT)));
        let config: Config = toml::from_str("[keys]\nhelp = \"shift+h\"\n").unwrap();
        assert_eq!(config.keys.help, chord);
    }

    #[test]
    fn shift_tab_chord_is_bindable_from_config() {
        let config: Config = toml::from_str("[keys]\nhelp = \"shift+tab\"\n").unwrap();
        assert_eq!(config.keys.help.code, KeyCode::Tab);
        assert_eq!(config.keys.help.modifiers, KeyModifiers::SHIFT);
        assert!(config
            .keys
            .help
            .matches(&press(KeyCode::BackTab, KeyModifiers::SHIFT)));
    }

    #[test]
    fn plain_and_other_tab_chords_stay_reserved() {
        assert_reserved("tab2", "tab", "Tab", "suggestion accept");
        assert_reserved("alttab", "alt+tab", "Alt+Tab", "suggestion accept");
        assert_reserved(
            "alshtab",
            "alt+shift+tab",
            "Alt+Shift+Tab",
            "suggestion accept",
        );
        assert_reserved("ctrltab", "ctrl+tab", "Ctrl+Tab", "suggestion accept");
    }

    #[test]
    fn shift_non_letter_char_stays_reserved() {
        assert_reserved("shift1", "shift+1", "Shift+1", "prompt text entry");
    }

    #[test]
    fn chord_matches_uppercase_shifted_letter_press() {
        let chord = Chord::parse("alt+shift+h").unwrap();
        assert!(chord.matches(&press(
            KeyCode::Char('H'),
            KeyModifiers::ALT | KeyModifiers::SHIFT
        )));
        assert!(chord.matches(&press(
            KeyCode::Char('h'),
            KeyModifiers::ALT | KeyModifiers::SHIFT
        )));
    }

    #[test]
    fn chord_matches_ctrl_shift_letter_and_ignores_shift_on_letters() {
        let chord = Chord::parse("ctrl+shift+x").unwrap();
        assert!(chord.matches(&press(
            KeyCode::Char('X'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )));
        assert!(chord.matches(&press(
            KeyCode::Char('x'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )));
        assert!(chord.matches(&press(KeyCode::Char('x'), KeyModifiers::CONTROL)));
        assert!(Chord::parse("ctrl+x").unwrap().matches(&press(
            KeyCode::Char('X'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )));
    }

    #[test]
    fn chord_matches_rejects_other_letter_or_modifier() {
        assert!(!Chord::parse("ctrl+x")
            .unwrap()
            .matches(&press(KeyCode::Char('y'), KeyModifiers::CONTROL)));
        assert!(!Chord::parse("alt+h")
            .unwrap()
            .matches(&press(KeyCode::Char('h'), KeyModifiers::CONTROL)));
        assert!(!Chord::parse("alt+h").unwrap().matches(&press(
            KeyCode::Char('H'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )));
    }

    #[test]
    fn shift_tab_chord_matches_backtab_only() {
        let chord = Chord::parse("shift+tab").unwrap();
        assert!(chord.matches(&press(KeyCode::BackTab, KeyModifiers::SHIFT)));
        assert!(chord.matches(&press(KeyCode::BackTab, KeyModifiers::NONE)));
        assert!(!chord.matches(&press(KeyCode::Tab, KeyModifiers::NONE)));
        assert!(!chord.matches(&press(
            KeyCode::BackTab,
            KeyModifiers::ALT | KeyModifiers::SHIFT
        )));
    }

    #[test]
    fn alt_and_ctrl_enter_matching_stays_exact() {
        let alt_enter = Chord::parse("alt+enter").unwrap();
        assert!(alt_enter.matches(&press(KeyCode::Enter, KeyModifiers::ALT)));
        assert!(!alt_enter.matches(&press(KeyCode::Enter, KeyModifiers::NONE)));
        assert!(!alt_enter.matches(&press(
            KeyCode::Enter,
            KeyModifiers::ALT | KeyModifiers::SHIFT
        )));
        let ctrl_enter = Chord::parse("ctrl+enter").unwrap();
        assert!(ctrl_enter.matches(&press(KeyCode::Enter, KeyModifiers::CONTROL)));
        assert!(!ctrl_enter.matches(&press(
            KeyCode::Enter,
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )));
    }

    #[test]
    fn configured_ctrl_shift_letter_matches_shifted_press() {
        let config: Config = toml::from_str("[keys]\nhelp = \"ctrl+shift+x\"\n").unwrap();
        assert!(config.keys.help.matches(&press(
            KeyCode::Char('X'),
            KeyModifiers::CONTROL | KeyModifiers::SHIFT
        )));
    }

    #[test]
    fn example_file_parses_to_defaults() {
        let config: Config = toml::from_str(include_str!("../ats-tui.example.toml")).unwrap();
        assert_eq!(config, Config::default());
    }
}
