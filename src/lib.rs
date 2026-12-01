//! `parrot` — diff-scoped static linting and mutation testing for test suites
//! that were written to pass rather than to verify.

pub mod ast;
pub mod git;
pub mod mutator;
pub mod report;
pub mod rules;
pub mod runner;

use anyhow::Result;
use ast::{FunctionSpan, Language, ParsedFile, TestFn};
use git::{DiffMode, FileDiff, Repo};
use mutator::Mutant;
use report::{Report, Summary};
use rules::ProductionRef;
use runner::{Project, RunOutcome, Runner, RunnerOptions, Scope};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Options {
    pub mode: DiffMode,
    pub static_only: bool,
    pub max_mutants: usize,
    pub timeout_multiplier: f64,
    pub jobs: Option<usize>,
    pub quiet: bool,
    pub dry_run: bool,
}

struct FileAnalysis {
    diff: FileDiff,
    parsed: ParsedFile,
    tests: Vec<TestFn>,
    functions: Vec<FunctionSpan>,
}

pub fn run(options: Options) -> Result<Report> {
    let started = Instant::now();
    let cwd = std::env::current_dir()?;
    let repo = Repo::discover(&cwd)?;
    let diffs = repo.diff(&options.mode)?;
    let new_rev = repo.new_rev(&options.mode);
    // Walking the repo for snapshot fixtures is only needed when a changed
    // test actually adds a snapshot/blob. Cache the result lazily.
    let mut snapshot_cache: Option<bool> = None;
    let snapshot_lookup = || match &new_rev {
        Some(rev) => repo.has_snapshot_fixtures_at(rev),
        None => find_snapshot_fixtures(&repo.root),
    };

    let mut analyses: Vec<FileAnalysis> = Vec::new();
    for diff in &diffs {
        if diff.kind == git::ChangeKind::Deleted {
            continue;
        }
        let Some(language) = Language::from_path(&diff.path) else {
            continue;
        };
        let source = match &new_rev {
            Some(rev) => repo.read_at(rev, &diff.path),
            None => repo.read_worktree(&diff.path),
        };
        let Some(source) = source else { continue };
        let parsed = match ParsedFile::parse(&source, language) {
            Ok(p) => p,
            Err(e) => {
                if !options.quiet {
                    eprintln!("parrot: skipping {}: {e}", diff.path.display());
                }
                continue;
            }
        };
        let all_tests = parsed.extract_tests();
        let tests: Vec<TestFn> = all_tests
            .into_iter()
            .filter(|t| diff.is_new_file() || overlaps(&diff.added, t.start_line, t.end_line))
            .collect();
        let functions = parsed.extract_functions();
        analyses.push(FileAnalysis {
            diff: diff.clone(),
            parsed,
            tests,
            functions,
        });
    }

    // Cross-file index of production functions changed in this diff, used by
    // PAR003/PAR004 when tests live in a different file.
    let production: Vec<ProductionRef> = analyses
        .iter()
        .flat_map(|a| {
            a.functions
                .iter()
                .filter(|f| !f.is_test && overlaps(&a.diff.added, f.start_line, f.end_line))
                .map(|f| ProductionRef {
                    path: a.diff.path.clone(),
                    span: f.clone(),
                })
        })
        .collect();

    let mut findings = Vec::new();
    for analysis in &analyses {
        if analysis.tests.is_empty() {
            continue;
        }
        let source_lines: Vec<String> = analysis
            .parsed
            .source
            .lines()
            .map(|l| l.to_string())
            .collect();
        for test in &analysis.tests {
            let snapshot_fixture_exists = if needs_snapshot_lookup(test) {
                *snapshot_cache.get_or_insert_with(&snapshot_lookup)
            } else {
                false
            };
            let ctx = rules::RuleContext {
                file: &analysis.diff.path,
                added: &analysis.diff.added,
                source_lines: &source_lines,
                test,
                production: &production,
                snapshot_fixture_exists,
                file_is_new: analysis.diff.is_new_file(),
            };
            findings.extend(rules::evaluate(&ctx));
        }
    }
    rules::sort_findings(&mut findings);

    let mut mutants: Vec<Mutant> = Vec::new();
    if !options.static_only && options.max_mutants > 0 {
        for analysis in &analyses {
            if git::is_test_path(&analysis.diff.path) {
                continue;
            }
            let changed: Vec<FunctionSpan> = analysis
                .functions
                .iter()
                .filter(|f| !f.is_test && overlaps(&analysis.diff.added, f.start_line, f.end_line))
                .cloned()
                .collect();
            if changed.is_empty() {
                continue;
            }
            mutants.extend(mutator::generate(
                &analysis.parsed,
                &analysis.diff.path,
                &analysis.diff.added,
                &changed,
            ));
        }
        mutants.sort_by(|a, b| {
            (
                a.operator.priority(),
                a.file.as_str(),
                a.start_byte,
                a.replacement.as_str(),
            )
                .cmp(&(
                    b.operator.priority(),
                    b.file.as_str(),
                    b.start_byte,
                    b.replacement.as_str(),
                ))
        });
        mutants.dedup_by(|a, b| {
            a.file == b.file && a.start_byte == b.start_byte && a.replacement == b.replacement
        });
        mutants.truncate(options.max_mutants);
        for (i, m) in mutants.iter_mut().enumerate() {
            m.id = format!("M{:03}", i + 1);
        }
    }

    let planned_mutants = if options.dry_run {
        mutants.clone()
    } else {
        Vec::new()
    };
    let planned_count = mutants.len();

    let jobs = options.jobs.unwrap_or_else(default_jobs);
    let mut sources: HashMap<PathBuf, String> = HashMap::new();
    for analysis in &analyses {
        sources.insert(analysis.diff.path.clone(), analysis.parsed.source.clone());
    }

    // Group mutants by language so each group uses its own project runner.
    let mut by_language: BTreeMap<Language, Vec<Mutant>> = BTreeMap::new();
    for mutant in mutants {
        let Some(language) = Language::from_path(&mutant.path) else {
            continue;
        };
        by_language.entry(language).or_default().push(mutant);
    }

    let test_files: Vec<PathBuf> = analyses
        .iter()
        .filter(|a| !a.tests.is_empty() || git::is_test_path(&a.diff.path))
        .map(|a| a.diff.path.clone())
        .collect();

    let mut mutation: Vec<RunOutcome> = Vec::new();
    let mut baseline_failed = false;
    if !options.dry_run {
        for (language, group) in by_language {
            let project = Project::detect(&repo.root, language);
            let scope_files: Vec<PathBuf> = test_files
                .iter()
                .filter(|p| {
                    Language::from_path(p)
                        .map(|l| l.shares_runner(language))
                        .unwrap_or(false)
                })
                .cloned()
                .collect();
            let (filter, target) = if language == Language::Rust {
                rust_scope(&scope_files)
            } else {
                (None, None)
            };
            let scope = Scope {
                files: scope_files,
                filter,
                target: target.clone(),
            };
            let group_sources: HashMap<PathBuf, String> = sources
                .iter()
                .filter(|(p, _)| group.iter().any(|m| &m.path == *p))
                .map(|(p, s)| (p.clone(), s.clone()))
                .collect();
            if !options.quiet {
                eprintln!(
                    "parrot: mutation [{}] — {} mutant(s), runner: {}",
                    language.name(),
                    group.len(),
                    project.kind.as_str()
                );
            }
            let runner = Runner::new(
                project,
                RunnerOptions {
                    timeout_multiplier: options.timeout_multiplier,
                    jobs,
                    quiet: options.quiet,
                },
            );
            match runner.run(
                &repo.root,
                new_rev.as_deref(),
                &group,
                &scope,
                &group_sources,
            ) {
                Ok(outcome) => {
                    if !outcome.baseline.ok {
                        baseline_failed = true;
                    }
                    mutation.push(outcome);
                }
                Err(e) => {
                    if !options.quiet {
                        eprintln!("parrot: mutation group {} failed: {e:#}", language.name());
                    }
                    baseline_failed = true;
                }
            }
        }
    }

    let mutants_generated = if options.dry_run {
        planned_count
    } else {
        mutation.iter().map(|m| m.results.len()).sum::<usize>()
    };
    let killed = mutation
        .iter()
        .flat_map(|m| &m.results)
        .filter(|r| r.status == runner::MutantStatus::Killed)
        .count();
    let survived = mutation
        .iter()
        .flat_map(|m| &m.results)
        .filter(|r| r.status == runner::MutantStatus::Survived)
        .count();
    let timed_out = mutation
        .iter()
        .flat_map(|m| &m.results)
        .filter(|r| r.status == runner::MutantStatus::TimedOut)
        .count();
    let skipped = mutation
        .iter()
        .flat_map(|m| &m.results)
        .filter(|r| {
            matches!(
                r.status,
                runner::MutantStatus::Skipped | runner::MutantStatus::BaselineFailed
            )
        })
        .count();

    let mut by_rule: BTreeMap<String, usize> = BTreeMap::new();
    for f in &findings {
        *by_rule.entry(f.rule.clone()).or_default() += 1;
    }

    Ok(Report {
        version: env!("CARGO_PKG_VERSION").to_string(),
        mode: options.mode.label(),
        repo: repo.root.to_string_lossy().to_string(),
        duration_ms: started.elapsed().as_millis() as u64,
        files_scanned: analyses.len(),
        static_findings: findings.clone(),
        mutation,
        mutants_generated,
        dry_run: options.dry_run,
        static_only: options.static_only,
        planned_mutants,
        summary: Summary {
            findings: findings.len(),
            by_rule,
            mutants: mutants_generated,
            killed,
            survived,
            timed_out,
            skipped,
            baseline_failed,
        },
    })
}

