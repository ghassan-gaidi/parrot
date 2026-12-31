//! Stage 1: the static "parroted test" linter.
//!
//! Rules operate on the language-neutral [`TestFn`] IR plus the changed
//! production functions so the same logic covers TypeScript, Python and Rust.

use crate::ast::{AssertionKind, FunctionSpan, TestFn};
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Finding {
    pub rule: String,
    pub severity: Severity,
    pub file: String,
    pub line: usize,
    pub test: String,
    pub message: String,
    pub suggestion: String,
    pub snippet: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ProductionRef {
    pub path: PathBuf,
    pub span: FunctionSpan,
}

pub struct RuleContext<'a> {
    pub file: &'a Path,
    pub added: &'a [usize],
    pub source_lines: &'a [String],
    pub test: &'a TestFn,
    pub production: &'a [ProductionRef],
    pub snapshot_fixture_exists: bool,
    pub file_is_new: bool,
    /// Extra assertion-helper patterns from `.parrot.toml`.
    pub assertion_helpers: &'a [String],
}

pub fn evaluate(ctx: &RuleContext<'_>) -> Vec<Finding> {
    let mut out = Vec::new();
    par001(ctx, &mut out);
    par002(ctx, &mut out);
    let before_par003 = out.len();
    par003(ctx, &mut out);
    let par003_fired = out.len() > before_par003;
    par004(ctx, &mut out);
    par005(ctx, &mut out);
    par006(ctx, &mut out);
    par007(ctx, &mut out);
    par008(ctx, &mut out);
    // PAR010 would repeat a PAR003 finding for the same test.
    if !par003_fired {
        par010(ctx, &mut out);
    }
    out
}

fn finding(
    ctx: &RuleContext<'_>,
    rule: &str,
    severity: Severity,
    line: usize,
    message: String,
    suggestion: String,
) -> Finding {
    Finding {
        rule: rule.into(),
        severity,
        file: ctx.file.to_string_lossy().replace('\\', "/"),
        line,
        test: ctx.test.name.clone(),
        message,
        suggestion,
        snippet: ctx
            .source_lines
            .get(line.saturating_sub(1))
            .map(|s| s.trim().to_string()),
    }
}

fn par001(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    let has_calls = !t.calls.is_empty();
    let only_error_theater = !t.assertions.is_empty()
        && t.assertions
            .iter()
            .all(|a| matches!(a.kind, AssertionKind::NoThrow | AssertionKind::Raises));
    if t.assertions.is_empty() && has_calls && !t.calls_assertion_helper(ctx.assertion_helpers) {
        if macro_smoke_test(ctx) {
            // Rust macro tests that only invoke macros (for example `log!`)
            // act as compile/smoke checks. They match the rule but are low
            // value, so report them as a warning with a tuning hint.
            out.push(finding(
                ctx,
                "PAR001",
                Severity::Warning,
                t.start_line,
                format!(
                    "macro smoke test '{}' calls code but never asserts on state or a return value",
                    t.name
                ),
                "assert a concrete result, or add the test name to ignore_tests in .parrot.toml if it is a compile-only smoke test".into(),
            ));
        } else {
            out.push(finding(
                ctx,
                "PAR001",
                Severity::Error,
                t.start_line,
                format!(
                    "test '{}' exercises code but never asserts on state or a return value",
                    t.name
                ),
                "assert a concrete return value or resulting state".into(),
            ));
        }
    } else if only_error_theater {
        out.push(finding(
            ctx,
            "PAR001",
            Severity::Error,
            t.start_line,
            format!(
                "test '{}' only checks that something throws/does not throw, never the resulting state",
                t.name
            ),
            "assert the error type/message and the state left behind".into(),
        ));
    }
}

fn par002(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    if t.assertions.is_empty() || t.has_strong_assertion() {
        return;
    }
    // Snapshots pin output (weak content-wise but not existence-only).
    if t.assertions
        .iter()
        .any(|a| a.kind == AssertionKind::Snapshot)
    {
        return;
    }
    let weak: Vec<&str> = t
        .assertions
        .iter()
        .filter(|a| a.kind.is_weak() && a.kind != AssertionKind::NoThrow)
        .map(|a| a.matcher.as_str())
        .collect();
    if weak.is_empty() {
        return;
    }
    let line = t
        .assertions
        .iter()
        .find(|a| a.kind.is_weak())
        .map(|a| a.line)
        .unwrap_or(t.start_line);
    out.push(finding(
        ctx,
        "PAR002",
        Severity::Warning,
        line,
        format!(
            "test '{}' only asserts existence/truthiness ({}), not a value",
            t.name,
            weak.join(", ")
        ),
        "compare against an independent expected value".into(),
    ));
}

fn par003(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    if t.mocks.is_empty() {
        return;
    }
    for prod in ctx.production {
        let short = prod.span.short_name();
        let mocked_directly = t.mocks_named(short);
        let module_mocked = t.mocks.iter().any(|m| {
            m.kind == crate::ast::MockKind::Module
                && (m.target.contains(short)
                    || prod
                        .path
                        .file_stem()
                        .map(|stem| m.target.contains(&*stem.to_string_lossy()))
                        .unwrap_or(false))
        });
        if !(mocked_directly || module_mocked) {
            continue;
        }
        if !t.calls_named(short) {
            continue;
        }
        let mock = t
            .mocks
            .iter()
            .find(|m| m.target == short || m.target.contains(short))
            .or_else(|| t.mocks.first());
        let line = mock.map(|m| m.line).unwrap_or(t.start_line);
        out.push(finding(
            ctx,
            "PAR003",
            Severity::Error,
            line,
            format!(
                "test '{}' mocks '{}' — the production function changed in this diff — before asserting on it",
                t.name, short
            ),
            "run the real implementation and assert its observable output/state".into(),
        ));
    }
}

fn par004(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    for assertion in &t.assertions {
        if assertion.kind != AssertionKind::Equality {
            continue;
        }
        let (Some(expected), Some(_)) = (&assertion.expected, &assertion.expected_raw) else {
            continue;
        };
        for prod in ctx.production {
            let short = prod.span.short_name();
            if !t.calls_named(short) {
                continue;
            }
            let raw_match = assertion
                .expected_raw
                .as_ref()
                .map(|raw| {
                    prod.span
                        .raw_returns
                        .iter()
                        .any(|r| crate::ast::mirrors(&crate::ast::flatten(raw), r))
                        || prod.span.returns.iter().any(|r| {
                            crate::ast::mirrors(&crate::ast::flatten(raw), &crate::ast::flatten(r))
                        })
                })
                .unwrap_or(false);
            let normalized_match = prod
                .span
                .returns
                .iter()
                .any(|r| crate::ast::mirrors(expected, r));
            if raw_match || normalized_match {
                out.push(finding(
                    ctx,
                    "PAR004",
                    Severity::Warning,
                    assertion.line,
                    format!(
                        "oracle in test '{}' mirrors the implementation of '{}' instead of an independent expectation",
                        t.name, short
                    ),
                    "derive the expected value from a specification, example, or literal — not the production expression".into(),
                ));
                break;
            }
        }
    }
}

