//! Deterministic terminal and JSON reporting.

use crate::mutator::{Mutant, Operator};
use crate::rules::{Finding, Severity};
use crate::runner::{MutantStatus, RunOutcome};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Exit-code policy for a completed run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum FailOn {
    /// Never fail on findings or survivors (baseline failures still exit 3).
    None,
    /// Fail only when a finding has error severity.
    Errors,
    /// Fail when any static finding is present (the default).
    Findings,
    /// Fail on any static finding or surviving mutant.
    Survivors,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Text,
    Json,
    Sarif,
    Github,
    Markdown,
}

impl Format {
    /// Formats that write a document to stdout and keep progress on stderr.
    pub fn is_machine(self) -> bool {
        matches!(self, Format::Json | Format::Sarif)
    }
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
    pub suppressed_findings: usize,
    pub suppressed_survivors: usize,
    pub cached: usize,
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
    pub fail_on: FailOn,
    pub summary: Summary,
}

impl Report {
    pub fn exit_code(&self) -> i32 {
        if self.summary.baseline_failed {
            return 3;
        }
        match self.fail_on {
            FailOn::None => 0,
            FailOn::Errors => {
                if self
                    .static_findings
                    .iter()
                    .any(|f| f.severity == Severity::Error)
                {
                    1
                } else {
                    0
                }
            }
            FailOn::Findings => {
                if self.static_findings.is_empty() {
                    0
                } else {
                    1
                }
            }
            FailOn::Survivors => {
                if !self.static_findings.is_empty() || self.summary.survived > 0 {
                    1
                } else {
                    0
                }
            }
        }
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
        Format::Sarif => print_sarif(report),
        Format::Github => print_github(report),
        Format::Markdown => print_markdown(report),
        Format::Text => print_text(report),
    }
}

/// Stable 64-bit FNV-1a fingerprint, used for SARIF alert deduplication.
fn fingerprint(parts: &[&str]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for byte in part.bytes() {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash ^= 0xff;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn rule_descriptions() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "PAR001",
            "error",
            "Test calls code but never asserts on state or a return value.",
        ),
        (
            "PAR002",
            "warning",
            "Existence-only or truthiness-only assertion; compare against a value.",
        ),
        (
            "PAR003",
            "error",
            "Test mocks the changed production function instead of executing it.",
        ),
        (
            "PAR004",
            "warning",
            "Expected value mirrors the implementation instead of an independent oracle.",
        ),
        (
            "PAR005",
            "warning",
            "Inline snapshot or large output blob accepted without a reviewed fixture.",
        ),
        (
            "PAR006",
            "error",
            "Tautological assertion that compares a value with itself or a constant.",
        ),
        (
            "PAR007",
            "error",
            "Assertion inside try/catch that swallows the failure.",
        ),
        (
            "PAR008",
            "warning",
            "Added skip, focus, or ignore directive on a test.",
        ),
        (
            "PAR009",
            "warning",
            "Test removed or weakened compared with the base revision.",
        ),
        (
            "PAR010",
            "error",
            "Test only exercises mocks; no project code runs under its assertions.",
        ),
        (
            "PAR011",
            "warning",
            "Production function changed in the diff, but no test changed.",
        ),
        (
            "PAR-MUT",
            "warning",
            "Mutant survived: changed behavior is not constrained by the tests.",
        ),
    ]
}

