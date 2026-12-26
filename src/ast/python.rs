//! Python (pytest / unittest) extraction.

use super::*;
use tree_sitter::Node;

pub fn extract_tests(file: &ParsedFile) -> Vec<TestFn> {
    let src = file.bytes();
    let mut out = Vec::new();
    collect_tests(file.root(), src, &mut out);
    out
}

fn collect_tests(node: Node<'_>, src: &[u8], out: &mut Vec<TestFn>) {
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        let mut func_node = None;
        let mut decorators: Vec<(usize, String)> = Vec::new();
        if child.kind() == "decorated_definition" {
            for j in 0..child.named_child_count() {
                let Some(n) = child.named_child(j as u32) else {
                    continue;
                };
                if n.kind() == "function_definition" {
                    func_node = Some(n);
                } else if n.kind() == "decorator" {
                    decorators.push((start_line(n), text(n, src).trim().to_string()));
                }
            }
        } else if child.kind() == "function_definition" {
            func_node = Some(child);
        }
        let mut pushed_test = false;
        if let Some(func) = func_node {
            if let Some((name, is_test)) = function_identity(func, src) {
                if is_test {
                    out.push(build_test(func, name, src, &decorators));
                    pushed_test = true;
                }
            }
        }
        // A decorated test previously got visited again through its inner
        // function_definition, which duplicated every finding on it.
        if !pushed_test {
            collect_tests(child, src, out);
        }
    }
}

fn function_identity(func: Node<'_>, src: &[u8]) -> Option<(String, bool)> {
    let name_node = func.child_by_field_name("name")?;
    let name = text(name_node, src).to_string();
    let mut parts = vec![name.clone()];
    let mut current = func.parent();
    while let Some(p) = current {
        if p.kind() == "class_definition" {
            if let Some(n) = p.child_by_field_name("name") {
                parts.insert(0, text(n, src).to_string());
            }
        }
        current = p.parent();
    }
    let in_test_class = parts
        .first()
        .map(|c| c.starts_with("Test") || c.starts_with("test"))
        .unwrap_or(false);
    let is_test = name.starts_with("test") || (in_test_class && parts.len() > 1);
    Some((parts.join("::"), is_test))
}

fn build_test(func: Node<'_>, name: String, src: &[u8], decorators: &[(usize, String)]) -> TestFn {
    let mut acc = Acc::default();
    for (line, dec) in decorators {
        if dec.contains("skip") || dec.contains("xfail") {
            acc.skip_directives.push((*line, dec.clone()));
        }
    }
    collect(func, src, &mut acc);
    TestFn {
        name,
        start_line: start_line(func),
        end_line: end_line(func),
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
    match node.kind() {
        "assert_statement" => inspect_assert(node, src, acc),
        "call" => inspect_call(node, src, acc),
        "with_statement" => inspect_with(node, src, acc),
        "try_statement" => inspect_try(node, src, acc),
        _ => {}
    }
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        // Nested defs belong to helpers, not this test.
        if child.kind() == "function_definition" && child.id() != node.id() {
            continue;
        }
        collect(child, src, acc);
    }
}

fn inspect_assert(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let Some(cond) = node.named_child(0) else {
        return;
    };
    let (kind, expected, expected_raw) = classify_condition(cond, src);
    let cond_text = text(cond, src).trim();
    let mut tautology = matches!(cond_text, "True" | "1");
    if kind == AssertionKind::Equality {
        if let Some((left, right)) = equality_operands(cond) {
            let left_norm = normalize(left, src);
            let right_norm = normalize(right, src);
            if !left_norm.is_empty() && left_norm == right_norm {
                tautology = true;
            }
        }
    }
    if tautology {
        acc.tautology_lines.push(start_line(node));
    }
    acc.assertions.push(Assertion {
        kind,
        matcher: "assert".into(),
        line: start_line(node),
        expected,
        expected_raw,
    });
}

/// Operands of a Python equality comparison (`assert x == y`).
fn equality_operands<'a>(cond: Node<'a>) -> Option<(Node<'a>, Node<'a>)> {
    match cond.kind() {
        "comparison_operator" => Some((
            cond.named_child(0)?,
            cond.named_child(cond.named_child_count().saturating_sub(1) as u32)?,
        )),
        "binary_operator" => Some((
            cond.child_by_field_name("left")?,
            cond.child_by_field_name("right")?,
        )),
        _ => None,
    }
}

