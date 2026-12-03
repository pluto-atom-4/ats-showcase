use std::io;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserializer};
use serde::Deserialize;
use thiserror::Error;
use toml::{Table, Value};

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub test_section: TestSection,
    pub layout: Option<LayoutSection>,
    pub suggest: SuggestConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            test_section: TestSection::default(),
            layout: Some(LayoutSection::builtin()),
            suggest: SuggestConfig::default(),
        }
    }
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct SuggestConfig {
    /// Unknown names fall back to nucleo in `matcher::build_matcher`, not here.
    pub matcher: String,
}

impl Default for SuggestConfig {
    fn default() -> Self {
        Self {
            matcher: "nucleo".to_string(),
        }
    }
}

impl Config {
    pub fn into_layout(self) -> LayoutSection {
        self.layout.unwrap_or_else(LayoutSection::builtin)
    }
}

#[derive(Debug, Deserialize, Default, PartialEq)]
pub struct TestSection {
    #[serde(default)]
    pub value: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Horizontal,
    Vertical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutSection {
    pub direction: Option<Direction>,
    pub panes: Vec<Cell>,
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
    "layout panes must be 3 entries in a row, or 2 entries: one pane and one pair";
const DIRECTION_MSG: &str = "direction must be \"horizontal\" or \"vertical\"";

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

impl<'de> Deserialize<'de> for LayoutSection {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Value::deserialize(deserializer)?;
        parse_layout(&raw).map_err(<D::Error as de::Error>::custom)
    }
}

/// Validates in fixed order (shape, names, sizes, sums, direction); first error wins.
fn parse_layout(raw: &Value) -> Result<LayoutSection, String> {
    let table = raw.as_table().ok_or("layout must be a table")?;
    let entries = table
        .get("panes")
        .and_then(Value::as_array)
        .ok_or(SHAPE_MSG)?;
    let nodes = shape(entries)?;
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
    Ok(LayoutSection { direction, panes })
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
    serde_path_to_error::deserialize(de).map_err(|err| ConfigError::Field {
        path: path.to_path_buf(),
        key: err.path().to_string(),
        source: Box::new(err.into_inner()),
    })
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

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("ats-tui-config-{}-{tag}", std::process::id()));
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
    fn load_unknown_keys_and_tables_are_ignored() {
        let dir = TempDir::new("unknown");
        let body = "top = 1\n[other]\nx = 2\n[test_section]\nvalue = \"v\"\nextra = true\n";
        let path = dir.write("unknown.toml", body);
        let (config, message) = load_or_default(Some(&path), &dir.path("default.toml")).unwrap();
        assert_eq!(config.test_section.value.as_deref(), Some("v"));
        assert_eq!(message, None);
    }

    #[test]
    fn config_default_equals_defaults() {
        assert_eq!(
            Config::default(),
            Config {
                test_section: TestSection { value: None },
                layout: Some(LayoutSection::builtin()),
                suggest: SuggestConfig {
                    matcher: "nucleo".to_string(),
                },
            }
        );
    }

    #[test]
    fn suggest_matcher_defaults_to_nucleo() {
        assert_eq!(Config::default().suggest.matcher, "nucleo");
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
        assert_eq!(config.suggest.matcher, "nucleo");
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
        const FLAT_3: &str = r#"{ name = "prompt", size = 30 }, { name = "response", size = 50 }, { name = "sessions", size = 20 }"#;
        const PAIR: &str = r#"{ name = "sessions", size = 25 }, { size = 75, panes = [{ name = "response", size = 85 }, { name = "prompt", size = 15 }] }"#;
        let cases: Vec<(&str, String, Option<&str>)> = vec![
            ("good flat", section(Some("horizontal"), FLAT_3), None),
            ("good flat no direction", section(None, FLAT_3), None),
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
                section(Some("diagonal"), FLAT_3),
                Some("direction must be"),
            ),
            (
                "two leaves only",
                section(
                    Some("horizontal"),
                    r#"{ name = "prompt", size = 50 }, { name = "response", size = 50 }"#,
                ),
                Some("layout panes must be"),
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
}
