//! Deterministic terminal and JSON reporting.

use crate::mutator::{Mutant, Operator};
use crate::rules::{Finding, Severity};
use crate::runner::{MutantResult, MutantStatus, RunOutcome, SurvivorGroup};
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
    Html,
}

impl Format {
    /// Formats that write a document to stdout and keep progress on stderr.
    pub fn is_machine(self) -> bool {
        matches!(self, Format::Json | Format::Sarif | Format::Html)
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
        Format::Html => print_html(report),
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

    let mut survivors: Vec<_> = report
        .mutation
        .iter()
        .flat_map(|run| run.results.iter())
        .filter(|r| r.status == MutantStatus::Survived)
        .collect();
    survivors.sort_by_key(|r| r.survivor_group.map_or(2, |g| g.rank()));
    if !survivors.is_empty() {
        println!("### Surviving mutants");
        println!();
        let groups = group_summary(&survivors);
        if !groups.is_empty() {
            println!("Groups: {groups}.");
            println!();
        }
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
            if let Some(group) = result.survivor_group {
                println!("  - group: {}", group.label());
            }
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

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

const HTML_CSS: &str = "\
:root { color-scheme: light; }
* { box-sizing: border-box; }
body { margin: 0; background: #f6f8fa; color: #1f2328; font: 15px/1.55 ui-sans-serif, system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif; }
main { max-width: 980px; margin: 0 auto; padding: 32px 20px 56px; }
h1 { font-size: 28px; margin: 0 0 4px; }
h2 { font-size: 20px; margin: 36px 0 12px; padding-bottom: 6px; border-bottom: 1px solid #d0d7de; }
h3 { font-size: 15px; margin: 22px 0 8px; color: #57606a; }
code { font: 13px/1.5 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace; }
p.meta, p.empty, p.hint, p.group, p.tests, p.test, footer { color: #57606a; }
.summary { display: grid; grid-template-columns: repeat(auto-fit, minmax(110px, 1fr)); gap: 10px; margin: 18px 0; }
.summary div { background: #fff; border: 1px solid #d0d7de; border-radius: 8px; padding: 10px 12px; display: flex; flex-direction: column; }
.summary strong { font-size: 22px; }
.summary span { font-size: 12px; color: #57606a; text-transform: uppercase; letter-spacing: 0.04em; }
.summary .ok strong { color: #1a7f37; }
.summary .warn strong { color: #9a6700; }
.banner { background: #fff8c5; border: 1px solid #d4a72c; border-radius: 8px; padding: 10px 14px; }
.card { background: #fff; border: 1px solid #d0d7de; border-left: 4px solid #cf222e; border-radius: 8px; padding: 12px 16px; margin: 10px 0; }
.card.warning, .card.survived { border-left-color: #bf8700; }
.card header { display: flex; flex-wrap: wrap; align-items: baseline; gap: 8px; }
.badge { display: inline-block; font-size: 11px; font-weight: 600; text-transform: uppercase; letter-spacing: 0.04em; padding: 1px 7px; border-radius: 999px; background: #ffebe9; color: #cf222e; }
.badge.warning { background: #fff8c5; color: #9a6700; }
.loc { color: #57606a; font-size: 13px; }
.card p { margin: 6px 0; }
pre { background: #0d1117; color: #e6edf3; border-radius: 6px; padding: 10px 12px; overflow-x: auto; margin: 8px 0; }
pre span { display: block; white-space: pre; }
pre .add { color: #7ee787; }
pre .del { color: #ffa198; }
pre .ctx { color: #c9d1d9; }
table { width: 100%; border-collapse: collapse; background: #fff; border: 1px solid #d0d7de; border-radius: 8px; overflow: hidden; font-size: 13px; }
th, td { text-align: left; padding: 7px 10px; border-bottom: 1px solid #d8dee4; vertical-align: top; }
th { background: #f6f8fa; font-size: 12px; color: #57606a; }
tr:last-child td { border-bottom: 0; }
td.survived { color: #9a6700; font-weight: 600; }
td.killed { color: #1a7f37; }
footer { margin-top: 36px; font-size: 12px; }
@media print { body { background: #fff; } .card, .summary div, table { break-inside: avoid; } }
";

fn print_html(report: &Report) {
    print!("{}", render_html(report));
}

/// Render a single-file, self-contained HTML report. It has no scripts and
/// makes no network requests, so it opens offline and prints cleanly.
pub fn render_html(report: &Report) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    let _ = write!(
        out,
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>Parrot test audit</title>\n<style>\n{HTML_CSS}</style>\n</head>\n<body>\n<main>\n"
    );
    let _ = writeln!(out, "<h1>Parrot test audit</h1>");
    let _ = writeln!(
        out,
        "<p class=\"meta\"><code>{}</code> · {} file(s) scanned in {} ms · parrot {}</p>",
        html_escape(&report.mode),
        report.files_scanned,
        report.duration_ms,
        html_escape(&report.version)
    );
    let s = &report.summary;
    let _ = writeln!(out, "<section class=\"summary\">");
    let _ = writeln!(
        out,
        "<div><strong>{}</strong><span>findings</span></div>",
        s.findings
    );
    let _ = writeln!(
        out,
        "<div><strong>{}</strong><span>mutants</span></div>",
        s.mutants
    );
    let _ = writeln!(
        out,
        "<div class=\"ok\"><strong>{}</strong><span>killed</span></div>",
        s.killed
    );
    let _ = writeln!(
        out,
        "<div class=\"warn\"><strong>{}</strong><span>survived</span></div>",
        s.survived
    );
    let _ = writeln!(
        out,
        "<div><strong>{}</strong><span>timed out</span></div>",
        s.timed_out
    );
    let _ = writeln!(
        out,
        "<div><strong>{}</strong><span>skipped</span></div>",
        s.skipped
    );
    let _ = writeln!(out, "</section>");
    if s.baseline_failed {
        let _ = writeln!(
            out,
            "<p class=\"banner\">Baseline test run failed — mutation was skipped.</p>"
        );
    }

    let _ = writeln!(
        out,
        "<h2>Static findings ({})</h2>",
        report.static_findings.len()
    );
    if report.static_findings.is_empty() {
        let _ = writeln!(out, "<p class=\"empty\">No static findings.</p>");
    } else {
        let mut by_file: BTreeMap<&str, Vec<&Finding>> = BTreeMap::new();
        for f in &report.static_findings {
            by_file.entry(f.file.as_str()).or_default().push(f);
        }
        for (file, findings) in by_file {
            let _ = writeln!(out, "<h3><code>{}</code></h3>", html_escape(file));
            for f in findings {
                let sev = f.severity.as_str();
                let _ = writeln!(out, "<article class=\"card {sev}\">");
                let _ = writeln!(
                    out,
                    "<header><span class=\"badge {sev}\">{}</span> <strong>{}</strong> <span class=\"loc\">line {}</span></header>",
                    html_escape(sev),
                    html_escape(&f.rule),
                    f.line
                );
                if !f.test.is_empty() {
                    let _ = writeln!(out, "<p class=\"test\">test: {}</p>", html_escape(&f.test));
                }
                let _ = writeln!(out, "<p>{}</p>", html_escape(&f.message));
                if !f.suggestion.is_empty() {
                    let _ = writeln!(
                        out,
                        "<p class=\"hint\">hint: {}</p>",
                        html_escape(&f.suggestion)
                    );
                }
                if let Some(snippet) = &f.snippet {
                    let _ = writeln!(out, "<pre>{}</pre>", html_escape(snippet));
                }
                let _ = writeln!(out, "</article>");
            }
        }
    }

    let mut survivors: Vec<_> = report
        .mutation
        .iter()
        .flat_map(|run| run.results.iter())
        .filter(|r| r.status == MutantStatus::Survived)
        .collect();
    survivors.sort_by_key(|r| r.survivor_group.map_or(2, |g| g.rank()));
    let _ = writeln!(out, "<h2>Surviving mutants ({})</h2>", survivors.len());
    if survivors.is_empty() {
        let _ = writeln!(out, "<p class=\"empty\">No surviving mutants.</p>");
    } else {
        let groups = group_summary(&survivors);
        if !groups.is_empty() {
            let _ = writeln!(
                out,
                "<p class=\"groups\">groups: {}</p>",
                html_escape(&groups)
            );
        }
        for result in &survivors {
            let m = &result.mutant;
            let _ = writeln!(out, "<article class=\"card survived\">");
            let _ = writeln!(
                out,
                "<header><span class=\"badge warning\">SURVIVED</span> <code>{}</code> <strong>{}:{} in {}()</strong></header>",
                html_escape(m.operator.as_str()),
                html_escape(&m.file),
                m.line,
                html_escape(&m.function)
            );
            let _ = writeln!(out, "<p>{}</p>", html_escape(&m.description));
            if let Some(group) = result.survivor_group {
                let _ = writeln!(
                    out,
                    "<p class=\"group\">group: {}</p>",
                    html_escape(group.label())
                );
            }
            let _ = writeln!(
                out,
                "<p class=\"hint\">hint: {}</p>",
                html_escape(&survivor_hint(m.operator, &result.passing_tests))
            );
            let _ = writeln!(out, "<pre class=\"diff\">");
            for line in m.diff().lines() {
                let class = if line.starts_with('-') {
                    "del"
                } else if line.starts_with('+') {
                    "add"
                } else {
                    "ctx"
                };
                let _ = writeln!(out, "<span class=\"{class}\">{}</span>", html_escape(line));
            }
            let _ = writeln!(out, "</pre>");
            if !result.passing_tests.is_empty() {
                let shown = result.passing_tests.len().min(10);
                let mut tests: Vec<String> = result.passing_tests[..shown]
                    .iter()
                    .map(|t| format!("<code>{}</code>", html_escape(t)))
                    .collect();
                if result.passing_tests.len() > shown {
                    tests.push(format!("and {} more", result.passing_tests.len() - shown));
                }
                let _ = writeln!(out, "<p class=\"tests\">tests: {}</p>", tests.join(", "));
            }
            let _ = writeln!(out, "</article>");
        }
    }

    let all: Vec<_> = report
        .mutation
        .iter()
        .flat_map(|run| run.results.iter())
        .collect();
    if !all.is_empty() {
        let _ = writeln!(out, "<h2>All mutants ({})</h2>", all.len());
        let _ = writeln!(
            out,
            "<table><thead><tr><th>ID</th><th>Status</th><th>Operator</th><th>Location</th><th>Description</th></tr></thead><tbody>"
        );
        for r in all {
            let m = &r.mutant;
            let status = r.status.as_str();
            let _ = writeln!(
                out,
                "<tr><td>{}</td><td class=\"{}\">{}</td><td><code>{}</code></td><td><code>{}:{}</code> in <code>{}</code></td><td>{}</td></tr>",
                html_escape(&m.id),
                status.to_ascii_lowercase(),
                html_escape(status),
                html_escape(m.operator.as_str()),
                html_escape(&m.file),
                m.line,
                html_escape(&m.function),
                html_escape(&m.description)
            );
        }
        let _ = writeln!(out, "</tbody></table>");
    }
    let _ = writeln!(
        out,
        "<footer>Generated by parrot {}. Local-first: no network access, no source upload.</footer>",
        html_escape(&report.version)
    );
    out.push_str("</main>\n</body>\n</html>\n");
    out
}

/// Counts of survivor groups in review order, for example
/// `1 no_coverage · 2 needs_test`. Empty when no survivor has a group.
fn group_summary(survivors: &[&MutantResult]) -> String {
    let mut parts = Vec::new();
    for group in [SurvivorGroup::NoCoverage, SurvivorGroup::NeedsTest] {
        let n = survivors
            .iter()
            .filter(|r| r.survivor_group == Some(group))
            .count();
        if n > 0 {
            parts.push(format!("{n} {}", group.code()));
        }
    }
    parts.join(" · ")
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
            let mut survivors: Vec<_> = run
                .results
                .iter()
                .filter(|r| r.status == MutantStatus::Survived)
                .collect();
            survivors.sort_by_key(|r| r.survivor_group.map_or(2, |g| g.rank()));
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
            let groups = group_summary(&survivors);
            if !groups.is_empty() {
                let _ = writeln!(out, "  {} {groups}", p.label("groups"));
            }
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
                if let Some(group) = result.survivor_group {
                    let _ = writeln!(out, "    {}  {}", p.dim("group"), group.label());
                }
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
    use crate::runner::{BaselineReport, MutantResult, RunnerKind, SurvivorGroup};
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
            survivor_group: None,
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
            survivor_group: Some(SurvivorGroup::NeedsTest),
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
    fn survivors_are_ordered_by_group_and_counted() {
        let mut report = demo_report();
        let mut extra = report.mutation[0].results[1].clone();
        extra.mutant.id = "M003".into();
        extra.survivor_group = Some(SurvivorGroup::NoCoverage);
        report.mutation[0].results.push(extra);
        report.summary.mutants += 1;
        report.summary.survived += 1;
        report.summary.by_rule.clear();

        let text = render_text(&report, false);
        assert!(text.contains("1 no_coverage · 1 needs_test"), "{text}");
        let no_coverage = text
            .find("group  no test calls this function")
            .expect("no_coverage survivor missing");
        let needs_test = text
            .find("group  tests call this function, but none pin")
            .expect("needs_test survivor missing");
        assert!(
            no_coverage < needs_test,
            "no_coverage must be listed before needs_test: {text}"
        );

        let html = render_html(&report);
        assert!(
            html.contains("groups: 1 no_coverage · 1 needs_test"),
            "{html}"
        );
        let html_no_coverage = html
            .find("group: no test calls this function")
            .expect("no_coverage card missing");
        let html_needs_test = html
            .find("group: tests call this function, but none pin")
            .expect("needs_test card missing");
        assert!(html_no_coverage < html_needs_test, "{html}");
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
    fn html_report_is_self_contained_and_escaped() {
        let out = render_html(&demo_report());
        assert!(out.starts_with("<!doctype html>"), "{out}");
        assert!(out.contains("<h1>Parrot test audit</h1>"), "{out}");
        assert!(out.contains("Static findings (2)"), "{out}");
        assert!(out.contains("Surviving mutants (1)"), "{out}");
        assert!(out.contains("SURVIVED"), "{out}");
        assert!(out.contains("tests call this function"), "{out}");
        assert!(out.contains("group: tests call this function"), "{out}");
        assert!(!out.contains("<script"), "{out}");
        // Markup inside findings must be escaped, not injected.
        let mut report = demo_report();
        report.static_findings[0].message = "<b>bold</b> & risky".into();
        let escaped = render_html(&report);
        assert!(
            escaped.contains("&lt;b&gt;bold&lt;/b&gt; &amp; risky"),
            "{escaped}"
        );
        assert!(!escaped.contains("<b>bold</b>"));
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
