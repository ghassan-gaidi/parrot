//! Rust (`cargo test`) extraction.

use super::*;
use tree_sitter::Node;

pub fn extract_tests(file: &ParsedFile) -> Vec<TestFn> {
    let src = file.bytes();
    let mut helpers = std::collections::BTreeSet::new();
    collect_assertion_helpers(file.root(), src, &mut helpers);
    let mut out = Vec::new();
    collect_tests(file.root(), src, &helpers, &mut out);
    out
}

/// Same-file helper functions whose body contains an assert macro. A test
/// that calls one of them asserts through the helper, even when the helper is
/// not named `assert*` (for example `assert(...)` or `case(...)`).
fn collect_assertion_helpers(
    node: Node<'_>,
    src: &[u8],
    out: &mut std::collections::BTreeSet<String>,
) {
    let mut defs: Vec<(String, bool, std::collections::BTreeSet<String>)> = Vec::new();
    gather_functions(node, src, &mut defs);
    loop {
        let mut changed = false;
        for (name, has_assert, calls) in &defs {
            if out.contains(name) {
                continue;
            }
            let reaches_assert = *has_assert || calls.iter().any(|c| out.contains(c));
            if reaches_assert {
                out.insert(name.clone());
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn gather_functions(
    node: Node<'_>,
    src: &[u8],
    defs: &mut Vec<(String, bool, std::collections::BTreeSet<String>)>,
) {
    if node.kind() == "function_item" {
        let body = text(node, src);
        let has_assert = [
            "assert!",
            "assert_eq!",
            "assert_ne!",
            "debug_assert",
            "assert_matches!",
            "assert_str!",
        ]
        .iter()
        .any(|m| body.contains(m));
        if let Some(name) = node.child_by_field_name("name") {
            let mut calls = std::collections::BTreeSet::new();
            collect_called_names(node, src, &mut calls);
            defs.push((text(name, src).trim().to_string(), has_assert, calls));
        }
    }
    for i in 0..node.named_child_count() {
        if let Some(child) = node.named_child(i as u32) {
            gather_functions(child, src, defs);
        }
    }
}

fn collect_called_names(
    node: Node<'_>,
    src: &[u8],
    calls: &mut std::collections::BTreeSet<String>,
) {
    if node.kind() == "call_expression" {
        if let Some(func) = node.child_by_field_name("function") {
            let t = text(func, src).trim();
            let last = t.rsplit("::").next().unwrap_or(t);
            let last = last.rsplit('.').next().unwrap_or(last);
            calls.insert(last.trim().to_string());
        }
    }
    for i in 0..node.named_child_count() {
        if let Some(child) = node.named_child(i as u32) {
            collect_called_names(child, src, calls);
        }
    }
}

/// Only attributes such as `#[test]`, `#[tokio::test]`, `#[rstest]` mark a
/// test; `#[cfg(test)]` enables test-only code and does not.
fn is_test_attribute(attr: &str) -> bool {
    let inner = attr
        .trim()
        .trim_start_matches("#[")
        .trim_end_matches(']')
        .trim();
    let head = inner.split('(').next().unwrap_or(inner).trim();
    let last = head.rsplit("::").next().unwrap_or(head).trim();
    matches!(last, "test" | "rstest" | "quickcheck" | "proptest")
}

fn collect_tests(
    node: Node<'_>,
    src: &[u8],
    helpers: &std::collections::BTreeSet<String>,
    out: &mut Vec<TestFn>,
) {
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        if child.kind() == "function_item" {
            let attrs = attributes(child, src);
            let is_test = attrs.iter().any(|(_, a)| is_test_attribute(a));
            if is_test {
                let name = function_name(child, src);
                let mut acc = Acc::default();
                let mut has_should_panic = false;
                let mut pins_message = false;
                for (line, a) in &attrs {
                    if a.contains("should_panic") {
                        has_should_panic = true;
                        // `#[should_panic(expected = "...")]` pins the panic
                        // message, so it is a real behavioral assertion.
                        pins_message = a.contains("expected");
                    }
                    if a.contains("ignore") {
                        acc.skip_directives.push((*line, a.trim().to_string()));
                    }
                }
                if let Some(body) = child.child_by_field_name("body") {
                    collect(body, src, &mut acc);
                }
                // Mark calls to same-file assertion helpers so PAR001 knows
                // the test asserts through them. The `assert_` prefix is the
                // existing helper convention in `calls_assertion_helper`.
                let helper_calls: Vec<String> = acc
                    .calls
                    .iter()
                    .filter(|c| helpers.contains(&c.name))
                    .map(|c| c.name.clone())
                    .collect();
                for name in helper_calls {
                    acc.calls.push(Call {
                        name: format!("assert_{name}"),
                        line: 0,
                    });
                }
                if has_should_panic {
                    acc.assertions.push(Assertion {
                        kind: if pins_message {
                            AssertionKind::General
                        } else {
                            AssertionKind::Raises
                        },
                        matcher: if pins_message {
                            "should_panic(expected)".into()
                        } else {
                            "should_panic".into()
                        },
                        line: start_line(child),
                        expected: None,
                        expected_raw: None,
                    });
                }
                out.push(TestFn {
                    name,
                    start_line: start_line(child),
                    end_line: end_line(child),
                    assertions: acc.assertions,
                    calls: acc.calls,
                    mocks: acc.mocks,
                    catch_only: acc.catch_only,
                    snapshot_lines: acc.snapshot_lines,
                    tautology_lines: acc.tautology_lines,
                    swallowed_assertion_lines: acc.swallowed_assertion_lines,
                    skip_directives: acc.skip_directives,
                });
            }
        }
        collect_tests(child, src, helpers, out);
    }
}

fn attributes(func: Node<'_>, src: &[u8]) -> Vec<(usize, String)> {
    let mut attrs = Vec::new();
    let mut current = func.prev_named_sibling();
    while let Some(node) = current {
        if node.kind() == "attribute_item" {
            attrs.push((start_line(node), text(node, src).to_string()));
        } else if node.kind() != "line_comment" {
            break;
        }
        current = node.prev_named_sibling();
    }
    attrs
}

fn function_name(func: Node<'_>, src: &[u8]) -> String {
    let base = func
        .child_by_field_name("name")
        .map(|n| text(n, src).to_string())
        .unwrap_or_else(|| "<anonymous>".into());
    let mut parts = vec![base];
    let mut current = func.parent();
    while let Some(p) = current {
        if p.kind() == "mod_item" {
            if let Some(n) = p.child_by_field_name("name") {
                parts.insert(0, text(n, src).to_string());
            }
        } else if p.kind() == "impl_item" {
            if let Some(t) = p.child_by_field_name("type") {
                parts.insert(0, text(t, src).to_string());
            }
        }
        current = p.parent();
    }
    parts.join("::")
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
        "macro_invocation" => inspect_macro(node, src, acc),
        "call_expression" => inspect_call(node, src, acc),
        _ => {}
    }
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        if child.kind() == "function_item" && child.id() != node.id() {
            continue;
        }
        collect(child, src, acc);
    }
}

fn macro_name(node: Node<'_>, src: &[u8]) -> String {
    node.child_by_field_name("macro")
        .map(|n| text(n, src).trim().to_string())
        .unwrap_or_default()
        .rsplit("::")
        .next()
        .unwrap_or_default()
        .to_string()
}

fn macro_args(node: Node<'_>, src: &[u8]) -> Vec<String> {
    // tree-sitter-rust exposes macro contents as a token tree; split the raw
    // text on top-level commas so arguments stay usable without expression
    // nodes.
    let Some(tree) = node.child_by_field_name("token_tree").or_else(|| {
        (0..node.named_child_count())
            .filter_map(|i| node.named_child(i as u32))
            .find(|n| n.kind() == "token_tree")
    }) else {
        return Vec::new();
    };
    let body = text(tree, src);
    let inner = body
        .trim()
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .unwrap_or(body.trim());
    split_top_level(inner)
}

fn split_top_level(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut current = String::new();
    let mut in_string = false;
    let mut escape = false;
    for c in input.chars() {
        if in_string {
            current.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                current.push(c);
            }
            '(' | '[' | '{' => {
                depth += 1;
                current.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                current.push(c);
            }
            ',' if depth == 0 => {
                out.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

fn inspect_macro(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let name = macro_name(node, src);
    let line = start_line(node);
    let args = macro_args(node, src);
    let first = args.first().cloned().unwrap_or_default();
    let raw_arg = |idx: usize| args.get(idx).cloned().unwrap_or_default();
    let (kind, expected, expected_raw): (Option<AssertionKind>, Option<String>, Option<String>) =
        match name.as_str() {
            "assert" => {
                let (kind, exp) = classify_condition_text(&first);
                (Some(kind), exp, None)
            }
            "debug_assert" => (Some(AssertionKind::Truthy), None, None),
            "assert_eq" | "debug_assert_eq" => (
                Some(AssertionKind::Equality),
                Some(normalize_flat(&raw_arg(1))),
                Some(flatten(&raw_arg(1))),
            ),
            "assert_ne" | "debug_assert_ne" => (Some(AssertionKind::General), None, None),
            "matches" => (Some(AssertionKind::General), None, None),
            "assert_snapshot"
            | "assert_debug_snapshot"
            | "assert_json_snapshot"
            | "assert_yaml_snapshot"
            | "assert_csv_snapshot"
            | "assert_compact_debug_snapshot" => (Some(AssertionKind::Snapshot), None, None),
            "fail" | "panic" => (Some(AssertionKind::Raises), None, None),
            _ => (None, None, None),
        };

    // Tautologies that can never fail.
    match name.as_str() {
        "assert" | "debug_assert" => {
            let cond = first.trim();
            let mut taut = cond == "true";
            if let Some((left, right)) = cond.split_once("==") {
                let l = flatten(left);
                let r = flatten(right);
                if !l.is_empty() && l == r {
                    taut = true;
                }
            }
            if taut {
                acc.tautology_lines.push(line);
            }
        }
        "assert_eq" | "debug_assert_eq" => {
            let l = flatten(&raw_arg(0));
            let r = flatten(&raw_arg(1));
            if !l.is_empty() && l == r {
                acc.tautology_lines.push(line);
            }
        }
        _ => {}
    }

    if let Some(kind) = kind {
        if kind == AssertionKind::Snapshot {
            acc.snapshot_lines.push(line);
        }
        acc.assertions.push(Assertion {
            kind,
            matcher: format!("{name}!"),
            line,
            expected,
            expected_raw,
        });
    }

    // Expressions inside macro token trees are not parsed into nodes, so
    // recover call-like identifiers (e.g. `assert_eq!(add(a, b), ...)`)
    // textually for mock/call correlation in the rules.
    for arg in &args {
        for call in calls_in_text(arg) {
            acc.calls.push(Call { name: call, line });
        }
    }
}

fn calls_in_text(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    for (i, c) in text.char_indices() {
        if c != '(' {
            continue;
        }
        let mut j = i;
        while j > 0 && bytes[j - 1].is_ascii_whitespace() {
            j -= 1;
        }
        let end = j;
        while j > 0 {
            let b = bytes[j - 1];
            if b.is_ascii_alphanumeric() || b == b'_' || b == b':' {
                j -= 1;
            } else {
                break;
            }
        }
        let name = &text[j..end];
        let short = name.rsplit("::").next().unwrap_or(name);
        if !short.is_empty()
            && short
                .chars()
                .next()
                .map(|c| c.is_alphabetic())
                .unwrap_or(false)
            && !matches!(
                short,
                "assert"
                    | "assert_eq"
                    | "assert_ne"
                    | "debug_assert"
                    | "debug_assert_eq"
                    | "debug_assert_ne"
                    | "matches"
                    | "panic"
                    | "format"
                    | "vec"
                    | "Some"
                    | "Ok"
                    | "Err"
                    | "if"
                    | "while"
                    | "for"
                    | "match"
            )
        {
            out.push(short.to_string());
        }
    }
    out
}

fn classify_condition_text(cond: &str) -> (AssertionKind, Option<String>) {
    let c = cond.trim();
    if c.contains(".is_some()") || c.contains(".is_none()") {
        return (AssertionKind::Defined, None);
    }
    if c.contains(".is_ok()") || c.contains(".is_err()") {
        return (AssertionKind::IsOk, None);
    }
    if (c.contains("len()") || c.contains(".len("))
        && (c.contains(">= 0") || c.contains("> 0") || c.contains("!= 0"))
        && c.contains("len")
    {
        return (AssertionKind::LenNonNegative, None);
    }
    if let Some((left, right)) = c.split_once("==") {
        if !left.contains('!') && !right.contains('!') {
            let rhs = right.trim();
            if rhs != "true" && rhs != "false" {
                return (AssertionKind::Equality, Some(normalize_flat(rhs)));
            }
        }
    }
    if c.contains("matches!") {
        return (AssertionKind::General, None);
    }
    if c.contains(".contains(")
        || c.contains(".is_empty()")
        || c.contains(".starts_with(")
        || c.contains(".ends_with(")
    {
        return (AssertionKind::General, None);
    }
    if c == "true" || c == "false" {
        return (AssertionKind::Truthy, None);
    }
    // `x == true`, `x == false`, `x != true`, `x != false` are truthiness-only
    // checks, not value comparisons.
    let compact: String = c.chars().filter(|ch| !ch.is_whitespace()).collect();
    let compares_bool = ["==true", "==false", "!=true", "!=false"]
        .iter()
        .any(|p| compact.contains(p));
    if c.contains("<")
        || c.contains(">")
        || (c.contains("!=") && !compares_bool)
        || c.contains(".contains(")
    {
        return (AssertionKind::General, None);
    }
    // A predicate call or compound boolean expression checks real behavior,
    // not just existence (`assert!(is_valid(input))`, `assert!(a && b)`).
    if !compares_bool && (c.contains("&&") || c.contains("||") || c.contains('(')) {
        return (AssertionKind::General, None);
    }
    (AssertionKind::Truthy, None)
}

fn inspect_call(node: Node<'_>, src: &[u8], acc: &mut Acc) {
    let Some(func) = node.child_by_field_name("function") else {
        return;
    };
    let ftext = text(func, src).trim().to_string();
    let last = ftext.rsplit('.').next().unwrap_or(&ftext).to_string();

    // mockall-style mock construction / expectations
    let is_mock = (last == "new" && ftext.contains("Mock"))
        || (last.starts_with("expect_") && ftext.contains("mock"));
    if is_mock {
        acc.mocks.push(Mock {
            target: ftext.clone(),
            line: start_line(node),
            kind: MockKind::FunctionMock,
        });
    }

    if !last.is_empty() && !IGNORED.contains(&last.as_str()) {
        acc.calls.push(Call {
            name: last,
            line: start_line(node),
        });
    }
}

const IGNORED: &[&str] = &[
    "new",
    "clone",
    "unwrap",
    "expect",
    "to_string",
    "to_owned",
    "as_str",
    "iter",
    "collect",
    "into",
    "len",
    "is_empty",
    "is_some",
    "is_none",
    "is_ok",
    "is_err",
];

pub fn flatten(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_whitespace()).collect()
}

fn normalize_flat(raw: &str) -> String {
    flatten(raw)
        .chars()
        .filter(|c| !matches!(c, '(' | ')'))
        .collect()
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

/// Is a `#[cfg(test)]` attribute (not `#[cfg(feature = "testing")]` or similar)?
fn is_cfg_test_attribute(attr: &str) -> bool {
    let inner = attr
        .trim()
        .trim_start_matches("#[")
        .trim_end_matches(']')
        .trim();
    let Some(rest) = inner.strip_prefix("cfg(") else {
        return false;
    };
    rest.trim_end_matches(')')
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| word == "test")
}

/// Is this function nested in a module or impl block marked `#[cfg(test)]`?
fn enclosed_in_cfg_test(node: Node<'_>, src: &[u8]) -> bool {
    let mut current = node.parent();
    while let Some(parent) = current {
        if matches!(parent.kind(), "mod_item" | "impl_item")
            && attributes(parent, src)
                .iter()
                .any(|(_, a)| is_cfg_test_attribute(a))
        {
            return true;
        }
        current = parent.parent();
    }
    false
}

fn collect_functions(node: Node<'_>, src: &[u8], out: &mut Vec<FunctionSpan>) {
    for i in 0..node.named_child_count() {
        let Some(child) = node.named_child(i as u32) else {
            continue;
        };
        if child.kind() == "function_item" {
            let attrs = attributes(child, src);
            // Only real test markers, or an enclosing `#[cfg(test)]` module,
            // make a function test-only. A blanket "contains test" check also
            // matched `#[cfg(feature = "testing")]` and hid production code
            // from mutation and PAR003/PAR004/PAR011.
            let is_test =
                attrs.iter().any(|(_, a)| is_test_attribute(a)) || enclosed_in_cfg_test(child, src);
            if let Some(body) = child.child_by_field_name("body") {
                let mut returns = Vec::new();
                let mut raw_returns = Vec::new();
                let mut calls = Vec::new();
                walk_returns(body, src, &mut returns, &mut raw_returns, &mut calls);
                if let Some(tail) = tail_expression(body, src) {
                    returns.push(normalize(tail, src));
                    raw_returns.push(flatten(text(tail, src)));
                }
                returns.sort();
                returns.dedup();
                raw_returns.sort();
                raw_returns.dedup();
                out.push(FunctionSpan {
                    name: function_name(child, src),
                    kind: "function".into(),
                    start_line: start_line(child),
                    end_line: end_line(child),
                    is_test,
                    returns,
                    raw_returns,
                    calls,
                });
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
            "return_expression" => {
                if let Some(arg) = child.named_child(0) {
                    returns.push(normalize(arg, src));
                    raw_returns.push(flatten(text(arg, src)));
                }
            }
            "call_expression" | "macro_invocation" => {
                let n = if child.kind() == "call_expression" {
                    child
                        .child_by_field_name("function")
                        .map(|f| {
                            let t = text(f, src).trim();
                            t.rsplit('.').next().unwrap_or(t).to_string()
                        })
                        .unwrap_or_default()
                } else {
                    macro_name(child, src)
                };
                if !n.is_empty() {
                    calls.push(n);
                }
            }
            "function_item" => continue,
            _ => {}
        }
        walk_returns(child, src, returns, raw_returns, calls);
    }
}

fn tail_expression<'a>(body: Node<'a>, _src: &[u8]) -> Option<Node<'a>> {
    for i in (0..body.named_child_count()).rev() {
        let node = body.named_child(i as u32)?;
        if matches!(node.kind(), "line_comment" | "block_comment") {
            continue;
        }
        let kind = node.kind();
        if kind.ends_with("_expression")
            || kind == "call_expression"
            || kind == "identifier"
            || kind == "if_expression"
            || kind == "match_expression"
            || kind == "block"
        {
            return Some(node);
        }
        return None;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_cfg_test_and_feature_gated_functions() {
        let src = r#"
#[cfg(feature = "testing")]
pub fn gated_by_feature() -> i32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_helper() -> i32 {
        2
    }

    #[test]
    fn works() {
        assert_eq!(gated_by_feature(), 1);
    }
}
"#;
        let parsed = ParsedFile::parse(src, Language::Rust).unwrap();
        let funcs = parsed.extract_functions();
        let by = |name: &str| funcs.iter().find(|f| f.name == name).unwrap();
        assert!(
            !by("gated_by_feature").is_test,
            "a feature-gated production function is not a test"
        );
        assert!(
            by("tests::local_helper").is_test,
            "a helper inside a #[cfg(test)] module is test-only code"
        );
        assert!(by("tests::works").is_test);
    }

    #[test]
    fn predicate_calls_are_stronger_than_truthiness() {
        for cond in ["is_valid(input)", "a && b", "a || b", "!is_empty(x)"] {
            assert_eq!(
                classify_condition_text(cond).0,
                AssertionKind::General,
                "{cond}"
            );
        }
        for cond in ["flag", "ok == true", "ok != false"] {
            assert_eq!(
                classify_condition_text(cond).0,
                AssertionKind::Truthy,
                "{cond}"
            );
        }
        assert_eq!(
            classify_condition_text("found.is_some()").0,
            AssertionKind::Defined
        );
        assert_eq!(
            classify_condition_text("result.is_ok()").0,
            AssertionKind::IsOk
        );
    }

    #[test]
    fn detects_tautology_and_ignore_directive() {
        let src = r#"
#[test]
fn tautology() {
    assert_eq!(add(1, 2), add(1, 2));
    assert!(true);
}

#[test]
#[ignore]
fn skipped() {
    assert_eq!(add(1, 2), 3);
}

#[test]
fn clean() {
    assert_eq!(add(1, 2), 3);
}
"#;
        let parsed = ParsedFile::parse(src, Language::Rust).unwrap();
        let tests = parsed.extract_tests();
        let by = |name: &str| tests.iter().find(|t| t.name == name).unwrap();
        assert_eq!(by("tautology").tautology_lines.len(), 2);
        assert!(!by("skipped").skip_directives.is_empty());
        assert!(by("clean").tautology_lines.is_empty());
        assert!(by("clean").skip_directives.is_empty());
    }
}