fn print_sarif(report: &Report) {
    let rules: Vec<serde_json::Value> = rule_descriptions()
        .into_iter()
        .map(|(id, level, text)| {
            serde_json::json!({
                "id": id,
                "name": id.replace('-', "_"),
                "shortDescription": { "text": text },
                "defaultConfiguration": { "level": level },
            })
        })
        .collect();

    let mut results: Vec<serde_json::Value> = Vec::new();
    for finding in &report.static_findings {
        let level = match finding.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        let text = format!("{} {}", finding.message, finding.suggestion);
        let mut region = serde_json::json!({ "startLine": finding.line });
        if let Some(snippet) = &finding.snippet {
            if !snippet.is_empty() {
                region["snippet"] = serde_json::json!({ "text": snippet });
            }
        }
        results.push(serde_json::json!({
            "ruleId": finding.rule,
            "level": level,
            "message": { "text": text },
            "locations": [{
                "physicalLocation": {
                    "artifactLocation": { "uri": finding.file },
                    "region": region,
                }
            }],
            "partialFingerprints": {
                "parrotFingerprint": fingerprint(&[&finding.rule, &finding.file, &finding.test, &finding.message])
            }
        }));
    }
    for run in &report.mutation {
        for result in &run.results {
            if result.status != MutantStatus::Survived {
                continue;
            }
            let m = &result.mutant;
            let passing = if result.passing_tests.is_empty() {
                String::new()
            } else {
                format!(" Passing tests: {}", result.passing_tests.join(", "))
            };
            let text = format!(
                "SURVIVED {} in {}(): {}.{} Add an assertion that kills this mutant.",
                m.operator.as_str(),
                m.function,
                m.description,
                passing
            );
            results.push(serde_json::json!({
                "ruleId": "PAR-MUT",
                "level": "warning",
                "message": { "text": text },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": m.file },
                        "region": {
                            "startLine": m.line,
                            "snippet": { "text": m.diff() }
                        }
                    }
                }],
                "partialFingerprints": {
                    "parrotFingerprint": fingerprint(&["PAR-MUT", &m.file, &m.function, m.operator.as_str(), &m.description])
                }
            }));
        }
    }

    let sarif = serde_json::json!({
        "$schema": "https://json.schemastore.org/sarif-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "parrot",
                    "version": report.version,
                    "informationUri": "https://github.com/ghassan-gaidi/parrot",
                    "rules": rules,
                }
            },
            "results": results,
        }]
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&sarif).unwrap_or_else(|_| "{}".into())
    );
}

/// Escape a value for a GitHub Actions workflow command property.
fn gh_prop(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
        .replace(':', "%3A")
        .replace(',', "%2C")
}

