//! Empirical benchmark harness (`cargo bench --bench oss_corpus`).
//!
//! Three measurements:
//! 1. Static engine throughput over real AIDev (`hao-li/AIDev`) test-file
//!    patches fetched into `data/aidev_corpus.jsonl`.
//! 2. End-to-end `parrot` static run over a synthetic git repo built from those
//!    real patches (includes git diff, tree-sitter parsing, rule evaluation).
//! 3. End-to-end diff-scoped mutation run on a real `cargo test` fixture,
//!    including baseline and per-mutant timings.
//!
//! No criterion dependency: repeated wall-clock samples with warm-up are enough
//! for the handful of milliseconds scale parrot targets.

use parrot::ast::{Language, ParsedFile};
use parrot::git::DiffMode;
use parrot::{report::Report, Options};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::TempDir;

const AIDEV_CORPUS: &str = "data/aidev_corpus.jsonl";
const SWEBENCH_CORPUS: &str = "data/swebench_corpus.jsonl";
const ROUNDS: usize = 3;

struct Sample {
    filename: PathBuf,
    language: Language,
    before: String,
    after: String,
}

fn main() {
    println!("parrot oss_corpus benchmark");
    let samples = load_corpus();
    if samples.is_empty() {
        println!("no corpus; run scripts/fetch_aidev.py and scripts/fetch_swebench.py first");
    } else {
        bench_static_ir(&samples);
        bench_end_to_end(&samples);
    }
    bench_mutation();
}

fn load_corpus() -> Vec<Sample> {
    let mut out = load_aidev(Path::new(AIDEV_CORPUS));
    out.extend(load_swebench(Path::new(SWEBENCH_CORPUS)));
    out
}

fn load_aidev(path: &Path) -> Vec<Sample> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(filename) = row["filename"].as_str() else {
            continue;
        };
        let Some(language) = Path::new(filename)
            .extension()
            .and_then(|e| e.to_str())
            .and_then(|_| Language::from_path(Path::new(filename)))
        else {
            continue;
        };
        let Some(patch) = row["patch"].as_str() else {
            continue;
        };
        let (before, after) = synthesize(patch);
        if after.trim().is_empty() {
            continue;
        }
        let unique = format!(
            "aidev-{}-{}",
            row["pr_id"].as_i64().unwrap_or(0),
            row["sha"].as_str().unwrap_or("unknown")
        );
        out.push(Sample {
            filename: PathBuf::from(unique).join(filename),
            language,
            before,
            after,
        });
    }
    out
}

fn load_swebench(path: &Path) -> Vec<Sample> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(instance) = row["instance_id"].as_str() else {
            continue;
        };
        for key in ["patch", "test_patch"] {
            let Some(patch) = row[key].as_str() else {
                continue;
            };
            for (filename, section) in split_patch(patch) {
                let Some(language) = Language::from_path(Path::new(&filename)) else {
                    continue;
                };
                let (before, after) = synthesize(&section);
                if after.trim().is_empty() {
                    continue;
                }
                out.push(Sample {
                    filename: PathBuf::from(instance).join(filename),
                    language,
                    before,
                    after,
                });
            }
        }
    }
    out
}

/// Split a multi-file unified diff into `(new_path, hunk body)` sections.
fn split_patch(patch: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in patch.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(done) = current.take() {
                out.push(done);
            }
            let path = rest
                .rsplit_once(" b/")
                .map(|(_, b)| b.trim().to_string())
                .unwrap_or_default();
            current = Some((path, String::new()));
        } else if let Some((_, body)) = current.as_mut() {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some(done) = current.take() {
        out.push(done);
    }
    out
}

