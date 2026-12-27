//! TypeScript / JavaScript / TSX extraction.

use super::*;
use tree_sitter::Node;

const TEST_BASES: &[&str] = &["it", "test", "specify", "describe", "context", "suite"];

struct TestCall<'a> {
    base: String,
    title: String,
    callback: Node<'a>,
    start_line: usize,
    end_line: usize,
    /// `only`, `skip`, or `todo` when written as `it.only(...)` etc.
    modifier: Option<String>,
}

pub fn extract_tests(file: &ParsedFile) -> Vec<TestFn> {
    let src = file.bytes();
    let mut out = Vec::new();
    walk_tests(file.root(), src, "", &mut out);
    out
}

fn walk_tests(node: Node<'_>, src: &[u8], prefix: &str, out: &mut Vec<TestFn>) {
    let mut i = 0;
    while let Some(child) = node.named_child(i as u32) {
        i += 1;
        if child.kind() == "call_expression" {
            if let Some(call) = test_call(child, src) {
                if matches!(call.base.as_str(), "describe" | "context" | "suite") {
                    let next = if prefix.is_empty() {
                        call.title.clone()
                    } else {
                        format!("{prefix} > {}", call.title)
                    };
                    walk_tests(call.callback, src, &next, out);
                    continue;
                }
                let full_name = if prefix.is_empty() {
                    call.title.clone()
                } else {
                    format!("{prefix} > {}", call.title)
                };
                out.push(build_test(full_name, &call, src));
                continue;
            }
        }
        walk_tests(child, src, prefix, out);
    }
}

fn test_call<'a>(call: Node<'a>, src: &'a [u8]) -> Option<TestCall<'a>> {
    let func = call.child_by_field_name("function")?;
    let ftext = text(func, src).trim();
    let base = ftext.split('.').next()?.trim();
    if !TEST_BASES.contains(&base) {
        return None;
    }
    let args = call.child_by_field_name("arguments")?;
    let mut title = String::new();
    let mut callback = None;
    for i in 0..args.named_child_count() {
        let Some(a) = args.named_child(i as u32) else {
            continue;
        };
        match a.kind() {
            "string" | "template_string" => {
                if title.is_empty() {
                    title = unquote(text(a, src));
                }
            }
            "arrow_function" | "function_expression" | "function_declaration" => {
                callback = Some(a);
            }
            _ => {}
        }
    }
    let modifier = ["only", "skip", "todo"]
        .iter()
        .find(|m| ftext.split('.').any(|seg| seg.trim() == **m))
        .map(|m| m.to_string());
    Some(TestCall {
        base: base.to_string(),
        title: if title.is_empty() {
            format!("<anonymous at {}:{}>", start_line(call), start_col(call))
        } else {
            title
        },
        callback: callback?,
        start_line: start_line(call),
        end_line: end_line(call),
        modifier,
    })
}

fn build_test(name: String, call: &TestCall<'_>, src: &[u8]) -> TestFn {
    let mut acc = Acc::default();
    if let Some(modifier) = &call.modifier {
        acc.skip_directives
            .push((call.start_line, modifier.clone()));
    }
    collect(call.callback, src, &mut acc);
    TestFn {
        name,
        start_line: call.start_line,
        end_line: call.end_line,
        assertions: acc.assertions,
        calls: acc.calls,
        mocks: acc.mocks,
        catch_only: acc.catch_only,
        snapshot_lines: acc.snapshot_lines,
        tautology_lines: acc.tautology_lines,
        swallowed_assertion_lines: acc.swallowed_assertion_lines,
        skip_directives: acc.skip_directives,
    }
}

#[derive(Default)]
struct Acc {
    assertions: Vec<Assertion>,
    calls: Vec<Call>,
    mocks: Vec<Mock>,
    catch_only: bool,
    snapshot_lines: Vec<usize>,
    tautology_lines: Vec<usize>,
    swallowed_assertion_lines: Vec<usize>,
    skip_directives: Vec<(usize, String)>,
}

fn collect(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    collect_inner(node, src, acc, 0);
}