fn overlaps(added: &[usize], start: usize, end: usize) -> bool {
    added.iter().any(|l| *l >= start && *l <= end)
}

fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .clamp(1, 4)
}

/// Rust scoping: prefer a cargo integration-test target over a name filter.
/// `cargo test <filter>` matches test function paths, not file stems, so
/// `tests/foo.rs` would otherwise select zero tests.
fn rust_scope(test_files: &[PathBuf]) -> (Option<String>, Option<String>) {
    if test_files.len() == 1 {
        let path = &test_files[0];
        let in_tests_dir = path
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n == "tests")
            .unwrap_or(false);
        if in_tests_dir {
            if let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().to_string()) {
                if !matches!(stem.as_str(), "mod" | "lib" | "main") {
                    return (None, Some(stem));
                }
            }
        }
    }
    (rust_filter(test_files), None)
}

fn rust_filter(test_files: &[PathBuf]) -> Option<String> {
    let mut stems: Vec<String> = test_files
        .iter()
        .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().to_string()))
        .filter(|s| s != "tests" && s != "mod" && s != "lib" && s != "main")
        .collect();
    stems.sort();
    stems.dedup();
    if stems.len() == 1 {
        stems.pop()
    } else {
        None
    }
}

fn needs_snapshot_lookup(test: &TestFn) -> bool {
    !test.snapshot_lines.is_empty()
        || test.assertions.iter().any(|a| {
            a.expected_raw
                .as_deref()
                .map(|raw| {
                    raw.len() > 120
                        && (raw.contains('"') || raw.contains('\'') || raw.contains('`'))
                })
                .unwrap_or(false)
        })
}