/// Reconstruct approximate before/after files from a unified patch: context
/// lines appear in both, `+` only after, `-` only before.
fn synthesize(patch: &str) -> (String, String) {
    let mut before = String::new();
    let mut after = String::new();
    for line in patch.lines() {
        if line.starts_with("@@")
            || line.starts_with("diff --git")
            || line.starts_with("index ")
            || line.starts_with("--- ")
            || line.starts_with("+++ ")
        {
            continue;
        }
        if let Some(rest) = line.strip_prefix('+') {
            after.push_str(rest);
            after.push('\n');
        } else if let Some(rest) = line.strip_prefix('-') {
            before.push_str(rest);
            before.push('\n');
        } else if let Some(rest) = line.strip_prefix(' ') {
            before.push_str(rest);
            before.push('\n');
            after.push_str(rest);
            after.push('\n');
        }
    }
    (before, after)
}

fn bench_static_ir(samples: &[Sample]) {
    println!("\n== static engine (tree-sitter + IR extraction) ==");
    println!("files: {}", samples.len());
    // Warm up.
    let _ = extract_all(samples);
    let mut samples_ms = Vec::new();
    let mut parsed_files = 0usize;
    let mut test_fns = 0usize;
    let mut production_fns = 0usize;
    for _ in 0..ROUNDS {
        let started = Instant::now();
        let stats = extract_all(samples);
        samples_ms.push(started.elapsed());
        parsed_files = stats.0;
        test_fns = stats.1;
        production_fns = stats.2;
    }
    let best = samples_ms.iter().min().copied().unwrap_or_default();
    let mean = samples_ms.iter().sum::<Duration>() / samples_ms.len() as u32;
    println!("parsed {parsed_files} files, {test_fns} test fns, {production_fns} production fns");
    println!(
        "best {:.2} ms, mean {:.2} ms → {:.0} files/s, {:.1} µs/file",
        best.as_secs_f64() * 1e3,
        mean.as_secs_f64() * 1e3,
        parsed_files as f64 / mean.as_secs_f64(),
        mean.as_secs_f64() * 1e6 / parsed_files.max(1) as f64
    );
}

fn extract_all(samples: &[Sample]) -> (usize, usize, usize) {
    let mut files = 0;
    let mut tests = 0;
    let mut production = 0;
    for sample in samples {
        let Ok(parsed) = ParsedFile::parse(&sample.after, sample.language) else {
            continue;
        };
        files += 1;
        tests += parsed.extract_tests().len();
        production += parsed
            .extract_functions()
            .iter()
            .filter(|f| !f.is_test)
            .count();
    }
    (files, tests, production)
}

fn bench_end_to_end(samples: &[Sample]) {
    println!("\n== end-to-end static run (git diff + parse + rules) ==");
    let dir = tempfile::tempdir().expect("tempdir");
    if init_corpus_repo(&dir, samples).is_err() {
        println!("could not build corpus repo; skipping");
        return;
    }
    let original = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let options = Options {
        mode: DiffMode::WorkingTree,
        static_only: true,
        max_mutants: Some(25),
        timeout_multiplier: Some(3.0),
        jobs: None,
        quiet: true,
        dry_run: false,
        fail_on: None,
        fail_on_survivors: false,
        baseline: None,
        write_baseline: None,
        config: None,
        no_cache: true,
        no_test_selection: false,
        full_suite: false,
        confirm_survivors: false,
        cargo_features: Vec::new(),
        all_features: false,
    };
    let mut times = Vec::new();
    let mut report: Option<Report> = None;
    for _ in 0..ROUNDS {
        let started = Instant::now();
        match parrot::run(options.clone()) {
            Ok(r) => {
                times.push(started.elapsed());
                report = Some(r);
            }
            Err(e) => {
                println!("run failed: {e:#}");
                break;
            }
        }
    }
    std::env::set_current_dir(original).unwrap();
    if let Some(report) = report {
        let best = times.iter().min().copied().unwrap_or_default();
        println!(
            "files: {}  findings: {}  best: {:.1} ms",
            report.files_scanned,
            report.static_findings.len(),
            best.as_secs_f64() * 1e3
        );
        let by_rule: Vec<String> = report
            .summary
            .by_rule
            .iter()
            .map(|(rule, count)| format!("{rule}={count}"))
            .collect();
        println!("by rule: {}", by_rule.join(", "));
    }
}

