//! Deterministic terminal and JSON reporting.

use crate::mutator::Mutant;
use crate::rules::Finding;
use crate::runner::{MutantStatus, RunOutcome};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Text,
    Json,
}

#[derive(Clone, Debug, Serialize)]
pub struct Summary {
    pub findings: usize,
    pub by_rule: BTreeMap<String, usize>,
    pub mutants: usize,
    pub killed: usize,
    pub survived: usize,
    pub timed_out: usize,
    pub skipped: usize,
    pub baseline_failed: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub version: String,
    pub mode: String,
    pub repo: String,
    pub duration_ms: u64,
    pub files_scanned: usize,
    pub static_findings: Vec<Finding>,
    pub mutation: Vec<RunOutcome>,
    pub mutants_generated: usize,
    pub dry_run: bool,
    pub static_only: bool,
    pub planned_mutants: Vec<Mutant>,
    pub summary: Summary,
}

impl Report {
    pub fn exit_code(&self, fail_on_survivors: bool) -> i32 {
        if self.summary.baseline_failed {
            return 3;
        }
        if !self.static_findings.is_empty() {
            return 1;
        }
        if fail_on_survivors && self.summary.survived > 0 {
            return 1;
        }
        0
    }
}

pub fn print(report: &Report, format: Format) {
    match format {
        Format::Json => {
            println!(
                "{}",
                serde_json::to_string_pretty(report).unwrap_or_else(|_| "{}".into())
            );
        }
        Format::Text => print_text(report),
    }
}

fn print_text(report: &Report) {
    println!(
        "parrot {} — diff-scoped test audit ({})",
        report.version, report.mode
    );
    println!(
        "repo: {}  files: {}  time: {}ms",
        report.repo, report.files_scanned, report.duration_ms
    );
    println!();

    if report.static_findings.is_empty() {
        println!("static: no parroted-test findings");
    } else {
        println!("static: {} finding(s)", report.static_findings.len());
        for finding in &report.static_findings {
            println!(
                "  {} {} {}:{}  {}",
                finding.rule,
                finding.severity.as_str(),
                finding.file,
                finding.line,
                finding.test
            );
            println!("    {}", finding.message);
            if let Some(snippet) = &finding.snippet {
                if !snippet.is_empty() {
                    println!("    > {snippet}");
                }
            }
            println!("    fix: {}", finding.suggestion);
        }
    }
    println!();

    if report.static_only {
        println!("mutation: skipped (--static-only)");
    } else if report.dry_run {
        println!(
            "mutation: {} mutant(s) planned (dry run)",
            report.planned_mutants.len()
        );
        for m in &report.planned_mutants {
            println!(
                "  {} {}  {}:{}  {}()",
                m.id,
                m.operator.as_str(),
                m.file,
                m.line,
                m.function
            );
            println!("    {}", m.description);
        }
    } else if report.mutation.is_empty() {
        if report.mutants_generated > 0 {
            println!("mutation: not run");
        } else if report.summary.findings == 0 {
            println!("mutation: no changed production operators to mutate");
        }
    } else {
        for run in &report.mutation {
            println!(
                "mutation [{}]: baseline {} ({} tests, {}ms) — scope {}",
                run.runner.as_str(),
                if run.baseline.ok { "passed" } else { "FAILED" },
                run.baseline.passed,
                run.baseline.duration_ms,
                run.scope.join(", ")
            );
            if !run.baseline.ok {
                println!("  command: {}", run.command);
                if !run.baseline.output_tail.trim().is_empty() {
                    println!(
                        "  {}",
                        run.baseline.output_tail.trim().lines().last().unwrap_or("")
                    );
                }
                println!("  mutation aborted: fix the baseline test failure first");
                continue;
            }
            let survivors: Vec<_> = run
                .results
                .iter()
                .filter(|r| r.status == MutantStatus::Survived)
                .collect();
            let killed = run
                .results
                .iter()
                .filter(|r| r.status == MutantStatus::Killed)
                .count();
            let timed_out = run
                .results
                .iter()
                .filter(|r| r.status == MutantStatus::TimedOut)
                .count();
            let skipped = run
                .results
                .iter()
                .filter(|r| {
                    matches!(
                        r.status,
                        MutantStatus::Skipped | MutantStatus::BaselineFailed
                    )
                })
                .count();
            println!(
                "  {} mutant(s): {} killed, {} survived, {} timed out, {} skipped",
                run.results.len(),
                killed,
                survivors.len(),
                timed_out,
                skipped
            );
            for result in survivors {
                let m = &result.mutant;
                println!();
                println!(
                    "  SURVIVED {}  {}:{}  in {}()",
                    m.operator.as_str(),
                    m.file,
                    m.line,
                    m.function
                );
                println!("    {}", m.description);
                for line in m.diff().lines() {
                    println!("    {line}");
                }
                if result.passing_tests.is_empty() {
                    println!("    passing tests: <none reported>");
                } else {
                    // Hundreds of names bury the survivor itself; keep the
                    // output actionable and point at the full JSON instead.
                    let shown = result.passing_tests.len().min(5);
                    println!(
                        "    passing tests: {}{}",
                        result.passing_tests[..shown].join(", "),
                        if result.passing_tests.len() > shown {
                            format!(
                                " … and {} more (see --format json)",
                                result.passing_tests.len() - shown
                            )
                        } else {
                            String::new()
                        }
                    );
                }
            }
        }
    }
    println!();
    println!(
        "summary: {} finding(s), {} mutant(s) — {} killed, {} survived, {} timed out, {} skipped, {}ms",
        report.summary.findings,
        report.summary.mutants,
        report.summary.killed,
        report.summary.survived,
        report.summary.timed_out,
        report.summary.skipped,
        report.duration_ms
    );
}