fn classify_condition(
    cond: Node<'_>,
    src: &[u8],
) -> (AssertionKind, Option<String>, Option<String>) {
    let kind = cond.kind();
    if matches!(kind, "comparison_operator" | "binary_operator") {
        // comparison_operator has no left/right fields in tree-sitter-python;
        // its operands are plain named children around an `operators` field.
        let (left, right) = if kind == "comparison_operator" {
            (
                cond.named_child(0),
                cond.named_child(cond.named_child_count().saturating_sub(1) as u32),
            )
        } else {
            (
                cond.child_by_field_name("left"),
                cond.child_by_field_name("right"),
            )
        };
        let op = operator_text(cond, src);
        if let (Some(l), Some(r)) = (left, right) {
            let left_norm = normalize(l, src);
            let right_norm = normalize(r, src);
            let right_text = text(r, src).trim().to_string();
            // len(x) >= 0 is vacuous no matter the spelling.
            if matches!(op.as_str(), ">=" | ">") && right_text == "0" && call_name(l, src) == "len"
            {
                return (AssertionKind::LenNonNegative, None, None);
            }
            match op.as_str() {
                "==" | "!=" => {
                    return (
                        AssertionKind::Equality,
                        Some(right_norm),
                        Some(flatten(&right_text)),
                    )
                }
                "is not" | "is" => {
                    let r = right_text.as_str();
                    if r == "None" || r == "True" || r == "False" {
                        return (
                            if r == "None" {
                                AssertionKind::NoneCheck
                            } else {
                                AssertionKind::Truthy
                            },
                            None,
                            None,
                        );
                    }
                    return (AssertionKind::General, None, None);
                }
                "in" | "not in" | "<" | ">" | "<=" => {
                    let _ = (&left_norm, &right_norm);
                    return (AssertionKind::General, None, None);
                }
                _ => {}
            }
        }
    }
    if kind == "call" {
        let name = call_name(cond, src);
        match name.as_str() {
            "is_ok" | "is_err" | "is_some" | "is_none" => {
                return (
                    if name == "is_some" || name == "is_none" {
                        AssertionKind::Defined
                    } else {
                        AssertionKind::IsOk
                    },
                    None,
                    None,
                )
            }
            "isinstance" | "issubclass" | "startswith" | "endswith" | "all" | "any" => {
                return (AssertionKind::General, None, None)
            }
            _ => {}
        }
    }
    if kind == "not_operator" {
        return (AssertionKind::Truthy, None, None);
    }
    if matches!(
        kind,
        "identifier" | "attribute" | "subscript" | "tuple" | "list" | "dict"
    ) {
        return (AssertionKind::Truthy, None, None);
    }
    (AssertionKind::General, None, None)
}