/// Does the repo carry any reviewed snapshot fixtures?
fn find_snapshot_fixtures(root: &Path) -> bool {
    let mut checked = 0usize;
    for entry in walkdir::WalkDir::new(root)
        .max_depth(6)
        .into_iter()
        .filter_entry(|e| {
            !matches!(
                e.file_name().to_string_lossy().as_ref(),
                "node_modules" | "target" | ".git" | "dist" | "build" | ".venv" | "venv"
            )
        })
        .flatten()
    {
        checked += 1;
        if checked > 20_000 {
            break;
        }
        if entry.file_type().is_file()
            && entry
                .path()
                .extension()
                .map(|e| e == "snap")
                .unwrap_or(false)
        {
            return true;
        }
        if entry.file_type().is_dir()
            && matches!(
                entry.file_name().to_string_lossy().as_ref(),
                "__snapshots__" | "snapshots"
            )
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_integration_tests_scope_by_target() {
        let (filter, target) = rust_scope(&[PathBuf::from("tests/seeded_partial.rs")]);
        assert_eq!(filter, None);
        assert_eq!(target.as_deref(), Some("seeded_partial"));

        let (filter, target) = rust_scope(&[PathBuf::from("src/calc.rs")]);
        assert_eq!(target, None);
        assert_eq!(filter.as_deref(), Some("calc"));
    }

    #[test]
    fn overlap_is_inclusive() {
        assert!(overlaps(&[5], 5, 9));
        assert!(overlaps(&[9], 5, 9));
        assert!(!overlaps(&[10], 5, 9));
    }
}
