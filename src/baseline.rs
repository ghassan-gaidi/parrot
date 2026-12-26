//! Baseline file: accepted findings and survivors for legacy repositories.
//!
//! A baseline lets a team adopt Parrot without cleaning old debt first. Entries
//! are stable keys, not line numbers, so unrelated edits do not revive them.

use crate::rules::Finding;
use crate::runner::MutantResult;
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub const BASELINE_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Baseline {
    pub version: u32,
    #[serde(default)]
    pub entries: Vec<String>,
}

impl Baseline {
    pub fn load(path: &Path) -> Result<Option<Self>> {
        if !path.exists() {
            return Ok(None);
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read baseline {}", path.display()))?;
        let baseline: Baseline = serde_json::from_str(&text)
            .with_context(|| format!("invalid baseline JSON in {}", path.display()))?;
        if baseline.version != BASELINE_VERSION {
            bail!(
                "unsupported baseline version {} in {}",
                baseline.version,
                path.display()
            );
        }
        Ok(Some(baseline))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
        }
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(path, format!("{text}\n"))
            .with_context(|| format!("failed to write baseline {}", path.display()))?;
        Ok(())
    }

    pub fn contains(&self, key: &str) -> bool {
        self.entries.iter().any(|e| e == key)
    }
}

pub fn finding_key(f: &Finding) -> String {
    format!("finding|{}|{}|{}|{}", f.rule, f.file, f.test, f.message)
}

pub fn survivor_key(r: &MutantResult) -> String {
    let m = &r.mutant;
    format!(
        "mutant|{}|{}|{}|{}",
        m.operator.as_str(),
        m.file,
        m.function,
        m.description
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_saves_and_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/.parrot-baseline.json");
        let baseline = Baseline {
            version: BASELINE_VERSION,
            entries: vec!["finding|PAR002|a.rs|t|m".into()],
        };
        baseline.save(&path).unwrap();
        let loaded = Baseline::load(&path).unwrap().expect("baseline");
        assert!(loaded.contains("finding|PAR002|a.rs|t|m"));
        assert!(!loaded.contains("other"));
    }

    #[test]
    fn missing_baseline_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Baseline::load(&dir.path().join("nope.json"))
            .unwrap()
            .is_none());
    }
}