fn init_corpus_repo(dir: &TempDir, samples: &[Sample]) -> std::io::Result<()> {
    for sample in samples {
        write_under(dir.path(), &sample.filename, &sample.before)?;
    }
    git(dir.path(), &["init", "-q"])?;
    git(dir.path(), &["config", "user.email", "bench@example.com"])?;
    git(dir.path(), &["config", "user.name", "Bench"])?;
    git(dir.path(), &["add", "-A"])?;
    git(dir.path(), &["commit", "-q", "-m", "corpus"])?;
    for sample in samples {
        write_under(dir.path(), &sample.filename, &sample.after)?;
    }
    Ok(())
}

fn write_under(root: &Path, relative: &Path, contents: &str) -> std::io::Result<()> {
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, contents)
}

fn git(dir: &Path, args: &[&str]) -> std::io::Result<()> {
    let status = Command::new("git").current_dir(dir).args(args).status()?;
    if !status.success() {
        return Err(std::io::Error::other(format!("git {args:?} failed")));
    }
    Ok(())
}

fn bench_mutation() {
    println!("\n== diff-scoped mutation (Rust fixture, cargo test) ==");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/rust_mutation");
    let dir = tempfile::tempdir().expect("tempdir");
    copy_tree(&fixture.join("before"), dir.path()).expect("copy fixture");
    if git(dir.path(), &["init", "-q"]).is_err()
        || git(dir.path(), &["config", "user.email", "bench@example.com"]).is_err()
        || git(dir.path(), &["config", "user.name", "Bench"]).is_err()
        || git(dir.path(), &["add", "-A"]).is_err()
        || git(dir.path(), &["commit", "-q", "-m", "before"]).is_err()
        || copy_tree(&fixture.join("after"), dir.path()).is_err()
    {
        println!("could not prepare fixture repo; skipping");
        return;
    }
    let original = std::env::current_dir().unwrap();
    std::env::set_current_dir(dir.path()).unwrap();
    let options = Options {
        mode: DiffMode::WorkingTree,
        static_only: false,
        max_mutants: Some(8),
        timeout_multiplier: Some(3.0),
        jobs: Some(1),
        quiet: true,
        dry_run: false,
        fail_on: None,
        fail_on_survivors: false,
        baseline: None,
        write_baseline: None,
        config: None,
        no_cache: true,
        no_test_selection: false,
        full_suite: false,
        confirm_survivors: false,
        cargo_features: Vec::new(),
        all_features: false,
    };
    let started = Instant::now();
    let result = parrot::run(options);
    let elapsed = started.elapsed();
    std::env::set_current_dir(original).unwrap();
    match result {
        Ok(report) => {
            let baseline_ms = report
                .mutation
                .iter()
                .map(|m| m.baseline.duration_ms)
                .sum::<u64>();
            let per_mutant: Vec<u64> = report
                .mutation
                .iter()
                .flat_map(|m| &m.results)
                .map(|r| r.duration_ms)
                .collect();
            println!(
                "wall: {:.2} s (baseline {} ms, {} mutants, {} killed, {} survived)",
                elapsed.as_secs_f64(),
                baseline_ms,
                report.summary.mutants,
                report.summary.killed,
                report.summary.survived
            );
            println!("per mutant ms: {per_mutant:?}");
            let avg = per_mutant.iter().sum::<u64>() as f64 / per_mutant.len().max(1) as f64;
            println!(
                "mean per mutant: {avg:.0} ms (scope: {})",
                report
                    .mutation
                    .first()
                    .map(|m| m.scope.join(", "))
                    .unwrap_or_default()
            );
        }
        Err(e) => println!("mutation run failed: {e:#}"),
    }
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}