fn inspect_call(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let Some(func) = node.child_by_field_name("function") else {
        return;
    };
    let ftext = text(func, src).trim().to_string();
    let last = ftext.rsplit('.').next().unwrap_or(&ftext).to_string();

    // unittest-style assertions
    if last.starts_with("assert") {
        let kind = match last.as_str() {
            "assertEqual"
            | "assertEquals"
            | "assertAlmostEqual"
            | "assertDictEqual"
            | "assertListEqual"
            | "assertSetEqual"
            | "assertMultiLineEqual" => AssertionKind::Equality,
            "assertTrue" | "assertFalse" | "assertIs" | "assertIsNot" => AssertionKind::Truthy,
            "assertIsNone" | "assertIsNotNone" => AssertionKind::NoneCheck,
            "assertIn" | "assertNotIn" | "assertGreater" | "assertLess" | "assertGreaterEqual"
            | "assertLessEqual" | "assertRegex" | "assertCountEqual" => AssertionKind::General,
            "assertRaises" => AssertionKind::Raises,
            // The regex form pins the message, not just the exception type.
            "assertRaisesRegex" => AssertionKind::General,
            _ => AssertionKind::General,
        };
        let args = node.child_by_field_name("arguments");
        let expected = if kind == AssertionKind::Equality {
            args.and_then(|a| a.named_child(1))
                .map(|n| normalize(n, src))
        } else {
            None
        };
        let expected_raw = if kind == AssertionKind::Equality {
            args.and_then(|a| a.named_child(1))
                .map(|n| flatten(text(n, src)))
        } else {
            None
        };
        if kind == AssertionKind::Equality {
            if let (Some(a), Some(b)) = (
                args.and_then(|a| a.named_child(0)),
                args.and_then(|a| a.named_child(1)),
            ) {
                let left = normalize(a, src);
                let right = normalize(b, src);
                if !left.is_empty() && left == right {
                    acc.tautology_lines.push(start_line(node));
                }
            }
        }
        if last == "assertTrue" {
            if let Some(arg) = args.and_then(|a| a.named_child(0)) {
                if matches!(text(arg, src).trim(), "True" | "1") {
                    acc.tautology_lines.push(start_line(node));
                }
            }
        }
        acc.assertions.push(Assertion {
            kind,
            matcher: last.clone(),
            line: start_line(node),
            expected,
            expected_raw,
        });
    }

    // mocks
    let patch_object = last == "object" && ftext.contains("patch");
    if matches!(
        ftext.as_str(),
        "Mock" | "MagicMock" | "AsyncMock" | "NonCallableMock" | "PropertyMock"
    ) || last == "patch"
        || patch_object
        || (last == "setattr" && ftext.contains("monkeypatch"))
        || ftext.ends_with(".patch")
    {
        let kind = if last == "setattr" {
            MockKind::Patch
        } else if matches!(ftext.as_str(), "Mock" | "MagicMock" | "AsyncMock") {
            MockKind::FunctionMock
        } else {
            MockKind::Patch
        };
        let target = if patch_object {
            string_arg(node, src, 1).or_else(|| string_arg(node, src, 0))
        } else {
            string_arg(node, src, 0)
                .or_else(|| {
                    if last == "setattr" {
                        string_arg(node, src, 1)
                    } else {
                        None
                    }
                })
                .or_else(|| assigned_name(node, src))
        }
        .unwrap_or_else(|| ftext.clone());
        acc.mocks.push(Mock {
            target,
            line: start_line(node),
            kind,
        });
    }

    // snapshots (syrupy / pytest-snapshot)
    if last == "assert_match" && ftext.contains("snapshot") {
        acc.assertions.push(Assertion {
            kind: AssertionKind::Snapshot,
            matcher: "snapshot".into(),
            line: start_line(node),
            expected: None,
            expected_raw: None,
        });
        acc.snapshot_lines.push(start_line(node));
    }

    if (last == "skip" && ftext.contains("pytest")) || last == "skipTest" {
        acc.skip_directives.push((start_line(node), last.clone()));
    }

    if !last.is_empty() && !IGNORED.contains(&last.as_str()) {
        acc.calls.push(Call {
            name: last,
            line: start_line(node),
        });
    }
}

fn inspect_with(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let t = text(node, src);
    if t.contains("pytest.raises") || t.contains("pytest.warns") || t.contains("assertRaises") {
        // `pytest.raises(ValueError, match="...")` asserts a concrete error
        // message, so it is a real behavioral check rather than error theater.
        let pins_message = raises_pins_message(node, src);
        acc.assertions.push(Assertion {
            kind: if pins_message {
                AssertionKind::General
            } else {
                AssertionKind::Raises
            },
            matcher: if pins_message {
                "pytest.raises(match=)".into()
            } else {
                "pytest.raises".into()
            },
            line: start_line(node),
            expected: None,
            expected_raw: None,
        });
    }
}

