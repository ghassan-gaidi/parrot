//! Git integration: diff parsing and revision content access.
//!
//! We shell out to `git diff -U0` rather than linking libgit2: the output
//! format is stable, deterministic, and adds no native build dependencies.

use anyhow::{anyhow, Context, Result};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffMode {
    /// Working tree + staged changes against HEAD.
    WorkingTree,
    /// An explicit `git diff` range, e.g. `main..HEAD`.
    Range(String),
}

impl DiffMode {
    pub fn label(&self) -> String {
        match self {
            DiffMode::WorkingTree => "working-tree (vs HEAD)".into(),
            DiffMode::Range(r) => r.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Clone, Debug, Serialize)]
pub struct LineHunk {
    pub old_start: usize,
    pub old_len: usize,
    pub new_start: usize,
    pub new_len: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct FileDiff {
    /// New-side path for added/modified files, old path for deletions.
    pub path: PathBuf,
    pub old_path: Option<PathBuf>,
    pub kind: ChangeKind,
    /// 1-based line numbers on the new side.
    pub added: Vec<usize>,
    /// 1-based line numbers on the old side.
    pub removed: Vec<usize>,
    pub hunks: Vec<LineHunk>,
}

impl FileDiff {
    pub fn is_new_file(&self) -> bool {
        self.kind == ChangeKind::Added
    }

    pub fn touches(&self, line: usize) -> bool {
        self.added.contains(&line)
    }
}

#[derive(Clone, Debug)]
pub struct Repo {
    pub root: PathBuf,
}

impl Repo {
    pub fn discover(start: &Path) -> Result<Self> {
        let output = Command::new("git")
            .arg("-C")
            .arg(start)
            .args(["rev-parse", "--show-toplevel"])
            .output()
            .context("failed to run git (is git installed?)")?;
        if !output.status.success() {
            return Err(anyhow!(
                "not a git repository: {} (run parrot inside a git worktree)",
                start.display()
            ));
        }
        let root = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok(Self {
            root: PathBuf::from(root),
        })
    }