/// Escape a value for the message part of a workflow command.
fn gh_data(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn print_github(report: &Report) {
    for finding in &report.static_findings {
        let level = match finding.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        println!(
            "::{level} file={},line={},title={}::{}",
            gh_prop(&finding.file),
            finding.line,
            gh_prop(&format!("{} {}", finding.rule, finding.test)),
            gh_data(&format!("{} {}", finding.message, finding.suggestion))
        );
    }
    for run in &report.mutation {
        for result in &run.results {
            if result.status != MutantStatus::Survived {
                continue;
            }
            let m = &result.mutant;
            println!(
                "::warning file={},line={},title={}::{}",
                gh_prop(&m.file),
                m.line,
                gh_prop(&format!(
                    "SURVIVED {} in {}()",
                    m.operator.as_str(),
                    m.function
                )),
                gh_data(&format!(
                    "{}. Add an assertion that kills this mutant.",
                    m.description
                ))
            );
        }
    }
    println!(
        "::notice title=parrot::{} finding(s), {} mutant(s): {} killed, {} survived",
        report.summary.findings,
        report.summary.mutants,
        report.summary.killed,
        report.summary.survived
    );
}

fn md_cell(value: &str) -> String {
    let flat = value.replace('|', "\\|");
    flat.replace('\r', "").replace('\n', " ")
}

fn print_markdown(report: &Report) {
    println!("## Parrot test audit");
    println!();
    println!(
        "`{}` — {} file(s) scanned in {} ms.",
        report.mode, report.files_scanned, report.duration_ms
    );
    println!();
    println!(
        "**{}** static finding(s) · **{}** mutant(s): {} killed, **{} survived**, {} timed out, {} skipped",
        report.summary.findings,
        report.summary.mutants,
        report.summary.killed,
        report.summary.survived,
        report.summary.timed_out,
        report.summary.skipped
    );
    println!();

    if !report.static_findings.is_empty() {
        println!("### Static findings");
        println!();
        println!("| Rule | Severity | Location | Test | Message |");
        println!("|---|---|---|---|---|");
        for f in &report.static_findings {
            println!(
                "| `{}` | {} | `{}:{}` | {} | {} |",
                f.rule,
                md_cell(f.severity.as_str()),
                md_cell(&f.file),
                f.line,
                md_cell(&f.test),
                md_cell(&f.message)
            );
        }
        println!();
    }

    let survivors: Vec<_> = report
        .mutation
        .iter()
        .flat_map(|run| run.results.iter())
        .filter(|r| r.status == MutantStatus::Survived)
        .collect();
    if !survivors.is_empty() {
        println!("### Surviving mutants");
        println!();
        for result in &survivors {
            let m = &result.mutant;
            println!(
                "- **{}** `{}` — `{}:{}` in `{}()`: {}",
                m.id,
                m.operator.as_str(),
                m.file,
                m.line,
                m.function,
                m.description
            );
            println!(
                "  - hint: {}",
                survivor_hint(m.operator, &result.passing_tests)
            );
            if !result.passing_tests.is_empty() {
                let shown = result.passing_tests.len().min(5);
                println!(
                    "  - passing tests: {}{}",
                    result.passing_tests[..shown]
                        .iter()
                        .map(|t| format!("`{t}`"))
                        .collect::<Vec<_>>()
                        .join(", "),
                    if result.passing_tests.len() > shown {
                        format!(" and {} more", result.passing_tests.len() - shown)
                    } else {
                        String::new()
                    }
                );
            }
            println!();
            println!("```diff");
            println!("{}", m.diff());
            println!("```");
            println!();
        }
    }

    if let Some(run) = report.mutation.iter().find(|r| !r.baseline.ok) {
        println!("### Baseline failed");
        println!();
        println!(
            "The baseline test run failed, so mutation was skipped. Runner: `{}`.",
            run.runner.as_str()
        );
        println!();
    }

    if report.static_findings.is_empty() && survivors.is_empty() && !report.summary.baseline_failed
    {
        println!("No findings.");
    }
}

/// One-line explanation of why a mutant probably survived, based on its
/// operator and the tests that passed while it was applied.
fn survivor_hint(operator: Operator, passing_tests: &[String]) -> String {
    let base = match operator {
        Operator::GuardDelete => "no test exercises the early-return path this guard protects",
        Operator::Boundary => "no test checks values at and around this boundary (try x-1, x, x+1)",
        Operator::CondInvert => "no test exercises both outcomes of this condition",
        Operator::ReturnZero => "no test asserts the value this function returns",
        Operator::Arith => "no test pins the numeric result of this computation",
        Operator::BoolFlip => "no test asserts behavior when this flag has the opposite value",
        Operator::EmptyString => "no test asserts the content of the returned string",
    };
    if passing_tests.len() == 1 {
        format!("{base} (the whole suite passed: {})", passing_tests[0])
    } else {
        base.to_string()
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
                println!(
                    "    hint: {}",
                    survivor_hint(m.operator, &result.passing_tests)
                );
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
        "summary: {} finding(s), {} mutant(s) — {} killed, {} survived, {} timed out, {} skipped, {} cached, {}ms",
        report.summary.findings,
        report.summary.mutants,
        report.summary.killed,
        report.summary.survived,
        report.summary.timed_out,
        report.summary.skipped,
        report.summary.cached,
        report.duration_ms
    );
    let suppressed = report.summary.suppressed_findings + report.summary.suppressed_survivors;
    if suppressed > 0 {
        println!(
            "suppressed by baseline/inline ignore: {} finding(s), {} survivor(s)",
            report.summary.suppressed_findings, report.summary.suppressed_survivors
        );
    }
}