fn par005(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    for line in &t.snapshot_lines {
        if !ctx.added.contains(line) {
            continue;
        }
        if ctx.snapshot_fixture_exists && !ctx.file_is_new {
            continue;
        }
        out.push(finding(
            ctx,
            "PAR005",
            Severity::Warning,
            *line,
            format!(
                "test '{}' adds an inline snapshot/output blob with no prior reference fixture",
                t.name
            ),
            "commit a reviewed fixture or assert a specific value instead of accepting generated output".into(),
        ));
    }
    // Large hardcoded multi-line blobs compared for equality.
    for assertion in &t.assertions {
        if assertion.kind != AssertionKind::Equality {
            continue;
        }
        let Some(raw) = &assertion.expected_raw else {
            continue;
        };
        let quoted = raw.contains('"') || raw.contains('\'') || raw.contains('`');
        if quoted && raw.len() > 120 && raw.matches("\\n").count() >= 2 {
            if ctx.snapshot_fixture_exists && !ctx.file_is_new {
                continue;
            }
            out.push(finding(
                ctx,
                "PAR005",
                Severity::Warning,
                assertion.line,
                format!(
                    "test '{}' locks in a large hardcoded output blob without a reference fixture",
                    t.name
                ),
                "store the expected output as a reviewed fixture file".into(),
            ));
        }
    }
}

fn par006(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    for line in &t.tautology_lines {
        out.push(finding(
            ctx,
            "PAR006",
            Severity::Error,
            *line,
            format!(
                "test '{}' has a tautological assertion that can never fail",
                t.name
            ),
            "compare the code's result against an independent expected value, not the same value or a constant".into(),
        ));
    }
}

fn par007(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    for line in &t.swallowed_assertion_lines {
        out.push(finding(
            ctx,
            "PAR007",
            Severity::Error,
            *line,
            format!(
                "test '{}' puts an assertion inside try/catch that swallows the failure",
                t.name
            ),
            "let the assertion failure fail the test; assert the error explicitly instead of catching everything".into(),
        ));
    }
}

fn par008(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    for (line, directive) in &t.skip_directives {
        if !(ctx.file_is_new || ctx.added.contains(line)) {
            continue;
        }
        let lower = directive.to_ascii_lowercase();
        let what = if lower.split('.').any(|seg| seg.trim() == "only") || lower == "only" {
            "focused (.only)".to_string()
        } else {
            format!("skipped or disabled ({})", directive.trim())
        };
        out.push(finding(
            ctx,
            "PAR008",
            Severity::Warning,
            *line,
            format!("test '{}' is {} in this diff", t.name, what),
            "remove the skip/focus directive, or link an issue that explains why the test is disabled".into(),
        ));
    }
}

/// A new test in a changed test file, used to recognize a test that was moved
/// to another file, with or without a rename.
#[derive(Clone, Debug)]
pub struct NewTestCandidate {
    pub file: String,
    pub name: String,
    pub test: TestFn,
    pub body: Vec<String>,
    pub snippet: Option<String>,
}

/// Normalized body lines of a test, without its declaration line.
pub(crate) fn test_body_lines(start_line: usize, end_line: usize, lines: &[String]) -> Vec<String> {
    if lines.is_empty() || end_line <= start_line {
        return Vec::new();
    }
    let end = end_line.min(lines.len());
    lines
        .iter()
        .skip(start_line)
        .take(end.saturating_sub(start_line))
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| !l.is_empty())
        .collect()
}

fn body_is_substantial(body: &[String]) -> bool {
    body.iter()
        .filter(|l| l.chars().any(|c| c.is_alphanumeric()))
        .count()
        >= 2
}

/// Number of old body lines present in the new body, and whether any shared
/// line is a code line (not just a closing brace).
fn body_overlap(old_body: &[String], body: &[String]) -> (usize, bool) {
    let matched = old_body
        .iter()
        .filter(|l| body.iter().any(|b| b == *l))
        .count();
    let shared_code = old_body
        .iter()
        .any(|l| l.chars().any(|c| c.is_alphanumeric()) && body.iter().any(|b| b == l));
    (matched, shared_code)
}

fn body_covered(old_body: &[String], bodies: &[&[String]]) -> bool {
    if old_body.is_empty() {
        return false;
    }
    let matched = old_body
        .iter()
        .filter(|l| bodies.iter().any(|b| b.iter().any(|x| x == *l)))
        .count();
    matched * 5 >= old_body.len() * 4
}

fn assertion_raw(a: &crate::ast::Assertion) -> Option<String> {
    a.expected_raw.clone().or_else(|| a.expected.clone())
}

fn assertion_similar(oa: &crate::ast::Assertion, na: &crate::ast::Assertion) -> bool {
    if oa.kind != na.kind || oa.matcher != na.matcher {
        return false;
    }
    match (assertion_raw(oa), assertion_raw(na)) {
        (Some(a), Some(b)) => expr_similar(&crate::ast::flatten(&a), &crate::ast::flatten(&b)),
        _ => false,
    }
}

fn assertion_survives_in(oa: &crate::ast::Assertion, new: &TestFn) -> bool {
    let Some(raw) = assertion_raw(oa) else {
        return false;
    };
    let expr = crate::ast::flatten(&raw);
    if expr.is_empty() {
        return false;
    }
    new.assertions.iter().any(|na| {
        assertion_similar(oa, na)
            || assertion_raw(na)
                .map(|b| contains_expr(&crate::ast::flatten(&b), &expr))
                .unwrap_or(false)
    })
}

fn assertions_survive_across(old: &TestFn, tests: &[&TestFn]) -> bool {
    !old.assertions.is_empty()
        && old
            .assertions
            .iter()
            .all(|oa| tests.iter().any(|t| assertion_survives_in(oa, t)))
}

fn par009_weakened_finding(
    file: &str,
    old_name: &str,
    test_name: &str,
    line: usize,
    old_count: usize,
    new_count: usize,
    snippet: Option<String>,
) -> Finding {
    let subject = if old_name == test_name {
        format!("test '{old_name}'")
    } else {
        format!("test '{test_name}' (formerly '{old_name}')")
    };
    Finding {
        rule: "PAR009".into(),
        severity: Severity::Warning,
        file: file.to_string(),
        line,
        test: test_name.to_string(),
        message: format!("{subject} has fewer assertions than before ({old_count} -> {new_count})"),
        suggestion: "keep the removed assertion, or add an equally strong replacement".into(),
        snippet,
    }
}

/// Compare the tests in a changed test file against the base revision and report
/// removed tests and tests with fewer assertions than before.
pub fn par009_deleted_or_weakened(
    file: &Path,
    old_tests: &[TestFn],
    new_tests: &[TestFn],
    moved_tests: &std::collections::HashSet<String>,
    old_source_lines: &[String],
    source_lines: &[String],
) -> Vec<Finding> {
    par009_deleted_or_weakened_with_moves(
        file,
        old_tests,
        new_tests,
        moved_tests,
        old_source_lines,
        source_lines,
        &[],
    )
}

