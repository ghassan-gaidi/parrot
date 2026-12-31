//! `parrot` — diff-scoped static linting and mutation testing for test suites
//! that were written to pass rather than to verify.

pub mod agent;
pub mod ast;
pub mod baseline;
pub mod cache;
pub mod config;
pub mod git;
pub mod mcp;
pub mod mutator;
pub mod report;
pub mod rules;
pub mod runner;
pub mod tui;

use anyhow::Result;
use ast::{FunctionSpan, Language, ParsedFile, TestFn};
use baseline::{Baseline, BASELINE_VERSION};
use cache::Cache;
use config::{Config, RuleSetting};
use git::{DiffMode, FileDiff, Repo};
use mutator::Mutant;
use report::{FailOn, Report, Summary};
use rules::{Finding, ProductionRef, Severity};
use runner::{
    MutantStatus, Project, RunOutcome, Runner, RunnerKind, RunnerOptions, Scope, SurvivorGroup,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Options {
    pub mode: DiffMode,
    pub static_only: bool,
    pub max_mutants: Option<usize>,
    pub timeout_multiplier: Option<f64>,
    pub jobs: Option<usize>,
    pub quiet: bool,
    pub dry_run: bool,
    pub fail_on: Option<FailOn>,
    pub fail_on_survivors: bool,
    pub baseline: Option<PathBuf>,
    pub write_baseline: Option<PathBuf>,
    pub config: Option<PathBuf>,
    pub no_cache: bool,
    pub no_test_selection: bool,
    /// Run every test for a language instead of the narrowed scope.
    pub full_suite: bool,
    /// Repeat a survived mutant once before reporting it (default true).
    pub confirm_survivors: bool,
    /// Extra cargo features for Rust test runs.
    pub cargo_features: Vec<String>,
    /// Run Rust tests with `--all-features`.
    pub all_features: bool,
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
    let config = Config::load(&repo.root, options.config.as_deref())?;
    let max_mutants = options.max_mutants.or(config.max_mutants).unwrap_or(25);
    let timeout_multiplier = options
        .timeout_multiplier
        .or(config.timeout_multiplier)
        .unwrap_or(3.0);
    let jobs_option = options.jobs.or(config.jobs);
    let use_cache = !options.no_cache && config.cache.unwrap_or(true) && !options.dry_run;
    let use_test_selection = !options.no_test_selection && config.test_selection.unwrap_or(true);
    let full_suite = options.full_suite || config.full_suite.unwrap_or(false);
    let confirm_survivors = options.confirm_survivors && config.confirm_survivors.unwrap_or(true);
    let all_features = options.all_features || config.all_features.unwrap_or(false);
    let mut cargo_features: Vec<String> = options.cargo_features.clone();
    cargo_features.extend(config.cargo_features.iter().cloned());
    cargo_features.retain(|f| !f.is_empty());
    if all_features && !cargo_features.is_empty() {
        return Err(anyhow::anyhow!(
            "--all-features cannot be combined with --cargo-features or cargo_features"
        ));
    }
    config::validate_cargo_features(&cargo_features)?;
    let fail_on = if options.fail_on_survivors {
        FailOn::Survivors
    } else {
        options
            .fail_on
            .or(config.fail_on)
            .unwrap_or(FailOn::Findings)
    };
    let diffs: Vec<FileDiff> = repo
        .diff(&options.mode)?
        .into_iter()
        .filter(|d| !config.ignores_path(&d.path))
        .collect();
    let new_rev = repo.new_rev(&options.mode);
    // Snapshot fixture detection is per changed test file and cached lazily.
    let mut snapshot_cache: HashMap<PathBuf, bool> = HashMap::new();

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
            .filter(|t| !config.ignores_test(&t.name))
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

    // Test names present in the new revision across all changed files; a test
    // missing from one file but present in another was moved, not removed.
    let moved_tests: std::collections::HashSet<String> = analyses
        .iter()
        .flat_map(|a| a.parsed.extract_tests())
        .map(|t| t.name)
        .collect();

    let mut findings: Vec<Finding> = Vec::new();
    let mut suppressed_findings = 0usize;
    let base_rev = base_revision(&options.mode);
    // New test names in each changed file, used to recognize a test that was
    // moved to another changed test file, with or without a rename. A name
    // that already existed in the source file's base revision is not new.
    let mut cross_file_tests: Vec<(PathBuf, rules::NewTestCandidate)> = Vec::new();
    if config.rule("PAR009") != Some(RuleSetting::Off) {
        if let Some(base) = base_rev.as_deref() {
            for analysis in &analyses {
                let old_path = analysis
                    .diff
                    .old_path
                    .as_deref()
                    .unwrap_or(&analysis.diff.path);
                let old_names: std::collections::HashSet<String> = repo
                    .read_at(base, old_path)
                    .and_then(|src| ParsedFile::parse(&src, analysis.parsed.language).ok())
                    .map(|parsed| parsed.extract_tests().into_iter().map(|t| t.name).collect())
                    .unwrap_or_default();
                let lines: Vec<String> = analysis
                    .parsed
                    .source
                    .lines()
                    .map(|l| l.to_string())
                    .collect();
                for test in analysis.parsed.extract_tests() {
                    if test.name.starts_with("<anonymous") || old_names.contains(&test.name) {
                        continue;
                    }
                    cross_file_tests.push((
                        analysis.diff.path.clone(),
                        rules::NewTestCandidate {
                            file: analysis.diff.path.to_string_lossy().replace('\\', "/"),
                            name: test.name.clone(),
                            test: test.clone(),
                            body: rules::test_body_lines(test.start_line, test.end_line, &lines),
                            snippet: lines
                                .get(test.start_line.saturating_sub(1))
                                .map(|s| s.trim().to_string()),
                        },
                    ));
                }
            }
        }
    }
    for analysis in &analyses {
        let source_lines: Vec<String> = analysis
            .parsed
            .source
            .lines()
            .map(|l| l.to_string())
            .collect();
        for test in &analysis.tests {
            let snapshot_fixture_exists = if needs_snapshot_lookup(test) {
                *snapshot_cache
                    .entry(analysis.diff.path.clone())
                    .or_insert_with(|| {
                        fixture_exists(&repo, new_rev.as_deref(), &analysis.diff.path)
                    })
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
                assertion_helpers: &config.assertion_helpers,
            };
            for finding in rules::evaluate(&ctx) {
                if let Some(finding) =
                    accept_finding(finding, &config, &source_lines, &mut suppressed_findings)
                {
                    findings.push(finding);
                }
            }
        }
        // PAR009: removed or weakened tests compared with the base revision.
        if config.rule("PAR009") != Some(RuleSetting::Off) && !analysis.diff.is_new_file() {
            if let Some(base) = base_rev.as_deref() {
                let old_path = analysis
                    .diff
                    .old_path
                    .as_deref()
                    .unwrap_or(&analysis.diff.path);
                if let Some(old_src) = repo.read_at(base, old_path) {
                    if let Ok(old_parsed) = ParsedFile::parse(&old_src, analysis.parsed.language) {
                        let old_tests = old_parsed.extract_tests();
                        let new_tests = analysis.parsed.extract_tests();
                        let old_source_lines: Vec<String> =
                            old_src.lines().map(|l| l.to_string()).collect();
                        let other_new_tests: Vec<rules::NewTestCandidate> = cross_file_tests
                            .iter()
                            .filter(|(path, _)| path != &analysis.diff.path)
                            .map(|(_, candidate)| candidate.clone())
                            .collect();
                        for finding in rules::par009_deleted_or_weakened_with_moves(
                            &analysis.diff.path,
                            &old_tests,
                            &new_tests,
                            &moved_tests,
                            &old_source_lines,
                            &source_lines,
                            &other_new_tests,
                        ) {
                            if config.ignores_test(&finding.test) {
                                continue;
                            }
                            // A removed test only has a base-revision line. An
                            // inline comment on that line of the new file belongs
                            // to different code and must not silence it. A
                            // weakened moved test points into another file, so
                            // read that file's lines for inline suppression.
                            let removed = finding.message.contains("was removed in this diff");
                            let current_path =
                                analysis.diff.path.to_string_lossy().replace('\\', "/");
                            let finding_path = finding.file.clone();
                            let other_lines: Vec<String> =
                                if removed || finding_path == current_path {
                                    Vec::new()
                                } else {
                                    analyses
                                        .iter()
                                        .find(|a| {
                                            a.diff.path.to_string_lossy().replace('\\', "/")
                                                == finding_path
                                        })
                                        .map(|a| {
                                            a.parsed.source.lines().map(|l| l.to_string()).collect()
                                        })
                                        .unwrap_or_default()
                                };
                            let inline_lines: &[String] = if removed {
                                &[]
                            } else if finding_path == current_path {
                                &source_lines
                            } else {
                                &other_lines
                            };
                            if let Some(finding) = accept_finding(
                                finding,
                                &config,
                                inline_lines,
                                &mut suppressed_findings,
                            ) {
                                findings.push(finding);
                            }
                        }
                    }
                }
            }
        }
    }
    // PAR009 for deleted test files (which do not appear in `analyses`).
    if config.rule("PAR009") != Some(RuleSetting::Off) {
        if let Some(base) = base_rev.as_deref() {
            let all_new_tests: Vec<rules::NewTestCandidate> = cross_file_tests
                .iter()
                .map(|(_, candidate)| candidate.clone())
                .collect();
            for diff in &diffs {
                if diff.kind != git::ChangeKind::Deleted || !git::is_test_path(&diff.path) {
                    continue;
                }
                let Some(language) = Language::from_path(&diff.path) else {
                    continue;
                };
                let Some(old_src) = repo.read_at(base, &diff.path) else {
                    continue;
                };
                let Ok(old_parsed) = ParsedFile::parse(&old_src, language) else {
                    continue;
                };
                let old_tests = old_parsed.extract_tests();
                let old_source_lines: Vec<String> =
                    old_src.lines().map(|l| l.to_string()).collect();
                for finding in rules::par009_deleted_or_weakened_with_moves(
                    &diff.path,
                    &old_tests,
                    &[],
                    &moved_tests,
                    &old_source_lines,
                    &[],
                    &all_new_tests,
                ) {
                    if config.ignores_test(&finding.test) {
                        continue;
                    }
                    if let Some(finding) =
                        accept_finding(finding, &config, &[], &mut suppressed_findings)
                    {
                        findings.push(finding);
                    }
                }
            }
        }
    }
    // PAR011: production functions changed, but no test changed. Off by default.
    if matches!(
        config.rule("PAR011"),
        Some(RuleSetting::Warning | RuleSetting::Error)
    ) {
        let test_touched = analyses.iter().any(|a| {
            !a.tests.is_empty() || (git::is_test_path(&a.diff.path) && !a.diff.added.is_empty())
        });
        if !test_touched {
            let severity = if config.rule("PAR011") == Some(RuleSetting::Error) {
                Severity::Error
            } else {
                Severity::Warning
            };
            for analysis in &analyses {
                if git::is_test_path(&analysis.diff.path) {
                    continue;
                }
                for function in &analysis.functions {
                    if function.is_test
                        || !overlaps(&analysis.diff.added, function.start_line, function.end_line)
                    {
                        continue;
                    }
                    let line = analysis
                        .diff
                        .added
                        .iter()
                        .copied()
                        .find(|l| *l >= function.start_line && *l <= function.end_line)
                        .unwrap_or(function.start_line);
                    let finding = Finding {
                        rule: "PAR011".into(),
                        severity,
                        file: analysis.diff.path.to_string_lossy().replace('\\', "/"),
                        line,
                        test: String::new(),
                        message: format!(
                            "production function '{}' changed in this diff, but no test changed",
                            function.short_name()
                        ),
                        suggestion: "add or update a test for the changed behavior, or set PAR011 = \"off\" in .parrot.toml for refactors".into(),
                        snippet: source_lines_of(&analysis.parsed.source, line),
                    };
                    let source_lines: Vec<String> = analysis
                        .parsed
                        .source
                        .lines()
                        .map(|l| l.to_string())
                        .collect();
                    if let Some(finding) =
                        accept_finding(finding, &config, &source_lines, &mut suppressed_findings)
                    {
                        findings.push(finding);
                    }
                }
            }
        }
    }
    rules::sort_findings(&mut findings);

    let mut mutants: Vec<Mutant> = Vec::new();
    if !options.static_only && max_mutants > 0 {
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
        mutants.truncate(max_mutants);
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

    let jobs = jobs_option.unwrap_or_else(default_jobs);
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
    let mut cache = if use_cache {
        Some(Cache::load(&repo.root))
    } else {
        None
    };
    if !options.dry_run {
        for (language, group) in by_language {
            let changed_paths: Vec<PathBuf> = group.iter().map(|m| m.path.clone()).collect();
            let project = Project::detect_for(&repo.root, language, &changed_paths);
            let mut scope_files: Vec<PathBuf> = test_files
                .iter()
                .filter(|p| {
                    Language::from_path(p)
                        .map(|l| l.shares_runner(language))
                        .unwrap_or(false)
                })
                .filter(|p| {
                    project.package_dir.as_os_str().is_empty()
                        || p.starts_with(&project.package_dir)
                })
                .cloned()
                .collect();
            // `--full-suite` (or `full_suite = true`) runs every test for this
            // language and ignores the changed-file scope.
            if full_suite {
                scope_files.clear();
            }
            // Test selection: tests that call a changed function join the
            // scope even when no test file was touched. Changed test files
            // stay in scope too (union). This applies to Rust as well as JS
            // and Python, where it removes most scope-caused false survivors.
            if use_test_selection && !full_suite {
                let changed_names: std::collections::BTreeSet<String> =
                    group.iter().map(|m| m.function.clone()).collect();
                let names: Vec<String> = changed_names.into_iter().collect();
                for path in select_tests_by_call(&repo, new_rev.as_deref(), language, &names) {
                    if !project.package_dir.as_os_str().is_empty()
                        && !path.starts_with(&project.package_dir)
                    {
                        continue;
                    }
                    if !scope_files.contains(&path) {
                        scope_files.push(path);
                    }
                }
                scope_files.sort();
            }
            let (filter, target, include_lib) =
                if language == Language::Rust && !scope_files.is_empty() {
                    rust_scope(&scope_files)
                } else {
                    (None, None, false)
                };
            let scope = Scope {
                files: scope_files,
                filter,
                target: target.clone(),
                include_lib,
                features: if language == Language::Rust {
                    cargo_features.clone()
                } else {
                    Vec::new()
                },
                all_features: language == Language::Rust && all_features,
            };
            let scope_key =
                scope_fingerprint(&repo, new_rev.as_deref(), &scope, language, project.kind);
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
                    timeout_multiplier,
                    jobs,
                    quiet: options.quiet,
                    confirm_survivors,
                },
            );
            match runner.run(
                &repo.root,
                new_rev.as_deref(),
                &group,
                &scope,
                &group_sources,
                &scope_key,
                cache.as_mut(),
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

    classify_survivors(&repo, new_rev.as_deref(), &mut mutation);

    if let Some(c) = &cache {
        if let Err(e) = c.save(&repo.root) {
            if !options.quiet {
                eprintln!("parrot: could not save mutation cache: {e:#}");
            }
        }
    }

    let mut suppressed_survivors = 0usize;
    if let Some(path) = &options.baseline {
        let baseline_path = if path.is_absolute() {
            path.clone()
        } else {
            repo.root.join(path)
        };
        if let Some(baseline) = Baseline::load(&baseline_path)? {
            if !options.quiet {
                eprintln!(
                    "parrot: baseline loaded ({} entries) from {}",
                    baseline.entries.len(),
                    baseline_path.display()
                );
            }
            let before = findings.len();
            findings.retain(|f| !baseline.contains(&baseline::finding_key(f)));
            suppressed_findings += before - findings.len();
            for run in &mut mutation {
                let before = run.results.len();
                run.results.retain(|r| {
                    !(r.status == MutantStatus::Survived
                        && baseline.contains(&baseline::survivor_key(r)))
                });
                suppressed_survivors += before - run.results.len();
            }
        }
    }
    if let Some(path) = &options.write_baseline {
        let baseline_path = if path.is_absolute() {
            path.clone()
        } else {
            repo.root.join(path)
        };
        let mut entries: Vec<String> = findings.iter().map(baseline::finding_key).collect();
        for run in &mutation {
            for result in &run.results {
                if result.status == MutantStatus::Survived {
                    entries.push(baseline::survivor_key(result));
                }
            }
        }
        // Entries accepted by `--baseline` were filtered out above; keep them
        // when the baseline is rewritten, so updating it does not drop old
        // acceptances.
        if let Some(path) = &options.baseline {
            let baseline_path = if path.is_absolute() {
                path.clone()
            } else {
                repo.root.join(path)
            };
            if let Some(existing) = Baseline::load(&baseline_path)? {
                entries.extend(existing.entries);
            }
        }
        entries.sort();
        entries.dedup();
        let baseline = Baseline {
            version: BASELINE_VERSION,
            entries,
        };
        baseline.save(&baseline_path)?;
        if !options.quiet {
            eprintln!(
                "parrot: wrote baseline ({} entries) to {}",
                baseline.entries.len(),
                baseline_path.display()
            );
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

    let cached = mutation
        .iter()
        .flat_map(|m| &m.results)
        .filter(|r| r.cached)
        .count();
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
        fail_on,
        summary: Summary {
            findings: findings.len(),
            by_rule,
            mutants: mutants_generated,
            killed,
            survived,
            timed_out,
            skipped,
            baseline_failed,
            suppressed_findings,
            suppressed_survivors,
            cached,
        },
    })
}

/// Apply `.parrot.toml` rule overrides and inline `parrot-ignore` comments to
/// one finding. Returns `None` when the finding is turned off or suppressed.
fn accept_finding(
    mut finding: Finding,
    config: &Config,
    source_lines: &[String],
    suppressed_findings: &mut usize,
) -> Option<Finding> {
    match config.rule(&finding.rule) {
        Some(RuleSetting::Off) => return None,
        Some(RuleSetting::Warning) => finding.severity = Severity::Warning,
        Some(RuleSetting::Error) => finding.severity = Severity::Error,
        None => {}
    }
    if let Some(ignored) = rules::inline_suppression(source_lines, finding.line) {
        if ignored.is_empty() || ignored.iter().any(|r| r == &finding.rule) {
            *suppressed_findings += 1;
            return None;
        }
    }
    Some(finding)
}

/// Fingerprint of the test scope: runner selection plus the contents of every
/// test file that the run executes. Any change to those tests invalidates
/// cached results.
///
/// The file list depends on the scope:
/// - narrowed scope: the selected files, plus the Rust library unit tests that
///   run with an integration target (`--lib --test <name>`);
/// - full-suite or empty scope: every test file of the language (same scan cap
///   as test selection), because `cargo test` / `pytest` / `vitest` with no
///   file argument runs all of them.
fn scope_fingerprint(
    repo: &Repo,
    rev: Option<&str>,
    scope: &Scope,
    language: Language,
    runner: RunnerKind,
) -> String {
    let shares = |p: &PathBuf| {
        Language::from_path(p)
            .map(|l| l.shares_runner(language))
            .unwrap_or(false)
    };
    let mut files = scope.files.clone();
    if files.is_empty() {
        files.extend(repo_test_files(repo, rev).into_iter().filter(shares));
    } else if scope.include_lib {
        let unit_tests = repo_test_files(repo, rev).into_iter().filter(|p| {
            Language::from_path(p) == Some(Language::Rust)
                && p.components().any(|c| c.as_os_str() == "src")
        });
        files.extend(unit_tests);
    }
    files.sort();
    files.dedup();
    let mut material = format!(
        "{}|{}|{:?}|{:?}|{}|{}|{}",
        language.name(),
        runner.as_str(),
        scope.filter,
        scope.target,
        scope.features.join(","),
        scope.all_features,
        files.len()
    );
    for path in &files {
        let content = match rev {
            Some(rev) => repo.read_at(rev, path),
            None => repo.read_worktree(path),
        };
        material.push('|');
        material.push_str(&path.to_string_lossy());
        material.push('|');
        material.push_str(&cache::hash_str(content.as_deref().unwrap_or("")));
    }
    cache::hash_str(&material)
}

/// Find test files (JS/Python) that contain a test calling one of the changed
/// functions. Used to narrow mutation runs when no test file was changed.
fn select_tests_by_call(
    repo: &Repo,
    rev: Option<&str>,
    language: Language,
    function_names: &[String],
) -> Vec<PathBuf> {
    if function_names.is_empty() {
        return Vec::new();
    }
    let candidates: Vec<PathBuf> = match rev {
        Some(rev) => repo.list_files_at(rev),
        None => repo.list_files(),
    };
    let mut selected = Vec::new();
    let mut examined = 0usize;
    for path in candidates {
        if examined >= 400 {
            break;
        }
        if !git::is_test_path(&path) {
            continue;
        }
        let Some(file_language) = Language::from_path(&path) else {
            continue;
        };
        if !file_language.shares_runner(language) {
            continue;
        }
        examined += 1;
        let source = match rev {
            Some(rev) => repo.read_at(rev, &path),
            None => repo.read_worktree(&path),
        };
        let Some(source) = source else { continue };
        let Ok(parsed) = ParsedFile::parse(&source, file_language) else {
            continue;
        };
        let calls_changed = parsed.extract_tests().iter().any(|t| {
            t.calls
                .iter()
                .any(|c| function_names.iter().any(|n| n == &c.name))
        });
        if calls_changed {
            selected.push(path);
        }
    }
    selected
}

/// Label each survived mutant so review can start with the easy cases:
/// `no_coverage` when no test calls the changed function, `needs_test` when
/// tests call it but none pin the mutated behavior.
fn classify_survivors(repo: &Repo, rev: Option<&str>, runs: &mut [RunOutcome]) {
    for run in runs.iter_mut() {
        let any_survived = run
            .results
            .iter()
            .any(|r| r.status == MutantStatus::Survived);
        if !any_survived {
            continue;
        }
        let all_tests =
            run.scope.is_empty() || (run.scope.len() == 1 && run.scope[0] == "<all tests>");
        let mut tests: Vec<TestFn> = Vec::new();
        if !all_tests {
            for path in &run.scope {
                tests.extend(parse_tests(repo, rev, Path::new(path)));
            }
        }
        // When the scoped tests do not call the function (or the scope is the
        // full suite), scan the repository's test files once. Rust unit tests
        // live inside `src/` files, so include those too.
        let mut scanned = false;
        for result in &mut run.results {
            if result.status != MutantStatus::Survived {
                continue;
            }
            let mut called = tests.iter().any(|t| t.calls_named(&result.mutant.function));
            if !called && !scanned {
                scanned = true;
                for path in repo_test_files(repo, rev) {
                    tests.extend(parse_tests(repo, rev, &path));
                }
                called = tests.iter().any(|t| t.calls_named(&result.mutant.function));
            }
            result.survivor_group = Some(if called {
                SurvivorGroup::NeedsTest
            } else {
                SurvivorGroup::NoCoverage
            });
        }
    }
}

fn parse_tests(repo: &Repo, rev: Option<&str>, path: &Path) -> Vec<TestFn> {
    let Some(language) = Language::from_path(path) else {
        return Vec::new();
    };
    let source = match rev {
        Some(rev) => repo.read_at(rev, path),
        None => repo.read_worktree(path),
    };
    let Some(source) = source else {
        return Vec::new();
    };
    ParsedFile::parse(&source, language)
        .map(|p| p.extract_tests())
        .unwrap_or_default()
}

fn repo_test_files(repo: &Repo, rev: Option<&str>) -> Vec<PathBuf> {
    let files = match rev {
        Some(rev) => repo.list_files_at(rev),
        None => repo.list_files(),
    };
    let mut out = Vec::new();
    for path in files {
        let Some(language) = Language::from_path(&path) else {
            continue;
        };
        let rust_src =
            language == Language::Rust && path.components().any(|c| c.as_os_str() == "src");
        if !git::is_test_path(&path) && !rust_src {
            continue;
        }
        out.push(path);
        if out.len() >= 300 {
            break;
        }
    }
    out
}

/// Base revision of the diff for PAR009 comparisons.
fn base_revision(mode: &DiffMode) -> Option<String> {
    match mode {
        DiffMode::WorkingTree => Some("HEAD".to_string()),
        DiffMode::Range(r) => {
            let left = r
                .split_once("...")
                .or_else(|| r.split_once(".."))
                .map(|(left, _)| left.trim())?;
            if left.is_empty() {
                None
            } else {
                Some(left.to_string())
            }
        }
    }
}

fn source_lines_of(source: &str, line: usize) -> Option<String> {
    source
        .lines()
        .nth(line.saturating_sub(1))
        .map(|s| s.trim().to_string())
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
fn rust_scope(test_files: &[PathBuf]) -> (Option<String>, Option<String>, bool) {
    // Only real test sources scope a cargo run: files under `src/` (unit-test
    // modules) and files directly in a `tests/` directory (integration-test
    // targets). Nested fixtures such as `tests/ui/foo.rs` (trybuild) are not
    // runnable on their own, so filtering by their stem would run zero tests.
    let eligible: Vec<&PathBuf> = test_files
        .iter()
        .filter(|p| {
            let dirs: Vec<String> = p
                .parent()
                .map(|d| {
                    d.components()
                        .map(|c| c.as_os_str().to_string_lossy().to_string())
                        .collect()
                })
                .unwrap_or_default();
            dirs.iter().any(|n| n == "src") || dirs.last().map(|n| n == "tests").unwrap_or(false)
        })
        .collect();
    if eligible.len() == 1 {
        let path = eligible[0];
        let dirs: Vec<String> = path
            .parent()
            .map(|p| {
                p.components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect()
            })
            .unwrap_or_default();
        // Only `<pkg>/tests/<name>.rs` is a cargo integration-test target.
        // `src/tests/<name>.rs` is a unit-test module of the library, so its
        // stem is a test-name filter, not a `--test` target.
        let in_tests_dir = dirs.last().map(|n| n == "tests").unwrap_or(false);
        let under_src = dirs.iter().any(|n| n == "src");
        if in_tests_dir && !under_src {
            if let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().to_string()) {
                if !matches!(stem.as_str(), "mod" | "lib" | "main") {
                    // Also run the library unit tests: changed integration
                    // tests are often not the only tests covering a changed
                    // function (this caused most real-PR false survivors).
                    return (None, Some(stem), true);
                }
            }
        }
    }
    (rust_filter(&eligible), None, false)
}

fn rust_filter(test_files: &[&PathBuf]) -> Option<String> {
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

/// Does the changed test file have a reviewed snapshot fixture? Checks the
/// sibling `__snapshots__` / `snapshots` directory for a file named after the
/// test file (for example `calc.test.ts.snap`, or insta's `calc__test.snap`).
fn fixture_exists(repo: &Repo, rev: Option<&str>, test_file: &Path) -> bool {
    let dir = test_file.parent().unwrap_or_else(|| Path::new(""));
    let name = test_file
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let stem = test_file
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let dirs = [dir.join("__snapshots__"), dir.join("snapshots")];
    let matches = |path: &Path| -> bool {
        let Some(parent) = path.parent() else {
            return false;
        };
        if !dirs.iter().any(|d| d == parent) {
            return false;
        }
        let Some(fname) = path.file_name().map(|s| s.to_string_lossy().to_string()) else {
            return false;
        };
        fname.starts_with(&format!("{name}."))
            || fname.starts_with(&format!("{stem}."))
            || fname.starts_with(&format!("{stem}__"))
    };
    match rev {
        Some(rev) => repo.list_files_at(rev).iter().any(|p| matches(p)),
        None => {
            for d in &dirs {
                let full = repo.root.join(d);
                let Ok(entries) = std::fs::read_dir(&full) else {
                    continue;
                };
                for entry in entries.flatten() {
                    if entry
                        .path()
                        .extension()
                        .map(|e| e == "snap")
                        .unwrap_or(false)
                    {
                        let rel = d.join(entry.file_name());
                        if matches(&rel) {
                            return true;
                        }
                    }
                }
            }
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_integration_tests_scope_by_target() {
        let (filter, target, lib) = rust_scope(&[PathBuf::from("tests/seeded_partial.rs")]);
        assert_eq!(filter, None);
        assert_eq!(target.as_deref(), Some("seeded_partial"));
        assert!(lib, "an integration target also runs library unit tests");

        let (filter, target, lib) = rust_scope(&[PathBuf::from("src/calc.rs")]);
        assert_eq!(target, None);
        assert_eq!(filter.as_deref(), Some("calc"));
        assert!(!lib);

        // A unit-test module inside src/tests is not an integration target.
        let (filter, target, lib) = rust_scope(&[PathBuf::from("src/tests/iter_equal_names.rs")]);
        assert_eq!(target, None);
        assert_eq!(filter.as_deref(), Some("iter_equal_names"));
        assert!(!lib);

        // Integration tests of a workspace package still scope by target.
        let (filter, target, lib) = rust_scope(&[PathBuf::from("crates/app/tests/it.rs")]);
        assert_eq!(filter, None);
        assert_eq!(target.as_deref(), Some("it"));
        assert!(lib);

        // Nested fixtures such as trybuild UI tests are not test targets;
        // no filter means the full suite runs instead of matching zero tests.
        let (filter, target, lib) = rust_scope(&[PathBuf::from("tests/ui/field-access-fmt.rs")]);
        assert_eq!(filter, None);
        assert_eq!(target, None);
        assert!(!lib);
    }

    #[test]
    fn overlap_is_inclusive() {
        assert!(overlaps(&[5], 5, 9));
        assert!(overlaps(&[9], 5, 9));
        assert!(!overlaps(&[10], 5, 9));
    }
}