fn collect_inner(node: Node<'_>, src: &[u8], acc: &mut Acc, fn_depth: usize) {
    let kind = node.kind();
    if kind == "call_expression" {
        inspect_call(node, src, acc);
    }
    if kind == "member_expression" {
        inspect_member_assertion(node, src, acc);
    }
    // Only a try/catch in the test body itself is a catch-only test; a
    // try/catch inside a callback argument (for example an IIFE that computes
    // an expected value) does not assert anything.
    if kind == "try_statement" && fn_depth == 0 {
        inspect_try(node, src, acc);
    }
    for i in 0..node.named_child_count() {
        if let Some(child) = node.named_child(i as u32) {
            // Do not descend into nested function declarations: their asserts
            // belong to a helper, not this test.
            if matches!(
                child.kind(),
                "function_declaration" | "function_expression" | "generator_function_declaration"
            ) && child.id() != node.id()
            {
                continue;
            }
            let nested = matches!(
                child.kind(),
                "arrow_function"
                    | "method_definition"
                    | "function_declaration"
                    | "function_expression"
            );
            collect_inner(child, src, acc, fn_depth + usize::from(nested));
        }
    }
}

fn inspect_try(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let mut has_catch = false;
    let mut catch_asserts = false;
    let mut catch_rethrows = false;
    let mut body_has_call = false;
    let mut body_probe = Acc::default();
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        if child.kind() == "catch_clause" {
            has_catch = true;
            let mut probe = Acc::default();
            for j in 0..child.named_child_count() {
                if let Some(c) = child.named_child(j as u32) {
                    collect(c, src, &mut probe);
                }
            }
            catch_asserts = !probe.assertions.is_empty();
            let t = text(child, src);
            catch_rethrows = t.contains("throw ") || t.contains("throw;") || t.contains("rethrow");
        } else if child.kind() == "statement_block" {
            collect(child, src, &mut body_probe);
            body_has_call = !body_probe.calls.is_empty();
        }
    }
    if has_catch && body_has_call && !catch_asserts {
        acc.catch_only = true;
        acc.assertions.push(Assertion {
            kind: AssertionKind::NoThrow,
            matcher: "catch-only".into(),
            line: start_line(node),
            expected: None,
            expected_raw: None,
        });
    }
    // An assertion inside `try` whose `catch` neither rethrows nor asserts is
    // swallowed: a failing expect() never fails the test.
    if has_catch && !catch_asserts && !catch_rethrows {
        for assertion in &body_probe.assertions {
            if !matches!(assertion.kind, AssertionKind::NoThrow) {
                acc.swallowed_assertion_lines.push(assertion.line);
            }
        }
    }
}

fn inspect_member_assertion(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let t = text(node, src);
    if !t.contains("expect(") {
        return;
    }
    let prop = t.rsplit('.').next().unwrap_or("").trim();
    let kind = match prop {
        "true" | "false" | "ok" | "exist" | "empty" => Some(AssertionKind::Truthy),
        "null" | "undefined" => Some(AssertionKind::NoneCheck),
        _ => None,
    };
    if let Some(kind) = kind {
        acc.assertions.push(Assertion {
            kind,
            matcher: prop.to_string(),
            line: start_line(node),
            expected: None,
            expected_raw: None,
        });
    }
}