/// Like `par009_deleted_or_weakened`, also recognizing a removed test that was
/// moved to another changed test file, with or without a rename. A moved test
/// that lost assertions is reported where it now lives. `other_new_tests`
/// holds tests with new names (or in new files) from the other changed files.
pub fn par009_deleted_or_weakened_with_moves(
    file: &Path,
    old_tests: &[TestFn],
    new_tests: &[TestFn],
    moved_tests: &std::collections::HashSet<String>,
    old_source_lines: &[String],
    source_lines: &[String],
    other_new_tests: &[NewTestCandidate],
) -> Vec<Finding> {
    let file_str = file.to_string_lossy().replace('\\', "/");
    let mut out = Vec::new();
    // Dynamic test names ("<anonymous at line:col>") cannot be matched across
    // revisions; skip them instead of reporting phantom removals.
    let old_tests: Vec<&TestFn> = old_tests
        .iter()
        .filter(|t| !t.name.starts_with("<anonymous"))
        .collect();
    let old_by_name: std::collections::HashMap<&str, &TestFn> =
        old_tests.iter().map(|t| (t.name.as_str(), *t)).collect();
    // Names of tests that pair with a new test by exact name. Such a new test
    // is not a rename target for a removed test, even when the bodies match.
    let old_names: std::collections::HashSet<&str> =
        old_tests.iter().map(|t| t.name.as_str()).collect();
    let new_bodies: Vec<Vec<String>> = new_tests
        .iter()
        .map(|t| test_body_lines(t.start_line, t.end_line, source_lines))
        .collect();
    for old in old_tests {
        let old_body = test_body_lines(old.start_line, old.end_line, old_source_lines);
        let old_body_is_substantial = body_is_substantial(&old_body);

        if let Some(new) = new_tests.iter().find(|t| t.name == old.name) {
            // Two assertions merged into one (for example `t.true(a)` and
            // `t.true(b)` becoming `t.true(a && b)`) are not weaker.
            if old.assertions.len() > new.assertions.len() && !assertions_merged(old, new) {
                let target_body = test_body_lines(new.start_line, new.end_line, source_lines);
                let missing: Vec<&String> = old_body
                    .iter()
                    .filter(|l| !target_body.contains(l))
                    .collect();
                let mut other_bodies: Vec<&[String]> = Vec::new();
                let mut other_tests: Vec<&TestFn> = vec![new];
                for (n, body) in new_tests.iter().zip(&new_bodies) {
                    // Only a related test is a plausible split-off part; an
                    // unrelated test may repeat the same assertion by chance.
                    if n.name != new.name
                        && !old_names.contains(n.name.as_str())
                        && name_similarity(&old.name, &n.name) > 0.0
                    {
                        other_bodies.push(body.as_slice());
                        other_tests.push(n);
                    }
                }
                for c in other_new_tests {
                    if c.name != new.name && name_similarity(&old.name, &c.name) > 0.0 {
                        other_bodies.push(c.body.as_slice());
                        other_tests.push(&c.test);
                    }
                }
                // A test split into the old name plus a new test keeps the
                // missing old assertions there, not gone.
                let split_by_body = old_body_is_substantial
                    && !missing.is_empty()
                    && missing
                        .iter()
                        .all(|l| other_bodies.iter().any(|b| b.iter().any(|x| x == *l)));
                let split_by_assertions =
                    old.assertions.len() >= 2 && assertions_survive_across(old, &other_tests);
                if !split_by_body && !split_by_assertions {
                    out.push(par009_weakened_finding(
                        &file_str,
                        &old.name,
                        &new.name,
                        new.start_line,
                        old.assertions.len(),
                        new.assertions.len(),
                        source_lines
                            .get(new.start_line.saturating_sub(1))
                            .map(|s| s.trim().to_string()),
                    ));
                }
            }
            continue;
        }

        // The old name is gone from this file. First check for a test split
        // across several new tests, or an old test merged into an existing
        // test that grew to absorb it.
        let old_code_lines: Vec<String> = old_body
            .iter()
            .filter(|l| l.chars().any(|c| c.is_alphanumeric()))
            .cloned()
            .collect();
        let mut split_bodies: Vec<&[String]> = Vec::new();
        let mut split_tests: Vec<&TestFn> = Vec::new();
        let mut all_candidate_tests: Vec<&TestFn> = Vec::new();
        let mut contributors = 0usize;
        for (n, body) in new_tests.iter().zip(&new_bodies) {
            if old_names.contains(n.name.as_str()) {
                continue;
            }
            all_candidate_tests.push(n);
            // Only a related test is a plausible split-off or merged part.
            if name_similarity(&old.name, &n.name) <= 0.0 {
                continue;
            }
            if old_code_lines.iter().any(|l| body.contains(l)) {
                contributors += 1;
            }
            split_bodies.push(body.as_slice());
            split_tests.push(n);
        }
        for c in other_new_tests {
            all_candidate_tests.push(&c.test);
            if name_similarity(&old.name, &c.name) <= 0.0 {
                continue;
            }
            if old_code_lines.iter().any(|l| c.body.contains(l)) {
                contributors += 1;
            }
            split_bodies.push(c.body.as_slice());
            split_tests.push(&c.test);
        }
        let split_by_body =
            old_body_is_substantial && contributors >= 2 && body_covered(&old_body, &split_bodies);
        let split_by_assertions =
            old.assertions.len() >= 2 && assertions_survive_across(old, &split_tests);
        let merged_assertions = old.assertions.len() >= 2
            && all_candidate_tests
                .iter()
                .any(|t| assertions_merged(old, t));

        let mut grown_tests: Vec<&TestFn> = Vec::new();
        let mut merged_body = false;
        for (n, body) in new_tests.iter().zip(&new_bodies) {
            let Some(cp) = old_by_name.get(n.name.as_str()).copied() else {
                continue;
            };
            let cp_body = test_body_lines(cp.start_line, cp.end_line, old_source_lines);
            if body.len() > cp_body.len() || n.assertions.len() > cp.assertions.len() {
                grown_tests.push(n);
                // A one-assertion old test has a small body, so it counts as
                // merged only when the grown test now holds more assertions.
                if body_covered(&old_body, &[body.as_slice()])
                    && (old_body_is_substantial || n.assertions.len() > old.assertions.len())
                {
                    merged_body = true;
                }
            }
        }
        let merged_into_grown = merged_body
            || (old.assertions.len() >= 2 && assertions_survive_across(old, &grown_tests));

        if split_by_body || split_by_assertions || merged_assertions || merged_into_grown {
            continue;
        }

        // A similar name in the same file, or a matching body under a new
        // name, counts as a rename. Pick the best target so a rename that
        // also lost assertions is reported as weakened, not removed.
        let mut same_target: Option<(bool, usize, usize, usize)> = None;
        for (i, n) in new_tests.iter().enumerate() {
            if old_names.contains(n.name.as_str()) {
                continue;
            }
            let sim = name_similarity(&old.name, &n.name);
            let by_name = sim >= 0.6 || (sim > 0.0 && n.start_line.abs_diff(old.start_line) <= 1);
            let (matched, _) = body_overlap(&old_body, &new_bodies[i]);
            // A one-assertion old test can still be merged into a larger new
            // test; its short body must not match an unchanged new test.
            let grew =
                new_bodies[i].len() > old_body.len() || n.assertions.len() > old.assertions.len();
            let by_body = (old_body_is_substantial || grew) && matched * 5 >= old_body.len() * 4;
            if !by_name && !by_body {
                continue;
            }
            let key = (by_name, matched, (sim * 1000.0) as usize);
            if same_target
                .map(|best| key > (best.0, best.1, best.2))
                .unwrap_or(true)
            {
                same_target = Some((key.0, key.1, key.2, i));
            }
        }

        let mut cross_target: Option<(bool, usize, usize, usize)> = None;
        for (i, c) in other_new_tests.iter().enumerate() {
            let sim = name_similarity(&old.name, &c.name);
            let (matched, shared_code) = body_overlap(&old_body, &c.body);
            let exact = c.name == old.name;
            let by_name = sim >= 0.6;
            let full_body = !old_body.is_empty()
                && matched * 5 >= old_body.len() * 4
                && (old_body_is_substantial || matched == old_body.len());
            let partial_body = old_body_is_substantial
                && matched * 2 >= old_body.len()
                && shared_code
                && old.assertions.len() > c.test.assertions.len();
            if !(exact || by_name || full_body || partial_body) {
                continue;
            }
            let key = (exact, matched, (sim * 1000.0) as usize);
            if cross_target
                .map(|best| key > (best.0, best.1, best.2))
                .unwrap_or(true)
            {
                cross_target = Some((key.0, key.1, key.2, i));
            }
        }

        let target = if let Some((_, _, _, i)) = same_target {
            let n = &new_tests[i];
            Some((
                file_str.clone(),
                n.name.clone(),
                n.start_line,
                n,
                source_lines
                    .get(n.start_line.saturating_sub(1))
                    .map(|s| s.trim().to_string()),
            ))
        } else if let Some((_, _, _, i)) = cross_target {
            let c = &other_new_tests[i];
            Some((
                c.file.clone(),
                c.name.clone(),
                c.test.start_line,
                &c.test,
                c.snippet.clone(),
            ))
        } else {
            None
        };

        if let Some((target_file, target_name, target_line, target_test, target_snippet)) = target {
            if old.assertions.len() > target_test.assertions.len()
                && !assertions_merged(old, target_test)
            {
                out.push(par009_weakened_finding(
                    &target_file,
                    &old.name,
                    &target_name,
                    target_line,
                    old.assertions.len(),
                    target_test.assertions.len(),
                    target_snippet,
                ));
            }
            continue;
        }

        // A test that now exists in another changed test file was moved (for
        // example a file split), not removed.
        if moved_tests.contains(&old.name) {
            continue;
        }
        // The test no longer exists, so point at the line it had in the base
        // revision and quote that line.
        out.push(Finding {
            rule: "PAR009".into(),
            severity: Severity::Warning,
            file: file_str.clone(),
            line: old.start_line,
            test: old.name.clone(),
            message: format!("test '{}' was removed in this diff", old.name),
            suggestion: "restore the test, or explain the removal in the pull request".into(),
            snippet: old_source_lines
                .get(old.start_line.saturating_sub(1))
                .map(|s| s.trim().to_string()),
        });
    }
    out
}