/// Does this `with` statement's `pytest.raises(...)`/`warns(...)` call pass a
/// `match=` keyword? Keyword arguments carry their name as a field, so this
/// looks at the call node rather than the whole statement text.
fn raises_pins_message(node: Node<'_>, src: &[u8]) -> bool {
    let mut stack = vec![node];
    while let Some(n) = stack.pop() {
        if n.kind() == "call" {
            let ftext = n
                .child_by_field_name("function")
                .map(|f| text(f, src))
                .unwrap_or("");
            if ftext.contains("raises") || ftext.contains("warns") {
                let Some(args) = n.child_by_field_name("arguments") else {
                    return false;
                };
                for i in 0..args.named_child_count() {
                    let Some(arg) = args.named_child(i as u32) else {
                        continue;
                    };
                    if arg.kind() == "keyword_argument"
                        && arg
                            .child_by_field_name("name")
                            .map(|name| text(name, src) == "match")
                            .unwrap_or(false)
                    {
                        return true;
                    }
                }
                return false;
            }
        }
        for i in 0..n.named_child_count() {
            if let Some(child) = n.named_child(i as u32) {
                stack.push(child);
            }
        }
    }
    false
}

fn inspect_try(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let mut has_handler = false;
    let mut handler_asserts = false;
    let mut handler_reraises = false;
    let mut body_calls = false;
    let mut body_probe = Acc::default();
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        if matches!(child.kind(), "except_clause" | "except_group_clause") {
            has_handler = true;
            let mut probe = Acc::default();
            for j in 0..child.named_child_count() {
                if let Some(c) = child.named_child(j as u32) {
                    collect(c, src, &mut probe);
                }
            }
            handler_asserts = !probe.assertions.is_empty();
            handler_reraises = text(child, src).contains("raise");
        } else if child.kind() == "block" {
            collect(child, src, &mut body_probe);
            body_calls = !body_probe.calls.is_empty();
        }
    }
    if has_handler && body_calls && !handler_asserts {
        acc.catch_only = true;
        acc.assertions.push(Assertion {
            kind: AssertionKind::NoThrow,
            matcher: "catch-only".into(),
            line: start_line(node),
            expected: None,
            expected_raw: None,
        });
    }
    // Assertions inside `try` with an `except` that neither re-raises nor
    // asserts are swallowed: a failing assertion never fails the test.
    if has_handler && !handler_asserts && !handler_reraises {
        for assertion in &body_probe.assertions {
            if !matches!(assertion.kind, AssertionKind::NoThrow) {
                acc.swallowed_assertion_lines.push(assertion.line);
            }
        }
    }
}

const IGNORED: &[&str] = &[
    "patch",
    "Mock",
    "MagicMock",
    "AsyncMock",
    "raises",
    "warns",
    "setattr",
    "assert_called",
    "assert_called_once",
    "assert_called_with",
    "assert_not_called",
    "assert_any_call",
    "fixture",
    "mark",
];

fn call_name(call: Node<'_>, src: &[u8]) -> String {
    let Some(func) = call.child_by_field_name("function") else {
        return String::new();
    };
    let t = text(func, src).trim();
    t.rsplit('.').next().unwrap_or(t).to_string()
}

fn operator_text(node: Node<'_>, src: &[u8]) -> String {
    if let Some(op) = node.child_by_field_name("operators") {
        return text(op, src).trim().to_string();
    }
    if let Some(op) = node.child_by_field_name("operator") {
        return text(op, src).trim().to_string();
    }
    let left = node
        .child_by_field_name("left")
        .or_else(|| node.named_child(0));
    let right = node
        .child_by_field_name("right")
        .or_else(|| node.named_child(node.named_child_count().saturating_sub(1) as u32));
    let (Some(left), Some(right)) = (left, right) else {
        return String::new();
    };
    if left.end_byte() > right.start_byte() {
        return String::new();
    }
    let slice = &src[left.end_byte()..right.start_byte()];
    String::from_utf8_lossy(slice).trim().to_string()
}

fn string_arg(call: Node<'_>, src: &[u8], idx: usize) -> Option<String> {
    let args = call.child_by_field_name("arguments")?;
    let node = args.named_child(idx as u32)?;
    if node.kind() == "string" {
        Some(unquote(text(node, src)))
    } else {
        None
    }
}

fn unquote(raw: &str) -> String {
    let t = raw.trim();
    for q in ['"', '\''] {
        let t = t.strip_prefix(q).unwrap_or(t);
        if let Some(inner) = t.strip_suffix(q) {
            return inner.to_string();
        }
    }
    raw.trim().to_string()
}

