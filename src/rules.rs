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
}

pub fn evaluate(ctx: &RuleContext<'_>) -> Vec<Finding> {
    let mut out = Vec::new();
    par001(ctx, &mut out);
    par002(ctx, &mut out);
    par003(ctx, &mut out);
    par004(ctx, &mut out);
    par005(ctx, &mut out);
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
    if t.assertions.is_empty() && has_calls && !t.calls_assertion_helper() {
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
        }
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