fn par010(ctx: &RuleContext<'_>, out: &mut Vec<Finding>) {
    let t = ctx.test;
    if t.mocks.is_empty() || t.assertions.is_empty() || t.calls.is_empty() {
        return;
    }
    if !t.calls.iter().all(|c| t.mocks_named(&c.name)) {
        return;
    }
    let line = t.mocks.iter().map(|m| m.line).min().unwrap_or(t.start_line);
    out.push(finding(
        ctx,
        "PAR010",
        Severity::Error,
        line,
        format!(
            "test '{}' only exercises mocks; no project code runs under its assertions",
            t.name
        ),
        "call the real implementation and assert its observable output or state".into(),
    ));
}

/// Are two flattened expressions almost the same text? Used to pair an
/// assertion whose argument was edited (for example a timeout value) so it does
/// not count as a removed assertion.
fn expr_similar(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let prefix = ac.iter().zip(&bc).take_while(|(x, y)| x == y).count();
    let suffix = ac
        .iter()
        .rev()
        .zip(bc.iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let shorter = ac.len().min(bc.len());
    let covered = (prefix + suffix).min(shorter);
    covered * 5 >= ac.len().max(bc.len()) * 4
}

/// Is a test body a macro smoke test? That is the case when it has no
/// assertions and every statement either binds a value, loops, or invokes a
/// macro (for example `log!(...)` and `all_log_macros!(...)` in Rust). Those
/// tests check that code compiles or runs, not a result.
fn macro_smoke_test(ctx: &RuleContext<'_>) -> bool {
    let t = ctx.test;
    if t.start_line >= t.end_line {
        return false;
    }
    let end = t.end_line.saturating_sub(1).min(ctx.source_lines.len());
    let mut saw_macro = false;
    let mut balance = 0i32;
    let mut in_use = false;
    for line in &ctx.source_lines[t.start_line..end] {
        let code = line.split("//").next().unwrap_or("").trim();
        if code.is_empty() || code == "{" || code == "}" {
            continue;
        }
        if in_use {
            if code.ends_with(';') {
                in_use = false;
            }
            continue;
        }
        let delta = code.matches('(').count() as i32 - code.matches(')').count() as i32;
        if balance > 0 {
            balance = (balance + delta).max(0);
            continue;
        }
        if code.starts_with("use ") {
            in_use = !code.ends_with(';');
            continue;
        }
        if code.starts_with("let ") || code.starts_with("for ") || code == "};" {
            // `let x = log_enabled!(...);` still calls a macro.
            if code.contains('!') {
                saw_macro = true;
            }
            balance = delta.max(0);
            continue;
        }
        let head = code
            .split(|c: char| c == '(' || c == '!' || c.is_whitespace())
            .next()
            .unwrap_or("");
        if !head.is_empty() && code.starts_with(&format!("{head}!")) {
            saw_macro = true;
            balance = delta.max(0);
            continue;
        }
        return false;
    }
    saw_macro && balance == 0
}

/// Are the old assertions still present, merged into fewer new assertion
/// expressions? Old and new assertions with the same kind and matcher are
/// paired in order (an argument may change, as in a timeout value). Every
/// remaining old assertion must have a recorded expression that appears inside
/// one new assertion's expression (for example `a` and `b` inside `a && b`).
fn assertions_merged(old: &TestFn, new: &TestFn) -> bool {
    let raw = |a: &crate::ast::Assertion| a.expected_raw.clone().or_else(|| a.expected.clone());
    let new_exprs: Vec<String> = new
        .assertions
        .iter()
        .filter_map(raw)
        .map(|s| crate::ast::flatten(&s))
        .filter(|s| !s.is_empty())
        .collect();
    let mut used = vec![false; new.assertions.len()];
    let mut unpaired_old = Vec::new();
    for oa in &old.assertions {
        let pair = new.assertions.iter().enumerate().position(|(i, na)| {
            if used[i] || na.kind != oa.kind || na.matcher != oa.matcher {
                return false;
            }
            match (raw(oa), raw(na)) {
                (Some(a), Some(b)) => {
                    expr_similar(&crate::ast::flatten(&a), &crate::ast::flatten(&b))
                }
                _ => false,
            }
        });
        match pair {
            Some(i) => used[i] = true,
            None => unpaired_old.push(oa),
        }
    }
    if unpaired_old.is_empty() {
        return true;
    }
    if new_exprs.is_empty() {
        return false;
    }
    unpaired_old.iter().all(|a| {
        let Some(expr) = raw(a) else {
            return false;
        };
        let expr = crate::ast::flatten(&expr);
        !expr.is_empty() && new_exprs.iter().any(|ne| contains_expr(ne, &expr))
    })
}

/// Does `haystack` contain `needle` as a whole expression, not as part of a
/// longer identifier (so `a` matches `a&&b` but not `abc`)?
fn contains_expr(haystack: &str, needle: &str) -> bool {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_' || c == '.' || c == ':';
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let at = start + pos;
        let before = haystack[..at].chars().next_back();
        let after = haystack[at + needle.len()..].chars().next();
        let before_ok = before.map(|c| !is_ident(c)).unwrap_or(true);
        let after_ok = after.map(|c| !is_ident(c)).unwrap_or(true);
        if before_ok && after_ok {
            return true;
        }
        start = at + 1;
        if start >= haystack.len() {
            break;
        }
    }
    false
}