    pub fn git(&self, args: &[&str]) -> Result<Vec<u8>> {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(args)
            .output()
            .with_context(|| format!("failed to run git {}", args.join(" ")))?;
        if !output.status.success() {
            return Err(anyhow!(
                "git {} failed: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(output.stdout)
    }

    pub fn has_head(&self) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["rev-parse", "--verify", "--quiet", "HEAD"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    pub fn diff(&self, mode: &DiffMode) -> Result<Vec<FileDiff>> {
        if !self.has_head() {
            // Empty repository: every index/untracked file is new.
            let mut files = Vec::new();
            let tracked = self.git(&["ls-files"])?;
            for line in String::from_utf8_lossy(&tracked).lines() {
                let path = PathBuf::from(line.trim());
                if path.as_os_str().is_empty() {
                    continue;
                }
                let content = std::fs::read_to_string(self.root.join(&path)).unwrap_or_default();
                let lines = content.lines().count();
                files.push(FileDiff {
                    path: path.clone(),
                    old_path: None,
                    kind: ChangeKind::Added,
                    added: (1..=lines).collect(),
                    removed: Vec::new(),
                    hunks: Vec::new(),
                });
            }
            self.append_untracked(&mut files)?;
            return Ok(files);
        }

        let reference = match mode {
            DiffMode::WorkingTree => "HEAD".to_string(),
            DiffMode::Range(r) => r.clone(),
        };
        let stdout = self.git(&[
            "diff",
            &reference,
            "-U0",
            "--no-color",
            "--no-ext-diff",
            "--find-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
        ])?;
        let mut files = parse_unified(&String::from_utf8_lossy(&stdout));
        if matches!(mode, DiffMode::WorkingTree) {
            self.append_untracked(&mut files)?;
        }
        Ok(files)
    }

    fn append_untracked(&self, files: &mut Vec<FileDiff>) -> Result<()> {
        let listed = self.git(&["ls-files", "--others", "--exclude-standard"])?;
        for line in String::from_utf8_lossy(&listed).lines() {
            let rel = line.trim();
            if rel.is_empty() {
                continue;
            }
            let path = PathBuf::from(rel);
            if files.iter().any(|f| f.path == path) {
                continue;
            }
            let content = match std::fs::read_to_string(self.root.join(&path)) {
                Ok(c) => c,
                Err(_) => continue,
            };
            let line_count = content.lines().count();
            files.push(FileDiff {
                path,
                old_path: None,
                kind: ChangeKind::Added,
                added: (1..=line_count).collect(),
                removed: Vec::new(),
                hunks: Vec::new(),
            });
        }
        Ok(())
    }

    /// Revision for the new side of the diff (used to read static content in
    /// range mode). Working tree mode reads the filesystem instead.
    pub fn new_rev(&self, mode: &DiffMode) -> Option<String> {
        match mode {
            DiffMode::WorkingTree => None,
            // `git diff <rev>` compares that rev to the working tree, so only
            // an explicit range has a committed right-hand revision.
            DiffMode::Range(r) if r.contains("..") => range_right(r),
            DiffMode::Range(_) => None,
        }
    }

    pub fn read_at(&self, rev: &str, path: &Path) -> Option<String> {
        let spec = format!("{rev}:{}", path.to_string_lossy().replace('\\', "/"));
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["show", &spec])
            .output()
            .ok()?;
        if output.status.success() {
            Some(String::from_utf8_lossy(&output.stdout).to_string())
        } else {
            None
        }
    }

    /// Whether a revision contains `.snap` files or snapshot directories.
    pub fn has_snapshot_fixtures_at(&self, rev: &str) -> bool {
        let Ok(out) = self.git(&["ls-tree", "-r", "--name-only", "-z", rev]) else {
            return false;
        };
        out.split(|b| *b == 0).any(|raw| {
            let path = String::from_utf8_lossy(raw);
            let path = path.trim();
            path.ends_with(".snap")
                || path
                    .split('/')
                    .any(|part| part == "__snapshots__" || part == "snapshots")
        })
    }

    /// Repo-relative paths tracked at `rev`.
    pub fn list_files_at(&self, rev: &str) -> Vec<PathBuf> {
        let Ok(out) = self.git(&["ls-tree", "-r", "--name-only", "-z", rev]) else {
            return Vec::new();
        };
        out.split(|b| *b == 0)
            .filter(|raw| !raw.is_empty())
            .map(|raw| PathBuf::from(String::from_utf8_lossy(raw).to_string()))
            .collect()
    }

    /// Tracked and untracked-but-not-ignored files in the working tree.
    pub fn list_files(&self) -> Vec<PathBuf> {
        let Ok(out) = self.git(&["ls-files", "-co", "--exclude-standard", "-z"]) else {
            return Vec::new();
        };
        out.split(|b| *b == 0)
            .filter(|raw| !raw.is_empty())
            .map(|raw| PathBuf::from(String::from_utf8_lossy(raw).to_string()))
            .collect()
    }

    pub fn read_head(&self, path: &Path) -> Option<String> {
        self.read_at("HEAD", path)
    }

    pub fn read_worktree(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(self.root.join(path)).ok()
    }
}

/// The committed right-hand side of a range, if there is one. `A..` and
/// `A...` compare against the working tree, so they have no revision to test.
fn range_right(range: &str) -> Option<String> {
    let right = range
        .split_once("...")
        .or_else(|| range.split_once(".."))
        .map(|(_, right)| right.trim())?;
    if right.is_empty() {
        None
    } else {
        Some(right.to_string())
    }
}

fn strip_prefix_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw == "/dev/null" {
        return None;
    }
    let cleaned = raw.trim_matches('"');
    let without = cleaned
        .strip_prefix("a/")
        .or_else(|| cleaned.strip_prefix("b/"))
        .unwrap_or(cleaned);
    Some(PathBuf::from(without))
}

pub fn parse_unified(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut current: Option<FileDiff> = None;
    let mut renamed_old: Option<PathBuf> = None;

    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(f) = current.take() {
                files.push(f);
            }
            let path = rest
                .rsplit_once(" b/")
                .map(|(_, b)| PathBuf::from(b))
                .or_else(|| {
                    rest.split_whitespace()
                        .last()
                        .map(|p| PathBuf::from(p.strip_prefix("b/").unwrap_or(p).trim_matches('"')))
                });
            let old = rest
                .split_once(" b/")
                .map(|(a, _)| PathBuf::from(a.strip_prefix("a/").unwrap_or(a)));
            renamed_old = None;
            if let Some(path) = path {
                current = Some(FileDiff {
                    path,
                    old_path: old,
                    kind: ChangeKind::Modified,
                    added: Vec::new(),
                    removed: Vec::new(),
                    hunks: Vec::new(),
                });
            } else {
                current = None;
            }
            continue;
        }
        let Some(file) = current.as_mut() else {
            continue;
        };
        if line.starts_with("new file mode") {
            file.kind = ChangeKind::Added;
        } else if line.starts_with("deleted file mode") {
            file.kind = ChangeKind::Deleted;
        } else if let Some(old) = line.strip_prefix("rename from ") {
            renamed_old = Some(PathBuf::from(old.trim().trim_matches('"')));
        } else if let Some(new) = line.strip_prefix("rename to ") {
            file.kind = ChangeKind::Renamed;
            file.path = PathBuf::from(new.trim().trim_matches('"'));
            if let Some(old) = renamed_old.take() {
                file.old_path = Some(old);
            }
        } else if let Some(old) = line.strip_prefix("--- ") {
            if let Some(p) = strip_prefix_path(old) {
                file.old_path = Some(p);
            } else if file.kind == ChangeKind::Deleted {
                file.old_path = Some(file.path.clone());
            }
        } else if let Some(new) = line.strip_prefix("+++ ") {
            if let Some(p) = strip_prefix_path(new) {
                file.path = p;
            }
        } else if let Some(hunk) = line.strip_prefix("@@ ") {
            if let Some(h) = parse_hunk(hunk) {
                let new_end = if h.new_len == 0 {
                    h.new_start
                } else {
                    h.new_start + h.new_len - 1
                };
                if h.new_len > 0 {
                    file.added.extend(h.new_start..=new_end);
                }
                if h.old_len > 0 {
                    file.removed
                        .extend(h.old_start..=h.old_start + h.old_len - 1);
                }
                file.hunks.push(h);
            }
        }
    }
    if let Some(f) = current.take() {
        files.push(f);
    }
    for f in &mut files {
        f.added.sort_unstable();
        f.added.dedup();
        f.removed.sort_unstable();
        f.removed.dedup();
        if f.kind == ChangeKind::Deleted {
            f.added.clear();
        }
    }
    files.retain(|f| f.kind == ChangeKind::Deleted || !f.added.is_empty());
    files
}

fn parse_hunk(rest: &str) -> Option<LineHunk> {
    // `-old_start,old_len +new_start,new_len @@ context`
    let mut parts = rest.split_whitespace();
    let old = parts.next()?.strip_prefix('-')?;
    let new = parts.next()?.strip_prefix('+')?;
    let (old_start, old_len) = parse_range(old)?;
    let (new_start, new_len) = parse_range(new)?;
    Some(LineHunk {
        old_start,
        old_len,
        new_start,
        new_len,
    })
}

fn parse_range(spec: &str) -> Option<(usize, usize)> {
    let mut it = spec.split(',');
    let start: usize = it.next()?.parse().ok()?;
    let len: usize = match it.next() {
        Some(v) => v.parse().ok()?,
        None => 1,
    };
    Some((start, len))
}

/// Heuristic test-file detection by path convention.
pub fn is_test_path(path: &Path) -> bool {
    let s = path
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    let file = s.rsplit('/').next().unwrap_or(&s);
    s.split('/').any(|c| {
        matches!(
            c,
            "tests" | "test" | "__tests__" | "spec" | "specs" | "e2e" | "integration_tests"
        )
    }) || file.contains(".test.")
        || file.contains(".spec.")
        || file.contains("_test.")
        || file.contains("test_")
        || file.ends_with("_test.rs")
        || file.starts_with("test_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hunks_and_status() {
        let diff = "diff --git a/src/lib.rs b/src/lib.rs\n\
                    index 111..222 100644\n\
                    --- a/src/lib.rs\n\
                    +++ b/src/lib.rs\n\
                    @@ -1,0 +2,3 @@ fn f() {\n\
                    @@ -10 +13,0 @@\n";
        let files = parse_unified(diff);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, PathBuf::from("src/lib.rs"));
        assert_eq!(files[0].added, vec![2, 3, 4]);
        assert_eq!(files[0].removed, vec![10]);
    }

    #[test]
    fn parses_new_and_deleted_files() {
        let diff = "diff --git a/a.ts b/a.ts\nnew file mode 100644\n--- /dev/null\n+++ b/a.ts\n@@ -0,0 +1,2 @@\n\
                    diff --git a/b.ts b/b.ts\ndeleted file mode 100644\n--- a/b.ts\n+++ /dev/null\n@@ -1,2 +0,0 @@\n";
        let files = parse_unified(diff);
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].kind, ChangeKind::Added);
        assert_eq!(files[1].kind, ChangeKind::Deleted);
        assert!(files[1].added.is_empty());
    }

    #[test]
    fn range_right_parsing() {
        assert_eq!(range_right("main..HEAD"), Some("HEAD".into()));
        assert_eq!(range_right("origin/main...feature"), Some("feature".into()));
        assert_eq!(range_right("HEAD~3.."), None);
        assert_eq!(range_right("HEAD~3..."), None);
        assert_eq!(range_right("..HEAD"), Some("HEAD".into()));
    }
}
