//! Deterministic terminal and JSON reporting.

use crate::mutator::{Mutant, Operator};
use crate::rules::{Finding, Severity};
use crate::runner::{MutantStatus, RunOutcome};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::IsTerminal;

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
pub fn survivor_hint(operator: Operator, passing_tests: &[String]) -> String {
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

/// ANSI styling for the default text output. Color is enabled only when
/// stdout is a terminal and NO_COLOR is unset or empty.
struct Paint {
    on: bool,
}

impl Paint {
    fn detect() -> Self {
        let no_color = std::env::var_os("NO_COLOR")
            .map(|v| !v.is_empty())
            .unwrap_or(false);
        Paint {
            on: !no_color && std::io::stdout().is_terminal(),
        }
    }

    fn wrap(&self, code: &str, text: &str) -> String {
        if self.on {
            format!("\x1b[{code}m{text}\x1b[0m")
        } else {
            text.to_string()
        }
    }

    fn bold(&self, text: &str) -> String {
        self.wrap("1", text)
    }

    fn dim(&self, text: &str) -> String {
        self.wrap("2", text)
    }

    fn red(&self, text: &str) -> String {
        self.wrap("1;31", text)
    }

    fn yellow(&self, text: &str) -> String {
        self.wrap("1;33", text)
    }

    fn green(&self, text: &str) -> String {
        self.wrap("1;32", text)
    }

    fn cyan(&self, text: &str) -> String {
        self.wrap("36", text)
    }

    fn label(&self, text: &str) -> String {
        // Fixed-width labels keep the metadata column aligned.
        self.dim(&format!("{text:<9}"))
    }
}

fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("{n} {word}")
    } else {
        format!("{n} {word}s")
    }
}

fn format_duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

fn count_part(p: &Paint, n: usize, text: &str, color: fn(&Paint, &str) -> String) -> String {
    if n == 0 {
        p.dim(text)
    } else {
        color(p, text)
    }
}

fn severity_badge(p: &Paint, severity: Severity) -> String {
    match severity {
        Severity::Error => p.red(&format!("{:<7}", "error")),
        Severity::Warning => p.yellow(&format!("{:<7}", "warning")),
    }
}

fn severity_glyph(p: &Paint, severity: Severity) -> String {
    match severity {
        Severity::Error => p.red("✖"),
        Severity::Warning => p.yellow("▲"),
    }
}

fn paint_diff_line(p: &Paint, line: &str) -> String {
    if line.starts_with("---") || line.starts_with("+++") || line.starts_with("@@") {
        p.dim(line)
    } else if line.starts_with('-') {
        p.red(line)
    } else if line.starts_with('+') {
        p.green(line)
    } else {
        line.to_string()
    }
}