fn inspect_call(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let Some(func) = node.child_by_field_name("function") else {
        return;
    };
    let ftext = text(func, src).trim().to_string();
    let last = last_segment(&ftext);
    let lowered = ftext.to_ascii_lowercase();

    // --- mocks -------------------------------------------------------------
    if (lowered.contains("vi.") || lowered.contains("jest."))
        && matches!(last.as_str(), "fn" | "spyOn" | "mock" | "stub" | "replace")
    {
        match last.as_str() {
            "fn" => {
                if let Some(target) = assigned_name(node, src) {
                    acc.mocks.push(Mock {
                        target,
                        line: start_line(node),
                        kind: MockKind::FunctionMock,
                    });
                }
            }
            "spyOn" | "stub" => {
                if let Some(arg) = string_arg(node, src, 1) {
                    acc.mocks.push(Mock {
                        target: arg,
                        line: start_line(node),
                        kind: MockKind::Spy,
                    });
                }
            }
            "mock" | "replace" => {
                if let Some(arg) = string_arg(node, src, 0) {
                    acc.mocks.push(Mock {
                        target: arg,
                        line: start_line(node),
                        kind: MockKind::Module,
                    });
                }
            }
            _ => {}
        }
    }

    // --- assertion matchers ------------------------------------------------
    if let Some((kind, expected_node, matcher)) = classify_call(&ftext, node, src) {
        // Only equality assertions compare against an oracle. Other kinds keep
        // the raw first argument for merge and rename checks (PAR009); it must
        // not become a normalized expected value.
        let mut expected = match kind {
            AssertionKind::Equality => expected_node.map(|n| normalize(n, src)),
            _ => None,
        };
        if matches!(kind, AssertionKind::Equality) && expected.is_none() {
            expected = Some("()".into());
        }
        let expected_raw = expected_node.map(|n| super::flatten(text(n, src)));
        let added_snapshot = matcher == "toMatchInlineSnapshot"
            || (matcher == "toMatchSnapshot" && call_has_arg(node));
        if matches!(kind, AssertionKind::Snapshot) && added_snapshot {
            acc.snapshot_lines.push(start_line(node));
        }
        if matches!(kind, AssertionKind::Equality) && matcher != "toHaveBeenCalledWith" {
            if let (Some(actual), Some(expected_node)) = (equality_actual(node, src), expected_node)
            {
                let actual_norm = normalize(actual, src);
                let expected_norm = normalize(expected_node, src);
                if !actual_norm.is_empty() && actual_norm == expected_norm {
                    acc.tautology_lines.push(start_line(node));
                }
            }
        }
        acc.assertions.push(Assertion {
            kind,
            matcher,
            line: start_line(node),
            expected,
            expected_raw,
        });
    }

    // --- ordinary calls ----------------------------------------------------
    if !last.is_empty() && !IGNORED_CALLS.contains(&last.as_str()) && !ftext.starts_with("expect(")
    {
        acc.calls.push(Call {
            name: last,
            line: start_line(node),
        });
    }
}

/// The left-hand value of an equality assertion (`expect(actual)` first
/// argument, or `assert.equal(actual, expected)` first argument).
fn equality_actual<'a>(call: Node<'a>, src: &[u8]) -> Option<Node<'a>> {
    let func = call.child_by_field_name("function")?;
    if func.kind() == "member_expression" {
        let object = func.child_by_field_name("object")?;
        if object.kind() == "call_expression" {
            let ofunc = object.child_by_field_name("function")?;
            if text(ofunc, src).trim() == "expect" {
                return object
                    .child_by_field_name("arguments")
                    .and_then(|a| a.named_child(0));
            }
        }
        return None;
    }
    if text(func, src).trim_start().starts_with("assert") {
        return call
            .child_by_field_name("arguments")
            .and_then(|a| a.named_child(0));
    }
    None
}

fn call_has_arg(call: Node<'_>) -> bool {
    call.child_by_field_name("arguments")
        .map(|a| a.named_child_count() > 0)
        .unwrap_or(false)
}