fn assigned_name(call: Node<'_>, src: &[u8]) -> Option<String> {
    let mut node = call;
    for _ in 0..3 {
        let parent = node.parent()?;
        if parent.kind() == "assignment" {
            let left = parent.child_by_field_name("left")?;
            return Some(text(left, src).to_string());
        }
        node = parent;
    }
    None
}

pub fn flatten(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_whitespace()).collect()
}

// ---------------------------------------------------------------------------
// Production functions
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
        let func = if child.kind() == "decorated_definition" {
            (0..child.named_child_count())
                .filter_map(|j| child.named_child(j as u32))
                .find(|n| n.kind() == "function_definition")
        } else if child.kind() == "function_definition" {
            Some(child)
        } else {
            None
        };
        if let Some(func) = func {
            if let Some((name, is_test)) = function_identity(func, src) {
                if let Some(body) = func.child_by_field_name("body") {
                    let mut returns = Vec::new();
                    let mut raw_returns = Vec::new();
                    let mut calls = Vec::new();
                    walk_returns(body, src, &mut returns, &mut raw_returns, &mut calls);
                    out.push(FunctionSpan {
                        name,
                        kind: "function".into(),
                        start_line: start_line(func),
                        end_line: end_line(func),
                        is_test,
                        returns,
                        raw_returns,
                        calls,
                    });
                }
            }
        }
        collect_functions(child, src, out);
    }
}

fn walk_returns(
    node: Node<'_>,
    src: &[u8],
    returns: &mut Vec<String>,
    raw_returns: &mut Vec<String>,
    calls: &mut Vec<String>,
) {
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        match child.kind() {
            "return_statement" => {
                if let Some(arg) = child.named_child(0) {
                    returns.push(normalize(arg, src));
                    raw_returns.push(flatten(text(arg, src)));
                }
            }
            "call" => {
                let n = call_name(child, src);
                if !n.is_empty() {
                    calls.push(n);
                }
            }
            "function_definition" | "class_definition" => continue,
            _ => {}
        }
        walk_returns(child, src, returns, raw_returns, calls);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_tautology_swallowed_and_skip() {
        let src = r#"
import pytest

def test_tautology():
    assert 2 == 2

def test_swallowed():
    try:
        assert add(1, 2) == 4
    except Exception:
        pass

@pytest.mark.skip
def test_skipped():
    assert add(1, 2) == 3

def test_clean():
    assert add(1, 2) == 3
"#;
        let parsed = ParsedFile::parse(src, Language::Python).unwrap();
        let tests = parsed.extract_tests();
        let by = |name: &str| tests.iter().find(|t| t.name == name).unwrap();
        assert!(!by("test_tautology").tautology_lines.is_empty());
        assert!(!by("test_swallowed").swallowed_assertion_lines.is_empty());
        assert!(!by("test_skipped").skip_directives.is_empty());
        assert!(by("test_clean").tautology_lines.is_empty());
        assert!(by("test_clean").swallowed_assertion_lines.is_empty());
        assert!(by("test_clean").skip_directives.is_empty());
    }

    #[test]
    fn decorated_test_is_extracted_once() {
        let src = r#"
import pytest

@pytest.mark.parametrize("x", (1, 2))
def test_parameterized(x):
    assert double(x) == x * 2

class TestThing:
    @pytest.mark.parametrize("x", (1, 2))
    def test_method(self, x):
        assert double(x) == x * 2
"#;
        let parsed = ParsedFile::parse(src, Language::Python).unwrap();
        let tests = parsed.extract_tests();
        let names: Vec<_> = tests.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["test_parameterized", "TestThing::test_method"],
            "{names:?}"
        );
    }

    #[test]
    fn recognizes_patch_object_target() {
        let src = r#"
from unittest.mock import patch

def test_uses_patch_object():
    with patch.object(calc, "compute", return_value=3):
        assert compute(1, 2) == 3
"#;
        let parsed = ParsedFile::parse(src, Language::Python).unwrap();
        let tests = parsed.extract_tests();
        let test = tests
            .iter()
            .find(|t| t.name == "test_uses_patch_object")
            .unwrap();
        assert!(
            test.mocks
                .iter()
                .any(|m| m.target == "compute" && m.kind == MockKind::Patch),
            "{:?}",
            test.mocks
        );
    }
}