/// Render the default human-readable report. `color` adds ANSI styles; the
/// plain form stays stable for logs, tests, and piped output.
pub fn render_text(report: &Report, color: bool) -> String {
    use std::fmt::Write;

    let p = Paint { on: color };
    let mut out = String::new();

    let _ = writeln!(
        out,
        "{} {} {} {}",
        p.green("parrot"),
        p.bold(&report.version),
        p.dim("·"),
        p.bold(&report.mode)
    );
    let _ = writeln!(out);
    let _ = writeln!(out, "{} {}", p.label("repo"), report.repo);
    let _ = writeln!(
        out,
        "{} {} scanned",
        p.label("files"),
        plural(report.files_scanned, "changed file")
    );
    let _ = writeln!(
        out,
        "{} {}",
        p.label("time"),
        format_duration(report.duration_ms)
    );

    // Static findings, grouped by file.
    let errors = report
        .static_findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warnings = report.static_findings.len() - errors;
    out.push('\n');
    if report.static_findings.is_empty() {
        let _ = writeln!(out, "{}", p.bold("Static findings"));
        let _ = writeln!(out, "  {}", p.green("✓ none — no parroted-test findings"));
    } else {
        let mut counts = Vec::new();
        if errors > 0 {
            counts.push(p.red(&plural(errors, "error")));
        }
        if warnings > 0 {
            counts.push(p.yellow(&plural(warnings, "warning")));
        }
        let _ = writeln!(
            out,
            "{}  {}",
            p.bold("Static findings"),
            p.dim(&format!("· {}", counts.join(" · ")))
        );
        let mut current_file = "";
        for (i, finding) in report.static_findings.iter().enumerate() {
            if finding.file != current_file {
                if i > 0 {
                    out.push('\n');
                }
                current_file = &finding.file;
                let _ = writeln!(out, "  {}", p.bold(&finding.file));
            }
            let mut place = format!("line {}", finding.line);
            if !finding.test.is_empty() {
                let _ = write!(place, " · test: {}", finding.test);
            }
            let _ = writeln!(
                out,
                "    {} {}  {}  {}",
                severity_glyph(&p, finding.severity),
                severity_badge(&p, finding.severity),
                p.cyan(&finding.rule),
                place
            );
            let _ = writeln!(out, "      {}", finding.message);
            if let Some(snippet) = &finding.snippet {
                if !snippet.is_empty() {
                    let _ = writeln!(out, "      {} {snippet}", p.dim("│"));
                }
            }
            let _ = writeln!(out, "      {} {}", p.dim("hint"), finding.suggestion);
        }
    }

    // Mutation results: show the counts and the survivors that need action.
    out.push('\n');
    if report.static_only {
        let _ = writeln!(out, "{}", p.bold("Mutation"));
        let _ = writeln!(out, "  {}", p.dim("skipped (--static-only)"));
    } else if report.dry_run {
        let _ = writeln!(
            out,
            "{}  {}",
            p.bold("Mutation"),
            p.dim(&format!(
                "· {} planned (dry run)",
                plural(report.planned_mutants.len(), "mutant")
            ))
        );
        for m in &report.planned_mutants {
            let _ = writeln!(
                out,
                "  {}  {}  {}:{}  in {}()",
                p.cyan(&m.id),
                p.bold(m.operator.as_str()),
                m.file,
                m.line,
                m.function
            );
            let _ = writeln!(out, "      {}", p.dim(&m.description));
        }
    } else if report.mutation.is_empty() {
        if report.mutants_generated > 0 {
            let _ = writeln!(out, "{}", p.bold("Mutation"));
            let _ = writeln!(out, "  {}", p.dim("not run"));
        } else if report.summary.findings == 0 {
            let _ = writeln!(out, "{}", p.bold("Mutation"));
            let _ = writeln!(
                out,
                "  {}",
                p.dim("no changed production operators to mutate")
            );
        }
    } else {
        for run in &report.mutation {
            let _ = writeln!(
                out,
                "{}  {}",
                p.bold("Mutation"),
                p.dim(&format!("· {}", run.runner.as_str()))
            );
            if !run.baseline.ok {
                let _ = writeln!(
                    out,
                    "  {} {}",
                    p.red("✖ baseline FAILED"),
                    p.dim(&format!(
                        "· {} tests · {}",
                        run.baseline.passed,
                        format_duration(run.baseline.duration_ms)
                    ))
                );
                let _ = writeln!(out, "  {} {}", p.label("command"), run.command);
                if let Some(last) = run.baseline.output_tail.trim().lines().last() {
                    let _ = writeln!(out, "    {}", p.dim(last));
                }
                let _ = writeln!(
                    out,
                    "    {}",
                    p.yellow("mutation aborted: fix the baseline test failure first")
                );
                continue;
            }
            let baseline_info = format!(
                "{} tests · {}",
                run.baseline.passed,
                format_duration(run.baseline.duration_ms)
            );
            let _ = writeln!(
                out,
                "  {} {} · {baseline_info}",
                p.label("baseline"),
                p.green("passed")
            );
            if !run.scope.is_empty() {
                let _ = writeln!(out, "  {} {}", p.label("scope"), run.scope.join(", "));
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
            let counts = [
                count_part(&p, killed, &format!("{killed} killed"), Paint::green),
                count_part(
                    &p,
                    survivors.len(),
                    &format!("{} survived", survivors.len()),
                    Paint::yellow,
                ),
                count_part(
                    &p,
                    timed_out,
                    &format!("{timed_out} timed out"),
                    Paint::yellow,
                ),
                count_part(&p, skipped, &format!("{skipped} skipped"), Paint::dim),
            ];
            let _ = writeln!(
                out,
                "  {} {}  {}",
                p.label("outcome"),
                plural(run.results.len(), "mutant"),
                counts.join(" · ")
            );
            for result in survivors {
                let m = &result.mutant;
                out.push('\n');
                let _ = writeln!(
                    out,
                    "  {} {}  {}  {}:{}  in {}()",
                    p.yellow("✖"),
                    p.yellow("SURVIVED"),
                    p.cyan(m.operator.as_str()),
                    m.file,
                    m.line,
                    m.function
                );
                let _ = writeln!(out, "    {}", m.description);
                let _ = writeln!(
                    out,
                    "    {}  {}",
                    p.dim("hint"),
                    survivor_hint(m.operator, &result.passing_tests)
                );
                for line in m.diff().lines() {
                    let _ = writeln!(out, "    {}", paint_diff_line(&p, line));
                }
                if result.passing_tests.is_empty() {
                    let _ = writeln!(out, "    {}  {}", p.dim("tests"), p.dim("<none reported>"));
                } else {
                    // Hundreds of names bury the survivor itself; keep the
                    // output actionable and point at the full JSON instead.
                    let shown = result.passing_tests.len().min(5);
                    let mut tests = result.passing_tests[..shown].join(", ");
                    if result.passing_tests.len() > shown {
                        tests.push_str(&format!(
                            " … and {} more (see --format json)",
                            result.passing_tests.len() - shown
                        ));
                    }
                    let _ = writeln!(out, "    {}  {tests}", p.dim("tests"));
                }
            }
        }
    }

    // Closing summary.
    out.push('\n');
    let suppressed = report.summary.suppressed_findings + report.summary.suppressed_survivors;
    if suppressed > 0 {
        let _ = writeln!(
            out,
            "{} {} · {} (baseline/inline ignore)",
            p.label("ignored"),
            plural(report.summary.suppressed_findings, "finding"),
            plural(report.summary.suppressed_survivors, "survivor")
        );
    }
    if report.summary.baseline_failed {
        let _ = writeln!(
            out,
            "{} {}",
            p.bold(&format!("{:<9}", "Result")),
            p.red("baseline test run failed — mutation skipped")
        );
    } else if report.summary.findings == 0 && report.summary.survived == 0 {
        let clean = if report.static_only || report.dry_run {
            "clean — no findings"
        } else {
            "clean — no findings, no surviving mutants"
        };
        let _ = writeln!(
            out,
            "{} {}",
            p.bold(&format!("{:<9}", "Result")),
            p.green(clean)
        );
    } else {
        let mut parts = Vec::new();
        if errors > 0 {
            parts.push(p.red(&plural(errors, "error")));
        }
        if warnings > 0 {
            parts.push(p.yellow(&plural(warnings, "warning")));
        }
        if report.summary.survived > 0 {
            parts.push(p.yellow(&plural(report.summary.survived, "surviving mutant")));
        }
        if report.summary.timed_out > 0 {
            parts.push(p.yellow(&format!(
                "{} timed out",
                plural(report.summary.timed_out, "mutant")
            )));
        }
        let _ = writeln!(
            out,
            "{} {}",
            p.bold(&format!("{:<9}", "Result")),
            parts.join(" · ")
        );
    }

    out
}

fn print_text(report: &Report) {
    print!("{}", render_text(report, Paint::detect().on));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::{BaselineReport, MutantResult, RunnerKind};
    use std::path::PathBuf;

    fn demo_report() -> Report {
        let findings = vec![
            Finding {
                rule: "PAR001".into(),
                severity: Severity::Error,
                file: "tests/pricing.test.ts".into(),
                line: 9,
                test: "renders a receipt".into(),
                message: "test calls applyDiscount() but never asserts".into(),
                suggestion: "assert on the returned value".into(),
                snippet: None,
            },
            Finding {
                rule: "PAR004".into(),
                severity: Severity::Warning,
                file: "tests/pricing.test.ts".into(),
                line: 18,
                test: "applies a discount".into(),
                message: "oracle mirrors the implementation of 'applyDiscount'".into(),
                suggestion: "compare against an independent expected value".into(),
                snippet: Some("expect(discount).toBe(price * 0.9);".into()),
            },
        ];
        let killed = MutantResult {
            mutant: Mutant {
                id: "M001".into(),
                file: "src/pricing.ts".into(),
                path: PathBuf::from("src/pricing.ts"),
                line: 12,
                operator: Operator::Boundary,
                function: "isFree".into(),
                description: "boundary: >= becomes >".into(),
                original: ">=".into(),
                replacement: ">".into(),
                start_byte: 0,
                end_byte: 0,
                line_text: "  return price >= 0;".into(),
            },
            status: MutantStatus::Killed,
            duration_ms: 40,
            passing_tests: vec![],
            failing_tests: vec!["tests/pricing.test.ts > free at zero".into()],
            output_tail: String::new(),
            cached: false,
            seq: 0,
        };
        let survived = MutantResult {
            mutant: Mutant {
                id: "M002".into(),
                file: "src/pricing.ts".into(),
                path: PathBuf::from("src/pricing.ts"),
                line: 22,
                operator: Operator::Arith,
                function: "applyDiscount".into(),
                description: "arithmetic: * becomes /".into(),
                original: "*".into(),
                replacement: "/".into(),
                start_byte: 0,
                end_byte: 0,
                line_text: "  return price * discount;".into(),
            },
            status: MutantStatus::Survived,
            duration_ms: 40,
            passing_tests: vec!["tests/pricing.test.ts > keeps the discount bounded".into()],
            failing_tests: vec![],
            output_tail: String::new(),
            cached: false,
            seq: 1,
        };
        Report {
            version: "1.0.0".into(),
            mode: "working tree".into(),
            repo: "/tmp/demo".into(),
            duration_ms: 1250,
            files_scanned: 2,
            static_findings: findings,
            mutation: vec![RunOutcome {
                runner: RunnerKind::Vitest,
                scope: vec!["tests/pricing.test.ts".into()],
                command: "npx vitest run".into(),
                baseline: BaselineReport {
                    ok: true,
                    duration_ms: 640,
                    passed: 12,
                    failing: 0,
                    command: "npx vitest run".into(),
                    output_tail: String::new(),
                },
                results: vec![killed, survived],
            }],
            mutants_generated: 2,
            dry_run: false,
            static_only: false,
            planned_mutants: vec![],
            fail_on: FailOn::Findings,
            summary: Summary {
                findings: 2,
                by_rule: BTreeMap::new(),
                mutants: 2,
                killed: 1,
                survived: 1,
                timed_out: 0,
                skipped: 0,
                baseline_failed: false,
                suppressed_findings: 0,
                suppressed_survivors: 0,
                cached: 0,
            },
        }
    }

    #[test]
    fn plain_text_groups_findings_by_file_and_lists_only_survivors() {
        let out = render_text(&demo_report(), false);
        assert!(
            out.contains("Static findings  · 1 error · 1 warning"),
            "{out}"
        );
        // One file heading for two findings in the same file.
        let headings = out
            .lines()
            .filter(|line| *line == "  tests/pricing.test.ts")
            .count();
        assert_eq!(headings, 1, "{out}");
        assert!(
            out.contains("✖ error    PAR001  line 9 · test: renders a receipt"),
            "{out}"
        );
        assert!(
            out.contains("▲ warning  PAR004  line 18 · test: applies a discount"),
            "{out}"
        );
        assert!(
            out.contains("outcome   2 mutants  1 killed · 1 survived · 0 timed out · 0 skipped"),
            "{out}"
        );
        // Killed mutants stay out of the detail blocks.
        assert!(!out.contains("MUT_BOUNDARY"), "{out}");
        assert!(out.contains("SURVIVED  MUT_ARITH"), "{out}");
        assert!(out.contains("-  return price * discount;"), "{out}");
        assert!(out.contains("+  return price / discount;"), "{out}");
        assert!(
            out.contains("Result    1 error · 1 warning · 1 surviving mutant"),
            "{out}"
        );
        assert!(
            !out.contains('\x1b'),
            "plain output must not contain ANSI codes"
        );
    }

    #[test]
    fn colored_text_matches_plain_text() {
        let report = demo_report();
        let plain = render_text(&report, false);
        let colored = render_text(&report, true);
        assert!(colored.contains("\x1b[1;31m"), "{colored}");
        let stripped = strip_ansi(&colored);
        assert_eq!(stripped, plain);
    }

    #[test]
    fn clean_report_has_a_short_result_line() {
        let mut report = demo_report();
        report.static_findings.clear();
        report.mutation.clear();
        report.summary.findings = 0;
        report.summary.mutants = 0;
        report.summary.killed = 0;
        report.summary.survived = 0;
        report.mutants_generated = 0;
        let out = render_text(&report, false);
        assert!(out.contains("✓ none"), "{out}");
        assert!(
            out.contains("Result    clean — no findings, no surviving mutants"),
            "{out}"
        );
        assert!(
            out.contains("no changed production operators to mutate"),
            "{out}"
        );
    }

    #[test]
    fn output_has_no_color_when_ansi_is_stripped() {
        let report = demo_report();
        assert_eq!(
            strip_ansi(&render_text(&report, true)),
            render_text(&report, false)
        );
    }

    fn strip_ansi(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' && chars.peek() == Some(&'[') {
                chars.next();
                for ch in chars.by_ref() {
                    if ch.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }
}