fn classify_call<'a>(
    ftext: &str,
    call: Node<'a>,
    src: &'a [u8],
) -> Option<(AssertionKind, Option<Node<'a>>, String)> {
    let last = last_segment(ftext);
    let negated = ftext.contains(".not.") || ftext.contains(".not(");
    let chai = ftext.starts_with("expect(");
    let node_assert = ftext.starts_with("assert.") || ftext == "assert";
    // AVA's execution context `t` exposes assertion methods: t.is, t.true,
    // t.deepEqual, t.throwsAsync, ...
    let ava = ftext.starts_with("t.");
    let args = call.child_by_field_name("arguments");

    let arg = |idx: usize| -> Option<Node<'a>> { args.and_then(|a| a.named_child(idx as u32)) };

    let kind = match last.as_str() {
        "is" | "deepEqual" | "not" | "notDeepEqual" if ava => AssertionKind::Equality,
        "true" | "false" if ava => AssertionKind::General,
        "truthy" | "falsy" if ava => AssertionKind::Truthy,
        "regex" | "notRegex" | "like" if ava => AssertionKind::General,
        "throws" | "throwsAsync" if ava => {
            if arg(1).is_some() {
                AssertionKind::General
            } else {
                AssertionKind::Raises
            }
        }
        "notThrows" | "notThrowsAsync" if ava => AssertionKind::NoThrow,
        "snapshot" if ava => AssertionKind::Snapshot,
        "toBeTruthy" | "toBeFalsy" | "toBeNaN" => AssertionKind::Truthy,
        "toBeDefined" | "toBeUndefined" | "toBeInstanceOf" | "toBeTypeOf" => AssertionKind::Defined,
        "toBeNull" => AssertionKind::NoneCheck,
        "toHaveLength" => {
            if arg(0).map(|n| text(n, src).trim() == "0").unwrap_or(false) {
                AssertionKind::LenNonNegative
            } else {
                AssertionKind::General
            }
        }
        "toBeGreaterThanOrEqual" | "toBeLessThanOrEqual" => {
            if arg(0).map(|n| text(n, src).trim() == "0").unwrap_or(false) {
                AssertionKind::LenNonNegative
            } else {
                AssertionKind::General
            }
        }
        "toBeGreaterThan" | "toBeLessThan" | "toBeCloseTo" => AssertionKind::General,
        "toMatchInlineSnapshot" | "toMatchSnapshot" => AssertionKind::Snapshot,
        "toThrow" | "toThrowError" | "toThrowException" => {
            if negated || chai && ftext.contains(".not.") {
                AssertionKind::NoThrow
            } else if arg(0).is_some() {
                // `toThrow("boom")` / `toThrow(/boom/)` pins a message, so it
                // verifies behavior instead of only the throw itself.
                AssertionKind::General
            } else {
                AssertionKind::Raises
            }
        }
        "toBe" | "toEqual" | "toStrictEqual" => AssertionKind::Equality,
        "toContain"
        | "toContainEqual"
        | "toMatch"
        | "toMatchObject"
        | "toHaveProperty"
        | "toHaveBeenCalled"
        | "toHaveBeenCalledTimes"
        | "toHaveBeenCalledOnce"
        | "toHaveBeenCalledWith"
        | "toHaveBeenCalledBefore"
        | "toHaveReturnedWith"
        | "toHaveReturned"
        | "toHaveReturnedTimes"
        | "toHaveBeenLastCalledWith"
        | "toHaveBeenNthCalledWith"
        | "toSatisfy"
        | "toPass"
        | "toHavePropertyOf"
        // jest-dom / testing-library matchers
        | "toBeInTheDocument"
        | "toBeVisible"
        | "toBeDisabled"
        | "toBeEnabled"
        | "toBeChecked"
        | "toBeRequired"
        | "toBeValid"
        | "toBeInvalid"
        | "toBeEmptyDOMElement"
        | "toHaveTextContent"
        | "toHaveValue"
        | "toHaveAttribute"
        | "toHaveClass"
        | "toHaveFocus"
        | "toHaveStyle"
        | "toHaveAccessibleName"
        | "toHaveDisplayValue"
        | "toContainElement"
        | "toHaveDescription"
        | "toHaveErrorMessage" => AssertionKind::General,
        "isOk" | "isNotOk" | "isErr" => AssertionKind::IsOk,
        "isDefined" | "isUndefined" | "isTruthy" | "isFalsy" | "isNull" | "isNotNull"
        | "isTrue" | "isFalse" => AssertionKind::Truthy,
        "true" | "false" | "ok" | "exist" | "empty" => AssertionKind::Truthy,
        "null" | "undefined" => AssertionKind::NoneCheck,
        "eq" | "equal" | "eql" | "equals" if chai || node_assert => AssertionKind::Equality,
        "deepEqual" | "deepStrictEqual" | "strictEqual" | "notStrictEqual" if node_assert => {
            AssertionKind::Equality
        }
        "include" | "includes" | "match" | "matches" | "property" | "members" | "above"
        | "below" | "least" | "most" | "instanceOf" => AssertionKind::General,
        "throws" | "rejects" if node_assert => AssertionKind::Raises,
        "doesNotThrow" if node_assert => AssertionKind::NoThrow,
        "equal" | "eql" | "strictEqual" | "deepEqual" if ftext.starts_with("assert") => {
            AssertionKind::Equality
        }
        _ if node_assert && last == "assert" => AssertionKind::Truthy,
        _ => return None,
    };

    let expected = match kind {
        // assert.equal(actual, expected) and AVA's t.is(actual, expected) put
        // the oracle second; jest/chai put it first.
        AssertionKind::Equality if node_assert || ava => arg(1).or_else(|| arg(0)),
        AssertionKind::Equality => arg(0).or_else(|| arg(1)),
        _ => arg(0),
    };
    Some((kind, expected, last))
}

