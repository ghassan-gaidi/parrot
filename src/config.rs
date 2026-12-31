//! Repository configuration (`.parrot.toml`).
//!
//! The tool stays zero-config by default. A config file only tunes noise
//! control and runtime limits; every key is optional.

use crate::report::FailOn;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const CONFIG_FILE: &str = ".parrot.toml";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleSetting {
    Off,
    Warning,
    Error,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Per-rule setting: `PAR002 = "off"`, `PAR004 = "error"`, ...
    pub rules: BTreeMap<String, RuleSetting>,
    /// Glob patterns of changed paths to ignore entirely.
    pub ignore_paths: Vec<String>,
    /// Glob patterns of test names to ignore.
    pub ignore_tests: Vec<String>,
    /// Extra helper names that count as assertions (glob patterns allowed).
    pub assertion_helpers: Vec<String>,
    pub max_mutants: Option<usize>,
    pub timeout_multiplier: Option<f64>,
    pub jobs: Option<usize>,
    pub fail_on: Option<FailOn>,
    /// Incremental mutation cache in `.parrot/cache.json` (default true).
    pub cache: Option<bool>,
    /// Call-based test selection for all languages (default true).
    pub test_selection: Option<bool>,
    /// Run every test for a language instead of the narrowed scope (default false).
    pub full_suite: Option<bool>,
    /// Repeat a survived mutant once to rule out a flaky pass (default true).
    pub confirm_survivors: Option<bool>,
    /// Extra cargo features for Rust test runs (`cargo test --features a,b`).
    pub cargo_features: Vec<String>,
    /// Run Rust tests with `--all-features` (default false).
    pub all_features: Option<bool>,
}

impl Config {
    pub fn load(root: &Path, explicit: Option<&Path>) -> Result<Self> {
        let path: PathBuf = match explicit {
            Some(p) => {
                let p = if p.is_absolute() {
                    p.to_path_buf()
                } else {
                    root.join(p)
                };
                if !p.exists() {
                    bail!("config file not found: {}", p.display());
                }
                p
            }
            None => root.join(CONFIG_FILE),
        };
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let config: Config = toml::from_str(&text)
            .with_context(|| format!("invalid config in {}", path.display()))?;
        config
            .validate()
            .with_context(|| format!("invalid config in {}", path.display()))?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if let Some(t) = self.timeout_multiplier {
            if !(0.1..=100.0).contains(&t) {
                bail!("timeout_multiplier must be between 0.1 and 100");
            }
        }
        if self.all_features == Some(true) && !self.cargo_features.is_empty() {
            bail!("all_features cannot be combined with cargo_features");
        }
        validate_cargo_features(&self.cargo_features)?;
        Ok(())
    }

    pub fn rule(&self, id: &str) -> Option<RuleSetting> {
        self.rules.get(id).copied()
    }

    pub fn ignores_path(&self, path: &Path) -> bool {
        let s = path.to_string_lossy().replace('\\', "/");
        self.ignore_paths.iter().any(|p| glob_match(p, &s))
    }

    pub fn ignores_test(&self, name: &str) -> bool {
        self.ignore_tests.iter().any(|p| glob_match(p, name))
    }

    pub fn is_assertion_helper(&self, name: &str) -> bool {
        self.assertion_helpers
            .iter()
            .any(|pattern| glob_match(pattern, name))
    }
}

/// Cargo feature names may use letters, digits, `_`, `-`, `.`, `+`, `/`, and
/// `:` (for `dep:name`). Empty values and values starting with `-` are rejected
/// so a config entry cannot turn into an unrelated cargo flag.
pub fn validate_cargo_features(features: &[String]) -> Result<()> {
    for feature in features {
        if feature.is_empty()
            || feature.starts_with('-')
            || feature.contains(',')
            || !feature.chars().all(|c| {
                c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '+' | '/' | ':')
            })
        {
            bail!("invalid cargo feature name: {feature:?}");
        }
    }
    Ok(())
}

/// Glob matching for config patterns. `*` and `?` stay inside one path
/// segment; `**` crosses segments.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();
    match_segments(&pat, &txt)
}

fn match_segments(pat: &[char], text: &[char]) -> bool {
    if pat.is_empty() {
        return text.is_empty();
    }
    if pat[0] == '*' && pat.get(1) == Some(&'*') {
        let mut rest = &pat[2..];
        if rest.first() == Some(&'/') {
            rest = &rest[1..];
        }
        for i in 0..=text.len() {
            if match_segments(rest, &text[i..]) {
                return true;
            }
        }
        return false;
    }
    if pat[0] == '*' {
        let rest = &pat[1..];
        for i in 0..=text.len() {
            if match_segments(rest, &text[i..]) {
                return true;
            }
            if i < text.len() && text[i] == '/' {
                break;
            }
        }
        return false;
    }
    if text.is_empty() {
        return false;
    }
    if pat[0] == '?' || pat[0] == text[0] {
        return match_segments(&pat[1..], &text[1..]);
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glob_star_stays_in_a_segment() {
        assert!(glob_match("tests/*.rs", "tests/a.rs"));
        assert!(!glob_match("tests/*.rs", "tests/sub/a.rs"));
        assert!(glob_match("**/*.rs", "src/deep/a.rs"));
        assert!(glob_match("**/generated/**", "tests/generated/a.ts"));
        assert!(glob_match("vendor/**", "vendor/a/b.ts"));
        assert!(glob_match("*", "PAR001"));
        assert!(!glob_match("PAR00?", "PAR0010"));
    }

    #[test]
    fn config_file_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(CONFIG_FILE),
            "ignore_paths = [\"vendor/**\"]\nignore_tests = [\"legacy *\"]\nassertion_helpers = [\"verify*\"]\nmax_mutants = 7\nfail_on = \"errors\"\n\n[rules]\nPAR002 = \"off\"\nPAR004 = \"error\"\n",
        )
        .unwrap();
        let config = Config::load(dir.path(), None).unwrap();
        assert_eq!(config.rule("PAR002"), Some(RuleSetting::Off));
        assert_eq!(config.rule("PAR004"), Some(RuleSetting::Error));
        assert_eq!(config.max_mutants, Some(7));
        assert_eq!(config.fail_on, Some(FailOn::Errors));
        assert!(config.ignores_path(Path::new("vendor/x/y.ts")));
        assert!(config.ignores_test("legacy test"));
        assert!(config.is_assertion_helper("verifyOutput"));
        assert!(!config.is_assertion_helper("compute"));
    }

    #[test]
    fn unknown_key_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CONFIG_FILE), "not_a_key = true\n").unwrap();
        assert!(Config::load(dir.path(), None).is_err());
    }

    #[test]
    fn cargo_feature_settings_are_validated() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(CONFIG_FILE),
            "cargo_features = [\"kv\", \"dep:serde\"]\n",
        )
        .unwrap();
        let config = Config::load(dir.path(), None).unwrap();
        assert_eq!(config.cargo_features, vec!["kv", "dep:serde"]);

        std::fs::write(
            dir.path().join(CONFIG_FILE),
            "cargo_features = [\"--release\"]\n",
        )
        .unwrap();
        assert!(Config::load(dir.path(), None).is_err());

        std::fs::write(
            dir.path().join(CONFIG_FILE),
            "all_features = true\ncargo_features = [\"kv\"]\n",
        )
        .unwrap();
        assert!(Config::load(dir.path(), None).is_err());
    }
}