/// Reduce a word to a rough stem so rewritten word forms still match
/// (`token`/`tokens`, `reject`/`rejects`/`rejected`, `expire`/`expires`).
fn stem_word(word: &str) -> String {
    let strip = |suffix: &str| -> &str { &word[..word.len() - suffix.len()] };
    let mut base = if word.len() > 4 && word.ends_with("ies") {
        return format!("{}y", strip("ies"));
    } else if word.len() > 5 && word.ends_with("ing") {
        strip("ing")
    } else if word.len() > 4 && word.ends_with("ed") {
        strip("ed")
    } else if word.len() > 4 && word.ends_with("es") {
        strip("es")
    } else if word.len() > 3 && word.ends_with('s') && !word.ends_with("ss") {
        strip("s")
    } else {
        word
    };
    // Collapse a doubled final consonant ("runn" -> "run").
    let bytes = base.as_bytes();
    if bytes.len() >= 2 && bytes[bytes.len() - 1] == bytes[bytes.len() - 2] {
        base = &base[..base.len() - 1];
    }
    // Drop a silent trailing `e` ("case"/"cases" -> "cas").
    if base.len() > 3 && base.ends_with('e') {
        base = &base[..base.len() - 1];
    }
    base.to_string()
}

/// Token overlap between two test names, ignoring filler words. Renamed tests
/// often reword one half of the name, so a name also counts as similar when
/// most words of the shorter name are shared (at least two).
fn name_similarity(a: &str, b: &str) -> f64 {
    fn tokens(s: &str) -> std::collections::BTreeSet<String> {
        // Ignore describe/suite prefixes: only the test's own name identifies it.
        let s = s.rsplit(" > ").next().unwrap_or(s);
        s.to_ascii_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 2)
            .filter(|w| {
                !matches!(
                    *w,
                    "the"
                        | "and"
                        | "for"
                        | "with"
                        | "from"
                        | "that"
                        | "this"
                        | "are"
                        | "not"
                        | "does"
                        | "test"
                        | "tests"
                )
            })
            .map(stem_word)
            .collect()
    }
    let ta = tokens(a);
    let tb = tokens(b);
    if ta.is_empty() || tb.is_empty() {
        return 0.0;
    }
    let inter = ta.intersection(&tb).count();
    let union = ta.union(&tb).count() as f64;
    let jaccard = inter as f64 / union;
    let shorter = ta.len().min(tb.len()) as f64;
    let containment = inter as f64 / shorter;
    if inter >= 2 && containment >= 0.6 {
        jaccard.max(containment)
    } else {
        jaccard
    }
}

/// Check for an inline `parrot-ignore` comment on the finding's line or the
/// line above it. Returns the named rule IDs; an empty list suppresses all
/// rules. A bare `parrot-ignore` before free text suppresses every rule.
///
/// Example: `// parrot-ignore PAR004 reason: literal from specification`
/// or `# parrot-ignore`.
pub fn inline_suppression(source_lines: &[String], line: usize) -> Option<Vec<String>> {
    let candidates = [line, line.saturating_sub(1)];
    for candidate in candidates {
        if candidate == 0 {
            continue;
        }
        let Some(text) = source_lines.get(candidate - 1) else {
            continue;
        };
        let Some(idx) = text.find("parrot-ignore") else {
            continue;
        };
        let rest = &text[idx + "parrot-ignore".len()..];
        let rules: Vec<String> = rest
            .split(|c: char| !c.is_ascii_alphanumeric())
            .filter(|tok| {
                let upper = tok.to_ascii_uppercase();
                upper.starts_with("PAR")
                    && upper
                        .chars()
                        .nth(3)
                        .map(|c| c.is_ascii_digit())
                        .unwrap_or(false)
            })
            .map(|t| t.to_ascii_uppercase())
            .collect();
        return Some(rules);
    }
    None
}

