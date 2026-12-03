#![allow(dead_code)] // Run 2 of #1161 removes this; nothing calls config yet.

use std::io;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use thiserror::Error;

#[derive(Debug, Deserialize, Default, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub test_section: TestSection,
}

#[derive(Debug, Deserialize, Default, PartialEq)]
pub struct TestSection {
    #[serde(default)]
    pub value: Option<String>,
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
            }
        );
    }
}
