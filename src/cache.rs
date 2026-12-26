//! Incremental mutation cache stored in `.parrot/cache.json`.
//!
//! Each mutant result is keyed by the language, file, byte range, operator,
//! replacement, a hash of the mutated file's source, and a hash of the test
//! scope (runner command plus test file contents). Identical runs reuse the
//! stored result instead of running the tests again.

use crate::ast::Language;
use crate::mutator::Mutant;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

pub const CACHE_VERSION: u32 = 1;
pub const CACHE_DIR: &str = ".parrot";
pub const CACHE_FILE: &str = "cache.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CacheEntry {
    pub status: String,
    pub duration_ms: u64,
    #[serde(default)]
    pub passing_tests: Vec<String>,
    #[serde(default)]
    pub failing_tests: Vec<String>,
    #[serde(default)]
    pub output_tail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cache {
    pub version: u32,
    #[serde(default)]
    pub entries: BTreeMap<String, CacheEntry>,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            version: CACHE_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

impl Cache {
    pub fn path(root: &Path) -> std::path::PathBuf {
        root.join(CACHE_DIR).join(CACHE_FILE)
    }

    pub fn load(root: &Path) -> Self {
        let Ok(text) = std::fs::read_to_string(Self::path(root)) else {
            return Self::default();
        };
        match serde_json::from_str::<Cache>(&text) {
            Ok(cache) if cache.version == CACHE_VERSION => cache,
            _ => Self::default(),
        }
    }

    pub fn save(&self, root: &Path) -> Result<()> {
        let dir = root.join(CACHE_DIR);
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("failed to create {}", dir.display()))?;
        let path = Self::path(root);
        let text = serde_json::to_string_pretty(self)?;
        std::fs::write(&path, text)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(())
    }

    pub fn get(&self, key: &str) -> Option<&CacheEntry> {
        self.entries.get(key)
    }

    pub fn insert(&mut self, key: String, entry: CacheEntry) {
        self.entries.insert(key, entry);
    }
}

/// Stable 64-bit FNV-1a hash, hex encoded. Fast, dependency-free, and good
/// enough for cache keys (the cache is local and disposable).
pub fn hash_str(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Cache key for one mutant under a given source and test scope.
pub fn mutant_key(mutant: &Mutant, language: Language, source: &str, scope_key: &str) -> String {
    let material = format!(
        "{CACHE_VERSION}|{}|{}|{}|{}|{}|{}|{}|{}",
        language.name(),
        mutant.file,
        mutant.start_byte,
        mutant.end_byte,
        mutant.operator.as_str(),
        mutant.replacement,
        hash_str(source),
        scope_key
    );
    hash_str(&material)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_round_trips_and_rejects_other_versions() {
        let dir = tempfile::tempdir().unwrap();
        let mut cache = Cache::default();
        cache.insert(
            "k".into(),
            CacheEntry {
                status: "SURVIVED".into(),
                duration_ms: 5,
                passing_tests: vec!["t".into()],
                failing_tests: vec![],
                output_tail: String::new(),
            },
        );
        cache.save(dir.path()).unwrap();
        let loaded = Cache::load(dir.path());
        assert_eq!(loaded.get("k").unwrap().status, "SURVIVED");

        let path = Cache::path(dir.path());
        let text = std::fs::read_to_string(&path).unwrap();
        let broken = text.replace(&format!("\"version\": {CACHE_VERSION}"), "\"version\": 999");
        std::fs::write(&path, broken).unwrap();
        assert!(Cache::load(dir.path()).entries.is_empty());
    }

    #[test]
    fn hash_is_stable_and_scope_sensitive() {
        assert_eq!(hash_str("abc"), hash_str("abc"));
        assert_ne!(hash_str("abc"), hash_str("abd"));
    }
}