const IGNORED_CALLS: &[&str] = &[
    "expect",
    "it",
    "test",
    "describe",
    "beforeEach",
    "afterEach",
    "beforeAll",
    "afterAll",
    "toBe",
    "toEqual",
    "toStrictEqual",
    "toBeDefined",
    "toBeTruthy",
    "toBeFalsy",
    "toBeNull",
    "toContain",
    "toMatch",
    "toHaveLength",
    "toThrow",
    "toMatchSnapshot",
    "toMatchInlineSnapshot",
    "not",
    "fn",
    "spyOn",
    "mock",
    "mockReturnValue",
    "mockImplementation",
    "mockResolvedValue",
    "mockRejectedValue",
    "mockClear",
    "mockReset",
    "toHaveBeenCalled",
    "toHaveBeenCalledWith",
    "toHaveBeenCalledTimes",
];

fn last_segment(ftext: &str) -> String {
    ftext
        .rsplit('.')
        .next()
        .unwrap_or(ftext)
        .trim()
        .trim_matches(|c: char| c == ')' || c == '(' || c.is_whitespace())
        .to_string()
}

fn string_arg(call: Node<'_>, src: &[u8], idx: usize) -> Option<String> {
    let args = call.child_by_field_name("arguments")?;
    let node = args.named_child(idx as u32)?;
    if matches!(node.kind(), "string" | "template_string") {
        Some(unquote(text(node, src)))
    } else {
        None
    }
}

fn unquote(raw: &str) -> String {
    let t = raw.trim();
    let t = t.strip_prefix('`').unwrap_or(t);
    let t = t.strip_suffix('`').unwrap_or(t);
    let t = t.strip_prefix('"').unwrap_or(t);
    let t = t.strip_suffix('"').unwrap_or(t);
    let t = t.strip_prefix('\'').unwrap_or(t);
    t.strip_suffix('\'').unwrap_or(t).to_string()
}

fn assigned_name(call: Node<'_>, src: &[u8]) -> Option<String> {
    let mut node = call;
    for _ in 0..3 {
        let parent = node.parent()?;
        if parent.kind() == "variable_declarator" {
            let name = parent.child_by_field_name("name")?;
            return Some(text(name, src).to_string());
        }
        if parent.kind() == "assignment_expression" {
            let left = parent.child_by_field_name("left")?;
            return Some(text(left, src).to_string());
        }
        node = parent;
    }
    None
}

// ---------------------------------------------------------------------------
// Production function extraction
// ---------------------------------------------------------------------------

pub fn extract_functions(file: &ParsedFile) -> Vec<FunctionSpan> {
    let src = file.bytes();
    let mut out = Vec::new();
    collect_functions(file.root(), src, &mut out);
    out
}