pub fn sort_findings(findings: &mut [Finding]) {
    findings.sort_by(|a, b| {
        (&a.file, a.line, &a.rule, &a.test).cmp(&(&b.file, b.line, &b.rule, &b.test))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{Assertion, TestFn};

    fn mirror_ctx<'a>(test: &'a TestFn, prod: &'a [ProductionRef]) -> RuleContext<'a> {
        RuleContext {
            file: std::path::Path::new("src/calc.test.ts"),
            added: &[1],
            source_lines: &[],
            test,
            production: prod,
            snapshot_fixture_exists: false,
            file_is_new: false,
            assertion_helpers: &[],
        }
    }

    #[test]
    fn inline_ignore_parses_rules() {
        let lines = vec![
            "// parrot-ignore PAR004 literal comes from the spec".to_string(),
            "expect(x).toBe(42);".to_string(),
            "// parrot-ignore".to_string(),
            "assert!(true);".to_string(),
        ];
        assert_eq!(
            inline_suppression(&lines, 2),
            Some(vec!["PAR004".to_string()])
        );
        assert_eq!(
            inline_suppression(&lines, 1),
            Some(vec!["PAR004".to_string()])
        );
        assert_eq!(inline_suppression(&lines, 4), Some(vec![]));
        assert_eq!(inline_suppression(&lines, 3), Some(vec![]));
    }

    fn test_fn(name: &str, start_line: usize, assertions: usize) -> TestFn {
        TestFn {
            name: name.into(),
            start_line,
            end_line: start_line + 3,
            assertions: (0..assertions)
                .map(|i| Assertion {
                    kind: AssertionKind::Equality,
                    matcher: "is".into(),
                    line: start_line + 1 + i,
                    expected: Some("1".into()),
                    expected_raw: Some("1".into()),
                })
                .collect(),
            calls: vec![],
            mocks: vec![],
            catch_only: false,
            snapshot_lines: vec![],
            tautology_lines: vec![],
            swallowed_assertion_lines: vec![],
            skip_directives: vec![],
        }
    }

    fn test_with(name: &str, start_line: usize, exprs: &[&str]) -> TestFn {
        TestFn {
            name: name.into(),
            start_line,
            end_line: start_line + 3,
            assertions: exprs
                .iter()
                .map(|e| Assertion {
                    kind: AssertionKind::Truthy,
                    matcher: "true".into(),
                    line: start_line + 1,
                    expected: None,
                    expected_raw: Some((*e).into()),
                })
                .collect(),
            calls: vec![],
            mocks: vec![],
            catch_only: false,
            snapshot_lines: vec![],
            tautology_lines: vec![],
            swallowed_assertion_lines: vec![],
            skip_directives: vec![],
        }
    }

    fn candidate(name: &str, body: Vec<String>, assertions: usize) -> NewTestCandidate {
        NewTestCandidate {
            file: "tests/b.test.ts".into(),
            name: name.into(),
            test: test_fn(name, 20, assertions),
            body,
            snippet: None,
        }
    }

    #[test]
    fn par009_skips_anonymous_and_renamed_tests() {
        let old = vec![
            test_fn("<anonymous at 10:3>", 12, 1),
            test_fn("rejects expired tokens", 20, 1),
            test_fn("really removed test", 30, 1),
        ];
        let new = vec![
            test_fn("rejects expired access tokens", 50, 1),
            test_fn("unrelated new test", 70, 1),
        ];
        let moved = std::collections::HashSet::new();
        let old_lines: Vec<String> = (1..=30)
            .map(|n| {
                if n == 30 {
                    "  it(\"really removed test\", () => {".to_string()
                } else {
                    format!("line {n}")
                }
            })
            .collect();
        let findings = par009_deleted_or_weakened(
            Path::new("tests/t.test.ts"),
            &old,
            &new,
            &moved,
            &old_lines,
            &[],
        );
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].message.contains("really removed test"));
        // The finding points at the base-revision line, not line 1.
        assert_eq!(findings[0].line, 30, "{findings:?}");
        assert_eq!(
            findings[0].snippet.as_deref(),
            Some("it(\"really removed test\", () => {"),
            "{findings:?}"
        );
    }

    #[test]
    fn par009_accepts_reworded_rename() {
        let old = vec![test_fn(
            "RateLimit-Reset is treated the same as Retry-After",
            20,
            1,
        )];
        let new = vec![test_fn(
            "RateLimit-Reset delay seconds are respected like Retry-After",
            40,
            1,
        )];
        let moved = std::collections::HashSet::new();
        let findings =
            par009_deleted_or_weakened(Path::new("tests/t.test.ts"), &old, &new, &moved, &[], &[]);
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn par009_accepts_plural_and_verb_form_rename() {
        // Same position is far apart; only the word forms differ.
        let old = vec![test_fn("parses token", 10, 1)];
        let new = vec![test_fn("parses tokens", 60, 1)];
        let moved = std::collections::HashSet::new();
        let findings =
            par009_deleted_or_weakened(Path::new("tests/t.test.ts"), &old, &new, &moved, &[], &[]);
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn par009_accepts_reworded_name_with_same_body() {
        let old = vec![test_fn("handles 429 responses", 10, 1)];
        let new = vec![test_fn("throttles excess requests", 40, 1)];
        let old_lines: Vec<String> = (1..=20)
            .map(|n| match n {
                10 => "  it(\"handles 429 responses\", () => {".to_string(),
                11 => "    expect(client.status).toBe(429);".to_string(),
                12 => "    expect(client.retries).toBe(2);".to_string(),
                13 => "  });".to_string(),
                _ => format!("line {n}"),
            })
            .collect();
        let new_lines: Vec<String> = (1..=50)
            .map(|n| match n {
                40 => "  it(\"throttles excess requests\", () => {".to_string(),
                41 => "    expect(client.status).toBe(429);".to_string(),
                42 => "    expect(client.retries).toBe(2);".to_string(),
                43 => "  });".to_string(),
                _ => format!("line {n}"),
            })
            .collect();
        let moved = std::collections::HashSet::new();
        let findings = par009_deleted_or_weakened(
            Path::new("tests/t.test.ts"),
            &old,
            &new,
            &moved,
            &old_lines,
            &new_lines,
        );
        assert!(findings.is_empty(), "{findings:?}");

        // A different body is still reported as a removal.
        let changed: Vec<String> = (1..=50)
            .map(|n| {
                if n == 41 {
                    "    expect(client.status).toBe(200);".to_string()
                } else {
                    new_lines[n - 1].clone()
                }
            })
            .collect();
        let findings = par009_deleted_or_weakened(
            Path::new("tests/t.test.ts"),
            &old,
            &new,
            &moved,
            &old_lines,
            &changed,
        );
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn par009_accepts_test_renamed_and_moved_to_another_file() {
        let moved = std::collections::HashSet::new();
        // Similar name in another changed test file.
        let old = vec![test_fn("parses token", 10, 1)];
        let other = vec![candidate("parses tokens", vec![], 1)];
        let findings = par009_deleted_or_weakened_with_moves(
            Path::new("tests/a.test.ts"),
            &old,
            &[],
            &moved,
            &[],
            &[],
            &other,
        );
        assert!(findings.is_empty(), "{findings:?}");

        // Fully reworded name in another changed test file, same body.
        let old = vec![test_fn("handles 429 responses", 10, 1)];
        let old_lines: Vec<String> = (1..=20)
            .map(|n| match n {
                10 => "  it(\"handles 429 responses\", () => {".to_string(),
                11 => "    expect(client.status).toBe(429);".to_string(),
                12 => "    expect(client.retries).toBe(2);".to_string(),
                13 => "  });".to_string(),
                _ => format!("line {n}"),
            })
            .collect();
        let other = vec![candidate(
            "throttles excess requests",
            vec![
                "expect(client.status).toBe(429);".into(),
                "expect(client.retries).toBe(2);".into(),
                "});".into(),
            ],
            1,
        )];
        let findings = par009_deleted_or_weakened_with_moves(
            Path::new("tests/a.test.ts"),
            &old,
            &[],
            &moved,
            &old_lines,
            &[],
            &other,
        );
        assert!(findings.is_empty(), "{findings:?}");

        // A different body in the other file is a removal, not a move.
        let other = vec![candidate(
            "throttles excess requests",
            vec!["expect(client.status).toBe(200);".into()],
            1,
        )];
        let findings = par009_deleted_or_weakened_with_moves(
            Path::new("tests/a.test.ts"),
            &old,
            &[],
            &moved,
            &old_lines,
            &[],
            &other,
        );
        assert_eq!(findings.len(), 1, "{findings:?}");
    }

    #[test]
    fn par009_accepts_split_test_keeping_old_name() {
        let old = vec![test_with("handles all tiers", 10, &["gold", "basic"])];
        let old_lines: Vec<String> = (1..=20)
            .map(|n| match n {
                11 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                12 => "    expect(tier(10)).toBe(\"basic\");".to_string(),
                13 => "  });".to_string(),
                _ => String::new(),
            })
            .collect();
        let new = vec![
            test_with("handles all tiers", 10, &["gold"]),
            test_with("handles basic tier", 20, &["basic"]),
        ];
        let new_lines: Vec<String> = (1..=25)
            .map(|n| match n {
                11 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                12 => "  });".to_string(),
                21 => "    expect(tier(10)).toBe(\"basic\");".to_string(),
                22 => "  });".to_string(),
                _ => String::new(),
            })
            .collect();
        let moved = std::collections::HashSet::new();
        let findings = par009_deleted_or_weakened(
            Path::new("tests/t.test.ts"),
            &old,
            &new,
            &moved,
            &old_lines,
            &new_lines,
        );
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn par009_accepts_test_split_into_two_new_tests() {
        let old = vec![test_with("handles all tiers", 10, &["gold", "basic"])];
        let lines: Vec<String> = (1..=35)
            .map(|n| match n {
                11 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                12 => "    expect(tier(10)).toBe(\"basic\");".to_string(),
                13 => "  });".to_string(),
                21 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                22 => "  });".to_string(),
                31 => "    expect(tier(10)).toBe(\"basic\");".to_string(),
                32 => "  });".to_string(),
                _ => String::new(),
            })
            .collect();
        let new = vec![
            test_with("handles gold tier", 20, &["gold"]),
            test_with("handles basic tier", 30, &["basic"]),
        ];
        let moved = std::collections::HashSet::new();
        let findings = par009_deleted_or_weakened(
            Path::new("tests/t.test.ts"),
            &old,
            &new,
            &moved,
            &lines,
            &lines,
        );
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn par009_accepts_merge_into_existing_test_name() {
        let old = vec![
            test_with("handles gold tier", 10, &["gold"]),
            test_with("handles basic tier", 20, &["basic"]),
        ];
        let old_lines: Vec<String> = (1..=25)
            .map(|n| match n {
                11 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                12 => "  });".to_string(),
                21 => "    expect(tier(10)).toBe(\"basic\");".to_string(),
                22 => "  });".to_string(),
                _ => String::new(),
            })
            .collect();
        let new = vec![test_with("handles gold tier", 10, &["gold", "basic"])];
        let new_lines: Vec<String> = (1..=20)
            .map(|n| match n {
                11 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                12 => "    expect(tier(10)).toBe(\"basic\");".to_string(),
                13 => "  });".to_string(),
                _ => String::new(),
            })
            .collect();
        let moved = std::collections::HashSet::new();
        let findings = par009_deleted_or_weakened(
            Path::new("tests/t.test.ts"),
            &old,
            &new,
            &moved,
            &old_lines,
            &new_lines,
        );
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn par009_reports_moved_and_weakened_test_at_new_file() {
        let old = vec![test_with(
            "handles tier boundaries",
            10,
            &["diamond", "silver"],
        )];
        let old_lines: Vec<String> = (1..=20)
            .map(|n| match n {
                11 => "    expect(tier(300)).toBe(\"diamond\");".to_string(),
                12 => "    expect(tier(20)).toBe(\"silver\");".to_string(),
                13 => "  });".to_string(),
                _ => String::new(),
            })
            .collect();
        let other = vec![candidate(
            "checks diamond tier grant",
            vec!["expect(tier(300)).toBe(\"diamond\");".into(), "});".into()],
            1,
        )];
        let moved = std::collections::HashSet::new();
        let findings = par009_deleted_or_weakened_with_moves(
            Path::new("tests/a.test.ts"),
            &old,
            &[],
            &moved,
            &old_lines,
            &[],
            &other,
        );
        assert_eq!(findings.len(), 1, "{findings:?}");
        let f = &findings[0];
        assert_eq!(f.file, "tests/b.test.ts");
        assert!(f.message.contains("fewer assertions"), "{f:?}");
        assert!(f.message.contains("formerly"), "{f:?}");
        assert!(!f.message.contains("removed"), "{f:?}");
    }

    #[test]
    fn par009_keeps_removal_when_body_matches_an_existing_test() {
        let old = vec![test_fn("removed test", 10, 1), test_fn("kept test", 20, 1)];
        let old_lines: Vec<String> = (1..=25)
            .map(|n| match n {
                11 | 21 => "    expect(total(2, 3)).toBe(6);".to_string(),
                12 | 22 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                13 | 23 => String::new(),
                _ => format!("line {n}"),
            })
            .collect();
        let new = vec![test_fn("kept test", 10, 1)];
        let new_lines: Vec<String> = (1..=15)
            .map(|n| match n {
                11 => "    expect(total(2, 3)).toBe(6);".to_string(),
                12 => "    expect(tier(100)).toBe(\"gold\");".to_string(),
                13 => String::new(),
                _ => format!("line {n}"),
            })
            .collect();
        let moved = std::collections::HashSet::new();
        let findings = par009_deleted_or_weakened(
            Path::new("tests/t.test.ts"),
            &old,
            &new,
            &moved,
            &old_lines,
            &new_lines,
        );
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert!(findings[0].message.contains("removed test"), "{findings:?}");
    }

    #[test]
    fn par009_accepts_merged_assertions() {
        let with = |name: &str, line: usize, exprs: &[&str]| TestFn {
            name: name.into(),
            start_line: line,
            end_line: line + 3,
            assertions: exprs
                .iter()
                .map(|e| Assertion {
                    kind: AssertionKind::Truthy,
                    matcher: "true".into(),
                    line: line + 1,
                    expected: None,
                    expected_raw: Some((*e).into()),
                })
                .collect(),
            calls: vec![],
            mocks: vec![],
            catch_only: false,
            snapshot_lines: vec![],
            tautology_lines: vec![],
            swallowed_assertion_lines: vec![],
            skip_directives: vec![],
        };
        let moved = std::collections::HashSet::new();
        // `t.true(a); t.true(b)` became `t.true(a && b)`.
        let old = vec![with("caps total time", 10, &["a", "b"])];
        let new = vec![with("caps total time", 10, &["a&&b"])];
        let findings =
            par009_deleted_or_weakened(Path::new("tests/t.test.ts"), &old, &new, &moved, &[], &[]);
        assert!(findings.is_empty(), "{findings:?}");
        // A really dropped assertion is still reported.
        let old = vec![with("caps total time", 10, &["a", "b", "c"])];
        let findings =
            par009_deleted_or_weakened(Path::new("tests/t.test.ts"), &old, &new, &moved, &[], &[]);
        assert_eq!(findings.len(), 1, "{findings:?}");
        // `a` is not contained in `abc` as a whole expression.
        let old = vec![with("caps total time", 10, &["a", "b"])];
        let new = vec![with("caps total time", 10, &["abc&&b"])];
        let findings =
            par009_deleted_or_weakened(Path::new("tests/t.test.ts"), &old, &new, &moved, &[], &[]);
        assert_eq!(findings.len(), 1, "{findings:?}");
        // A modified assertion of the same kind next to a merged pair (like
        // `throwsAsync` with a new timeout value) is not a weakening.
        let with_kind = |name: &str, pairs: &[(AssertionKind, &str, &str)]| TestFn {
            name: name.into(),
            start_line: 10,
            end_line: 20,
            assertions: pairs
                .iter()
                .map(|(kind, matcher, e)| Assertion {
                    kind: *kind,
                    matcher: (*matcher).into(),
                    line: 12,
                    expected: None,
                    expected_raw: Some((*e).into()),
                })
                .collect(),
            calls: vec![],
            mocks: vec![],
            catch_only: false,
            snapshot_lines: vec![],
            tautology_lines: vec![],
            swallowed_assertion_lines: vec![],
            skip_directives: vec![],
        };
        let old = vec![with_kind(
            "caps total time",
            &[
                (AssertionKind::Raises, "throwsAsync", "req(timeout:1000)"),
                (AssertionKind::Truthy, "true", "a"),
                (AssertionKind::Truthy, "true", "b"),
            ],
        )];
        let new = vec![with_kind(
            "caps total time",
            &[
                (AssertionKind::Raises, "throwsAsync", "req(timeout:2000)"),
                (AssertionKind::Truthy, "true", "a&&b"),
            ],
        )];
        let findings =
            par009_deleted_or_weakened(Path::new("tests/t.test.ts"), &old, &new, &moved, &[], &[]);
        assert!(findings.is_empty(), "{findings:?}");
    }

    #[test]
    fn par001_lowers_severity_for_macro_smoke_tests() {
        let test = TestFn {
            name: "kv_net".into(),
            start_line: 2,
            end_line: 8,
            assertions: vec![],
            calls: vec![crate::ast::Call {
                name: "log".into(),
                line: 0,
            }],
            mocks: vec![],
            catch_only: false,
            snapshot_lines: vec![],
            tautology_lines: vec![],
            swallowed_assertion_lines: vec![],
            skip_directives: vec![],
        };
        let lines: Vec<String> = [
            "#[test]",
            "fn kv_net() {",
            "    let logger = Logger;",
            "    for lvl in log::Level::iter() {",
            "        log!(lvl, \"hello\");",
            "        all_log_macros!(lvl, \"hello\");",
            "    }",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let ctx = RuleContext {
            file: Path::new("tests/macros.rs"),
            added: &[1, 2, 3, 4, 5, 6, 7, 8],
            source_lines: &lines,
            test: &test,
            production: &[],
            snapshot_fixture_exists: false,
            file_is_new: true,
            assertion_helpers: &[],
        };
        let findings = evaluate(&ctx);
        assert!(
            findings
                .iter()
                .any(|f| f.rule == "PAR001" && f.severity == Severity::Warning),
            "{findings:?}"
        );

        // A `use` block and a `let` binding with a macro are allowed too.
        let lines3: Vec<String> = [
            "#[test]",
            "fn kv_net() {",
            "    use std::{",
            "        net::{IpAddr, Ipv4Addr},",
            "    };",
            "    let _enabled = log_enabled!(Info);",
            "    log!(lvl, \"hello\");",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let mut with_use = test.clone();
        with_use.end_line = 8;
        let ctx = RuleContext {
            file: Path::new("tests/macros.rs"),
            added: &[1, 2, 3, 4, 5, 6, 7, 8],
            source_lines: &lines3,
            test: &with_use,
            production: &[],
            snapshot_fixture_exists: false,
            file_is_new: true,
            assertion_helpers: &[],
        };
        let findings = evaluate(&ctx);
        assert!(
            findings
                .iter()
                .any(|f| f.rule == "PAR001" && f.severity == Severity::Warning),
            "{findings:?}"
        );

        // A body with a normal call statement is still an error.
        let mut normal = test.clone();
        normal.end_line = 6;
        let lines2: Vec<String> = [
            "#[test]",
            "fn kv_net() {",
            "    let x = add(1, 2);",
            "    log!(x);",
            "    finish(x);",
            "}",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let ctx = RuleContext {
            file: Path::new("tests/macros.rs"),
            added: &[1, 2, 3, 4, 5, 6],
            source_lines: &lines2,
            test: &normal,
            production: &[],
            snapshot_fixture_exists: false,
            file_is_new: true,
            assertion_helpers: &[],
        };
        let findings = evaluate(&ctx);
        assert!(
            findings
                .iter()
                .any(|f| f.rule == "PAR001" && f.severity == Severity::Error),
            "{findings:?}"
        );
    }

    #[test]
    fn par004_flags_mirrored_oracle() {
        let test = TestFn {
            name: "mirror".into(),
            start_line: 1,
            end_line: 5,
            assertions: vec![Assertion {
                kind: AssertionKind::Equality,
                matcher: "toBe".into(),
                line: 3,
                expected: Some("(* price qty)".into()),
                expected_raw: Some("price*qty".into()),
            }],
            calls: vec![crate::ast::Call {
                name: "subtotal".into(),
                line: 3,
            }],
            mocks: vec![],
            catch_only: false,
            snapshot_lines: vec![],
            tautology_lines: vec![],
            swallowed_assertion_lines: vec![],
            skip_directives: vec![],
        };
        let prod = vec![ProductionRef {
            path: std::path::PathBuf::from("src/calc.ts"),
            span: FunctionSpan {
                name: "subtotal".into(),
                kind: "function".into(),
                start_line: 1,
                end_line: 2,
                is_test: false,
                returns: vec!["(* price qty)".into()],
                raw_returns: vec!["price*qty".into()],
                calls: vec![],
            },
        }];
        let ctx = mirror_ctx(&test, &prod);
        let findings = evaluate(&ctx);
        assert!(findings.iter().any(|f| f.rule == "PAR004"), "{findings:?}");
    }
}