fn collect_functions(node: Node<'_>, src: &[u8], out: &mut Vec<FunctionSpan>) {
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        match child.kind() {
            "function_declaration" => {
                if let Some(span) = function_span(child, src) {
                    out.push(span);
                }
            }
            "method_definition" => {
                if let Some(span) = function_span(child, src) {
                    out.push(span);
                }
            }
            "variable_declarator" => {
                if let Some(value) = child.child_by_field_name("value") {
                    if matches!(value.kind(), "arrow_function" | "function_expression") {
                        if let Some(name) = child.child_by_field_name("name") {
                            let name_text = text(name, src).to_string();
                            if let Some(span) = span_of(value, &name_text, "function", src) {
                                out.push(span);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        collect_functions(child, src, out);
    }
}

fn function_span(node: Node<'_>, src: &[u8]) -> Option<FunctionSpan> {
    let name_node = node
        .child_by_field_name("name")
        .or_else(|| node.child_by_field_name("property"))?;
    let name = text(name_node, src).to_string();
    span_of(node, &name, node.kind(), src)
}

fn span_of(node: Node<'_>, name: &str, kind: &str, src: &[u8]) -> Option<FunctionSpan> {
    let body = node.child_by_field_name("body")?;
    let mut returns = Vec::new();
    let mut raw_returns = Vec::new();
    let mut calls = Vec::new();
    collect_returns_and_calls(body, src, &mut returns, &mut raw_returns, &mut calls, true);
    // Concise arrow functions return their expression body implicitly.
    if body.kind() != "statement_block" {
        returns.push(normalize(body, src));
        raw_returns.push(super::flatten(text(body, src)));
        returns.sort();
        returns.dedup();
        raw_returns.sort();
        raw_returns.dedup();
    }
    Some(FunctionSpan {
        name: name.to_string(),
        kind: kind.to_string(),
        start_line: start_line(node),
        end_line: end_line(node),
        is_test: is_test_callback(node, src),
        returns,
        raw_returns,
        calls,
    })
}

fn is_test_callback(node: Node<'_>, src: &[u8]) -> bool {
    let mut current = node;
    while let Some(parent) = current.parent() {
        if parent.kind() == "arguments" {
            if let Some(call) = parent.parent() {
                if call.kind() == "call_expression" {
                    if let Some(func) = call.child_by_field_name("function") {
                        let base = text(func, src).trim().to_string();
                        let base = base.split('.').next().unwrap_or("");
                        if TEST_BASES.contains(&base) {
                            return true;
                        }
                    }
                }
            }
        }
        current = parent;
    }
    false
}

fn collect_returns_and_calls(
    node: Node<'_>,
    src: &[u8],
    returns: &mut Vec<String>,
    raw_returns: &mut Vec<String>,
    calls: &mut Vec<String>,
    top: bool,
) {
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        match child.kind() {
            "return_statement" => {
                if let Some(arg) = child.named_child(0) {
                    returns.push(normalize(arg, src));
                    raw_returns.push(super::flatten(text(arg, src)));
                }
            }
            "call_expression" => {
                if let Some(func) = child.child_by_field_name("function") {
                    let last = last_segment(text(func, src));
                    if !last.is_empty() {
                        calls.push(last);
                    }
                }
            }
            "arrow_function" | "function_expression" | "function_declaration" => continue,
            _ => {}
        }
        collect_returns_and_calls(child, src, returns, raw_returns, calls, false);
    }
    if top {
        // keep order deterministic
        returns.sort();
        returns.dedup();
        raw_returns.sort();
        raw_returns.dedup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chai_jest_dom_and_mock_matchers_are_classified() {
        let src = r#"
import { expect, it, vi } from 'vitest';

it('chai deep eq', async () => {
  expect(body).to.deep.eq(message);
});

it('jest dom and mock', () => {
  const handleAbort = vi.fn();
  render(<Counter />);
  expect(screen.getByText('count: 2')).toBeInTheDocument();
  expect(handleAbort).toHaveBeenCalledOnce();
  expect(console.error).toHaveBeenNthCalledWith(1, 'x');
  expect(safeParse().error.issues).toMatchObject([{ code: 'custom' }]);
});
"#;
        let parsed = ParsedFile::parse(src, Language::Tsx).unwrap();
        let tests = parsed.extract_tests();
        for t in &tests {
            assert!(!t.assertions.is_empty(), "no assertions for {}", t.name);
            assert!(t.has_strong_assertion(), "weak only: {:?}", t.assertions);
        }
        let deep = tests.iter().find(|t| t.name == "chai deep eq").unwrap();
        let eq = deep.assertions.iter().find(|a| a.matcher == "eq").unwrap();
        assert_eq!(eq.kind, AssertionKind::Equality);
    }

    #[test]
    fn ava_assertions_are_classified() {
        let src = r#"
import test from 'ava';

test('ava helper', async t => {
  await withPerformance({
    async test() {
      t.is(await work(), 42);
    },
  });
  t.true(didRun);
  t.throwsAsync(() => boom());
});
"#;
        let parsed = ParsedFile::parse(src, Language::TypeScript).unwrap();
        let tests = parsed.extract_tests();
        assert_eq!(tests.len(), 1);
        let t = &tests[0];
        let is = t
            .assertions
            .iter()
            .find(|a| a.matcher == "is")
            .expect("t.is assertion");
        assert_eq!(is.kind, AssertionKind::Equality);
        assert_eq!(is.expected.as_deref(), Some("42"));
        let true_assert = t
            .assertions
            .iter()
            .find(|a| a.matcher == "true")
            .expect("t.true assertion");
        assert_eq!(true_assert.kind, AssertionKind::General);
        assert!(t.has_strong_assertion());
        let throws = t
            .assertions
            .iter()
            .find(|a| a.matcher == "throwsAsync")
            .expect("t.throwsAsync assertion");
        assert_eq!(throws.kind, AssertionKind::Raises);
        assert!(!t.calls_assertion_helper(&[]));
    }

    #[test]
    fn arrow_implicit_return_is_lowered() {
        let src = "const subtotal = (price: number, qty: number) => price * qty;\n";
        let parsed = ParsedFile::parse(src, Language::TypeScript).unwrap();
        let funcs = parsed.extract_functions();
        let f = funcs
            .iter()
            .find(|f| f.name == "subtotal")
            .expect("subtotal");
        assert_eq!(f.returns, vec!["(* price qty)"]);
        assert_eq!(f.raw_returns, vec!["price*qty"]);
    }
}

#[cfg(test)]
mod try_catch_argument_tests {
    use super::*;

    #[test]
    fn try_catch_inside_expect_argument_is_not_an_assertion() {
        let old = r#"
it('does not throw for unsupported payload', async () => {
  const setState = vi.spyOn(api, 'setState')
  expect(() => {
    connectionSubscriber({ type: 'ACTION', payload: 'this.increment()' })
  }).not.toThrow()
  expect(console.error).toHaveBeenLastCalledWith(
    '[zustand devtools middleware] Could not parse the received json',
    (() => {
      try {
        JSON.parse('this.increment()')
      } catch (e) {
        return e
      }
    })(),
  )
  expect(() => {
    connectionSubscriber({ type: 'ACTION', payload: { name: 'increment', args: [] } })
  }).not.toThrow()
  expect(console.error).toHaveBeenLastCalledWith('[zustand devtools middleware] Unsupported action format')
  expect(api.getState()).toBe(initialState)
  expect(setState).not.toBeCalled()
  expect((api as any).dispatch).not.toBeCalled()
})
"#;
        let new = r#"
it('does not throw for unsupported payload', async () => {
  const setState = vi.spyOn(api, 'setState')
  expect(() => {
    connectionSubscriber({ type: 'ACTION', payload: 'this.increment()' })
  }).not.toThrow()
  expect(console.error).toHaveBeenLastCalledWith(
    expect.stringContaining('[zustand devtools middleware] Malformed JSON.'),
  )
  expect(() => {
    connectionSubscriber({ type: 'ACTION', payload: { name: 'increment', args: [] } })
  }).not.toThrow()
  expect(console.error).toHaveBeenLastCalledWith(
    '[zustand devtools middleware] The action dropdown is not supported'
  )
  expect(api.getState()).toBe(initialState)
  expect(setState).not.toBeCalled()
  expect((api as any).dispatch).not.toBeCalled()
})
"#;
        for (label, src) in [("old", old), ("new", new)] {
            let parsed = ParsedFile::parse(src, Language::TypeScript).unwrap();
            let tests = parsed.extract_tests();
            let t = &tests[0];
            assert_eq!(t.assertions.len(), 5, "{label}: {:?}", t.assertions);
            assert!(!t.catch_only, "{label}");
            assert!(
                t.assertions.iter().all(|a| a.matcher != "catch-only"),
                "{label}: {:?}",
                t.assertions
            );
        }
    }
}
