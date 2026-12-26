//! Language-neutral AST layer.
//!
//! Each grammar module lowers its syntax tree into the small IR defined here so
//! that the rule engine (`rules.rs`) and the mutator (`mutator.rs`) never need
//! grammar-specific knowledge at the decision level.

use anyhow::{anyhow, Result};
use serde::Serialize;
use std::ops::Range;
use std::path::Path;
use tree_sitter::{Node, Parser, Tree};

pub mod python;
pub mod rust;
pub mod typescript;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    TypeScript,
    Tsx,
    JavaScript,
    Python,
    Rust,
}

impl Language {
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "ts" | "mts" | "cts" => Some(Language::TypeScript),
            "tsx" => Some(Language::Tsx),
            "js" | "jsx" | "mjs" | "cjs" => Some(Language::JavaScript),
            "py" | "pyi" => Some(Language::Python),
            "rs" => Some(Language::Rust),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Language::TypeScript => "typescript",
            Language::Tsx => "tsx",
            Language::JavaScript => "javascript",
            Language::Python => "python",
            Language::Rust => "rust",
        }
    }

    /// Do these languages share one test runner and therefore one test-file
    /// scope? TypeScript, TSX and JavaScript are all run by the same
    /// Vitest/Jest process, so a TS mutant must include changed `.tsx` tests.
    pub fn shares_runner(self, other: Self) -> bool {
        let js = |l: Language| {
            matches!(
                l,
                Language::TypeScript | Language::Tsx | Language::JavaScript
            )
        };
        self == other || (js(self) && js(other))
    }

    pub fn grammar(self) -> tree_sitter::Language {
        match self {
            Language::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
            Language::Python => tree_sitter_python::LANGUAGE.into(),
            Language::Rust => tree_sitter_rust::LANGUAGE.into(),
        }
    }
}

pub struct ParsedFile {
    pub language: Language,
    pub source: String,
    pub tree: Tree,
    line_starts: Vec<usize>,
}

impl ParsedFile {
    pub fn parse(source: &str, language: Language) -> Result<Self> {
        let mut parser = Parser::new();
        parser
            .set_language(&language.grammar())
            .map_err(|e| anyhow!("failed to load {} grammar: {e}", language.name()))?;
        let tree = parser.parse(source, None).ok_or_else(|| {
            anyhow!(
                "tree-sitter produced no tree for {} source",
                language.name()
            )
        })?;
        Ok(Self {
            language,
            source: source.to_string(),
            tree,
            line_starts: line_starts(source),
        })
    }

    pub fn root(&self) -> Node<'_> {
        self.tree.root_node()
    }

    pub fn bytes(&self) -> &[u8] {
        self.source.as_bytes()
    }

    pub fn byte_range_for_lines(&self, start_line: usize, end_line: usize) -> Range<usize> {
        byte_range_for_lines(&self.source, &self.line_starts, start_line, end_line)
    }

    pub fn line_start(&self, line: usize) -> Option<usize> {
        self.line_starts.get(line.saturating_sub(1)).copied()
    }

    pub fn extract_tests(&self) -> Vec<TestFn> {
        match self.language {
            Language::TypeScript | Language::Tsx | Language::JavaScript => {
                typescript::extract_tests(self)
            }
            Language::Python => python::extract_tests(self),
            Language::Rust => rust::extract_tests(self),
        }
    }

    pub fn extract_functions(&self) -> Vec<FunctionSpan> {
        match self.language {
            Language::TypeScript | Language::Tsx | Language::JavaScript => {
                typescript::extract_functions(self)
            }
            Language::Python => python::extract_functions(self),
            Language::Rust => rust::extract_functions(self),
        }
    }
}

pub fn line_starts(source: &str) -> Vec<usize> {
    let mut starts = vec![0usize];
    for (i, b) in source.bytes().enumerate() {
        if b == b'\n' {
            starts.push(i + 1);
        }
    }
    starts
}

pub fn byte_range_for_lines(
    source: &str,
    starts: &[usize],
    start_line: usize,
    end_line: usize,
) -> Range<usize> {
    let start = starts
        .get(start_line.saturating_sub(1))
        .copied()
        .unwrap_or(source.len());
    // `end_line` is 1-based and inclusive: the exclusive byte end is the start
    // of the following line.
    let end = starts
        .get(end_line)
        .copied()
        .unwrap_or(source.len())
        .min(source.len());
    start.min(end)..end
}

pub fn text<'a>(node: Node<'_>, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or("")
}

pub fn start_line(node: Node<'_>) -> usize {
    node.start_position().row + 1
}

pub fn start_col(node: Node<'_>) -> usize {
    node.start_position().column + 1
}

pub fn end_line(node: Node<'_>) -> usize {
    node.end_position().row + 1
}

/// One assertion-like check found in a test body.
#[derive(Debug, Clone, Serialize)]
pub struct Assertion {
    pub kind: AssertionKind,
    pub matcher: String,
    pub line: usize,
    /// Normalized expected-value expression, when the assertion compares against one.
    pub expected: Option<String>,
    /// Whitespace-stripped raw expected expression (used for mirror checks on
    /// macros whose arguments are not parsed into expression nodes).
    pub expected_raw: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssertionKind {
    /// `toBeTruthy()`, `assertTrue(x)`, `assert!(b)`.
    Truthy,
    /// `toBeDefined()`, `is_some()`, `is not None`.
    Defined,
    /// Presence-only null checks, `is_null()`, `toBeNull()`.
    NoneCheck,
    /// `len(x) >= 0`, `toHaveLength(0)`-style vacuous length checks.
    LenNonNegative,
    /// `is_ok()` / `is_err()` / `toBeInstanceOf` style checks that never inspect a value.
    IsOk,
    /// Snapshot assertions (`toMatchSnapshot`, `toMatchInlineSnapshot`, insta).
    Snapshot,
    /// Error-only theater: `.not.toThrow()`, bare catch, no state assertion.
    NoThrow,
    /// `pytest.raises`, `assertRaises`, `#[should_panic]`, `toThrow`.
    Raises,
    /// A real equality assertion with an independent expected value.
    Equality,
    /// Any other real behavioral check.
    General,
}

impl AssertionKind {
    /// Kinds that never pin down a concrete value or behavior.
    pub fn is_weak(self) -> bool {
        matches!(
            self,
            AssertionKind::Truthy
                | AssertionKind::Defined
                | AssertionKind::NoneCheck
                | AssertionKind::LenNonNegative
                | AssertionKind::IsOk
                | AssertionKind::NoThrow
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Call {
    pub name: String,
    pub line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MockKind {
    /// `vi.mock("pkg")`, `jest.mock("pkg")`.
    Module,
    /// `vi.spyOn(obj, "fn")`.
    Spy,
    /// `vi.fn()`, `Mock()`, `MagicMock()`.
    FunctionMock,
    /// `mock.patch("pkg.fn")`, `monkeypatch.setattr(...)`.
    Patch,
}

#[derive(Debug, Clone, Serialize)]
pub struct Mock {
    pub target: String,
    pub line: usize,
    pub kind: MockKind,
}

/// A test case (or test block) lowered into language-neutral facts.
#[derive(Debug, Clone, Serialize)]
pub struct TestFn {
    pub name: String,
    pub start_line: usize,
    pub end_line: usize,
    pub assertions: Vec<Assertion>,
    pub calls: Vec<Call>,
    pub mocks: Vec<Mock>,
    /// A try/except (or try/catch) whose handler swallows the error.
    pub catch_only: bool,
    /// Lines of newly added inline snapshots / multi-line output blobs.
    pub snapshot_lines: Vec<usize>,
    /// Lines of tautological assertions (`expect(true).toBe(true)`, `x == x`).
    pub tautology_lines: Vec<usize>,
    /// Lines of assertions inside try/catch whose handler swallows the failure.
    pub swallowed_assertion_lines: Vec<usize>,
    /// Skip/focus/ignore directives: (line, directive text).
    pub skip_directives: Vec<(usize, String)>,
}

impl TestFn {
    pub fn is_empty(&self) -> bool {
        self.assertions.is_empty()
    }

    pub fn has_strong_assertion(&self) -> bool {
        self.assertions
            .iter()
            .any(|a| !a.kind.is_weak() && !matches!(a.kind, AssertionKind::Snapshot))
    }

    pub fn calls_named(&self, name: &str) -> bool {
        let short = name.rsplit("::").next().unwrap_or(name);
        self.calls
            .iter()
            .any(|c| c.name == name || c.name == short || c.name.ends_with(&format!(".{short}")))
    }

    /// Calls a project-local assertion helper (`assert_output(...)`,
    /// `assertSnapshot(...)`, `assert_valid()`)? These are assertions whose
    /// body the static pass cannot see, so PAR001 must not report "no
    /// assertion" when one is present.
    pub fn calls_assertion_helper(&self, extra: &[String]) -> bool {
        self.calls.iter().any(|c| {
            let last = c.name.rsplit('.').next().unwrap_or(c.name.as_str());
            if last.starts_with("assert_") || last == "assert" {
                return true;
            }
            let builtin = last
                .strip_prefix("assert")
                .and_then(|rest| rest.chars().next())
                .map(|c| c.is_ascii_uppercase())
                .unwrap_or(false);
            builtin
                || extra.iter().any(|p| {
                    crate::config::glob_match(p, last) || crate::config::glob_match(p, &c.name)
                })
        })
    }

    pub fn mocks_named(&self, name: &str) -> bool {
        let short = name.rsplit("::").next().unwrap_or(name);
        self.mocks.iter().any(|m| {
            m.target == name || m.target == short || m.target.ends_with(&format!(".{short}"))
        })
    }
}

/// A production function lowered into facts used for scoping and PAR004.
#[derive(Debug, Clone, Serialize)]
pub struct FunctionSpan {
    pub name: String,
    pub kind: String,
    pub start_line: usize,
    pub end_line: usize,
    pub is_test: bool,
    /// Normalized return expressions, used to detect mirrored oracles.
    pub returns: Vec<String>,
    /// Whitespace-stripped raw return expressions.
    pub raw_returns: Vec<String>,
    pub calls: Vec<String>,
}

impl FunctionSpan {
    pub fn short_name(&self) -> &str {
        self.name.rsplit("::").next().unwrap_or(&self.name)
    }

    pub fn contains_line(&self, line: usize) -> bool {
        self.start_line <= line && line <= self.end_line
    }

    pub fn overlaps(&self, added: &[usize]) -> bool {
        added.iter().any(|l| self.contains_line(*l))
    }
}

// ---------------------------------------------------------------------------
// Expression normalization
// ---------------------------------------------------------------------------

const COMMUTATIVE: &[&str] = &[
    "+", "*", "&&", "||", "and", "or", "==", "!=", "===", "!==", "&", "|", "^^",
];

/// Canonical, whitespace-free, prefix-form rendering of an expression.
///
/// Parentheses are erased, commutative operands are ordered, and numeric
/// underscores are stripped. Two expressions that compute the same thing in the
/// same way normalize identically even if formatted differently.
pub fn normalize(node: Node<'_>, src: &[u8]) -> String {
    normalize_inner(node, src)
}

fn normalize_inner(node: Node<'_>, src: &[u8]) -> String {
    let kind = node.kind();
    match kind {
        "parenthesized_expression" | "parenthesized" => {
            if let Some(inner) = node.named_child(0) {
                return normalize_inner(inner, src);
            }
        }
        _ => {}
    }

    // String literals are values, not expressions: normalize them to their
    // text. Otherwise every string becomes a `(string ...)` subtree whose
    // shared node-kind token makes unrelated literals look like mirrors.
    if matches!(
        kind,
        "string"
            | "string_literal"
            | "raw_string_literal"
            | "interpreted_string_literal"
            | "template_string"
    ) {
        return leaf(kind, text(node, src));
    }

    if let Some(op_node) = node.child_by_field_name("operator") {
        let op = text(op_node, src).trim().to_string();
        let mut left = node
            .child_by_field_name("left")
            .map(|n| normalize_inner(n, src))
            .unwrap_or_default();
        let mut right = node
            .child_by_field_name("right")
            .map(|n| normalize_inner(n, src))
            .unwrap_or_default();
        if !left.is_empty() && !right.is_empty() {
            if COMMUTATIVE.contains(&op.as_str()) && right < left {
                std::mem::swap(&mut left, &mut right);
            }
            return format!("({op} {left} {right})");
        }
        if let Some(arg) = node.child_by_field_name("argument") {
            return format!("({op} {})", normalize_inner(arg, src));
        }
        if let Some(arg) = node.named_child(0) {
            return format!("({op} {})", normalize_inner(arg, src));
        }
    }

    if matches!(kind, "unary_expression" | "unary_operator" | "not_operator") {
        if let Some(arg) = node
            .child_by_field_name("argument")
            .or_else(|| node.named_child(0))
        {
            let op = if kind == "not_operator" {
                "not".to_string()
            } else {
                node.child(0)
                    .map(|c| text(c, src).trim().to_string())
                    .unwrap_or_else(|| "!".to_string())
            };
            return format!("({op} {})", normalize_inner(arg, src));
        }
    }

    if matches!(
        kind,
        "call_expression" | "call" | "macro_invocation" | "method_invocation" | "method_call"
    ) {
        let func = node
            .child_by_field_name("function")
            .or_else(|| node.child_by_field_name("macro"))
            .or_else(|| node.child_by_field_name("method"))
            .map(|n| normalize_inner(n, src));
        let args = node
            .child_by_field_name("arguments")
            .or_else(|| node.child_by_field_name("parameters"))
            .map(|a| {
                (0..a.named_child_count())
                    .filter_map(|i| a.named_child(i as u32))
                    .filter(|c| !matches!(c.kind(), "comment"))
                    .map(|c| normalize_inner(c, src))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .unwrap_or_default();
        if let Some(f) = func {
            return format!("(call {f} {args})");
        }
    }

    if matches!(
        kind,
        "member_expression"
            | "attribute"
            | "field_expression"
            | "scoped_identifier"
            | "field_access"
            | "selector_expression"
    ) {
        let object = node
            .child_by_field_name("object")
            .or_else(|| node.child_by_field_name("value"))
            .or_else(|| node.child_by_field_name("left"));
        let property = node
            .child_by_field_name("property")
            .or_else(|| node.child_by_field_name("attribute"))
            .or_else(|| node.child_by_field_name("field"))
            .or_else(|| node.child_by_field_name("right"))
            .or_else(|| node.child_by_field_name("name"));
        if let (Some(o), Some(p)) = (object, property) {
            return format!(
                "(. {} {})",
                normalize_inner(o, src),
                normalize_inner(p, src)
            );
        }
    }

    if kind == "return_expression" || kind == "yield_expression" {
        if let Some(arg) = node.named_child(0) {
            return normalize_inner(arg, src);
        }
    }

    if node.named_child_count() == 0 {
        return leaf(tok(kind), text(node, src));
    }

    let parts: Vec<String> = (0..node.named_child_count())
        .filter_map(|i| node.named_child(i as u32))
        .filter(|c| !matches!(c.kind(), "comment"))
        .map(|c| normalize_inner(c, src))
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        leaf(tok(kind), text(node, src))
    } else {
        format!("({kind} {})", parts.join(" "))
    }
}

fn tok(kind: &str) -> &str {
    kind
}

fn leaf(_kind: &str, raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return String::new();
    }
    // Keep string literals but erase insignificant whitespace so multi-line
    // literals still compare structurally.
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"'))
            || (t.starts_with('\'') && t.ends_with('\''))
            || (t.starts_with('`') && t.ends_with('`')))
    {
        let inner: String = t[1..t.len() - 1]
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        return format!("\"{inner}\"");
    }
    if t.chars()
        .next()
        .map(|c| c.is_ascii_digit())
        .unwrap_or(false)
    {
        return t.replace('_', "");
    }
    t.to_string()
}

/// Does this normalized expression carry real information (an operator, call,
/// or member access) rather than just a literal identifier?
pub fn is_nontrivial(expr: &str) -> bool {
    let structural = expr.len() >= 6 && (expr.contains("(call ") || expr.starts_with('('));
    let has_operator = expr.chars().any(|c| {
        matches!(
            c,
            '+' | '-' | '*' | '/' | '%' | '<' | '>' | '=' | '!' | '&' | '|'
        )
    });
    structural || has_operator
}

/// Identifier-ish tokens of a normalized expression (lowercased, deduped).
pub fn identifiers(expr: &str) -> Vec<String> {
    let mut out: Vec<String> = expr
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
        .filter(|s| {
            !s.is_empty()
                && !s.chars().next().unwrap().is_ascii_digit()
                && !matches!(
                    *s,
                    "call"
                        | "true"
                        | "false"
                        | "null"
                        | "None"
                        | "nil"
                        | "self"
                        | "this"
                        | "undefined"
                )
        })
        .map(|s| s.trim_matches(':').to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whitespace-stripped flat form, for comparing raw expression text.
pub fn flatten(raw: &str) -> String {
    raw.chars().filter(|c| !c.is_whitespace()).collect()
}

/// Heuristic independent-oracle check: are two normalized expressions mirror
/// images of each other (same shape and shared identifiers)?
pub fn mirrors(expected: &str, production: &str) -> bool {
    if expected == production {
        return is_nontrivial(expected);
    }
    if is_nontrivial(expected) && flatten(expected) == flatten(production) {
        return true;
    }
    let e_ids = identifiers(expected);
    let p_ids = identifiers(production);
    if e_ids.is_empty() || p_ids.is_empty() {
        return false;
    }
    let shared = e_ids.iter().filter(|i| p_ids.contains(i)).count();
    let ratio = shared as f64 / e_ids.len().max(p_ids.len()) as f64;
    // Same operator skeleton after erasing identifiers.
    let skeleton = |s: &str| -> String {
        let mut result = String::new();
        let mut in_ident = false;
        for c in s.chars() {
            if c.is_alphanumeric() || c == '_' {
                if !in_ident {
                    result.push('#');
                    in_ident = true;
                }
            } else {
                in_ident = false;
                result.push(c);
            }
        }
        result.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    skeleton(expected) == skeleton(production) && ratio >= 0.5 && is_nontrivial(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn norm(lang: Language, src: &str, find: &str) -> String {
        let parsed = ParsedFile::parse(src, lang).unwrap();
        let mut stack = vec![parsed.root()];
        while let Some(node) = stack.pop() {
            if text(node, parsed.bytes()) == find {
                return normalize(node, parsed.bytes());
            }
            for i in (0..node.named_child_count()).rev() {
                if let Some(c) = node.named_child(i as u32) {
                    stack.push(c);
                }
            }
        }
        panic!("not found: {find}");
    }

    #[test]
    fn normalizes_commutative_and_formatting() {
        let a = norm(Language::TypeScript, "const x = a + b * 2;", "a + b * 2");
        let b = norm(
            Language::TypeScript,
            "const x = (b * 2) + a;",
            "(b * 2) + a",
        );
        assert_eq!(a, b);
    }

    #[test]
    fn normalization_keeps_non_commutative_order() {
        let a = norm(Language::Rust, "fn f(){ let x = a - b; }", "a - b");
        let b = norm(Language::Rust, "fn f(){ let x = b - a; }", "b - a");
        assert_ne!(a, b);
    }

    #[test]
    fn assertion_helpers_are_recognized() {
        let mut test = TestFn {
            name: "t".into(),
            start_line: 1,
            end_line: 2,
            assertions: vec![],
            calls: vec![],
            mocks: vec![],
            catch_only: false,
            snapshot_lines: vec![],
            tautology_lines: vec![],
            swallowed_assertion_lines: vec![],
            skip_directives: vec![],
        };
        test.calls.push(Call {
            name: "assert_output".into(),
            line: 2,
        });
        assert!(test.calls_assertion_helper(&[]));
        test.calls[0].name = "assertSameSnapshot".into();
        assert!(test.calls_assertion_helper(&[]));
        test.calls[0].name = "assertionHelperThatIsNotAnAssert".into();
        assert!(!test.calls_assertion_helper(&[]));
        test.calls[0].name = "compute".into();
        assert!(!test.calls_assertion_helper(&[]));
        test.calls[0].name = "verifyOutput".into();
        assert!(!test.calls_assertion_helper(&[]));
        assert!(test.calls_assertion_helper(&["verify*".to_string()]));
    }

    #[test]
    fn js_family_shares_a_runner() {
        assert!(Language::TypeScript.shares_runner(Language::Tsx));
        assert!(Language::Tsx.shares_runner(Language::JavaScript));
        assert!(!Language::TypeScript.shares_runner(Language::Python));
        assert!(Language::Rust.shares_runner(Language::Rust));
    }

    #[test]
    fn distinct_string_literals_do_not_mirror() {
        let mocked = norm(Language::Python, "x = \"mocked\"", "\"mocked\"");
        let negative = norm(Language::Python, "x = \"negative\"", "\"negative\"");
        assert_eq!(mocked, "\"mocked\"");
        assert!(!mirrors(&mocked, &negative));

        let ts = norm(Language::TypeScript, "const x = \"mocked\";", "\"mocked\"");
        assert_eq!(ts, "\"mocked\"");
        let rust = norm(
            Language::Rust,
            "fn f(){ let x = \"mocked\"; }",
            "\"mocked\"",
        );
        assert_eq!(rust, "\"mocked\"");
    }

    #[test]
    fn mirror_detection() {
        assert!(mirrors(
            "(+ (* price quantity) tax)",
            "(+ (* price quantity) tax)"
        ));
        assert!(mirrors(
            "(+ (* price quantity) tax)",
            "(+ (* price qty) tax)"
        ));
        assert!(!mirrors("(= 42)", "(+ (* price quantity) tax)"));
    }
}
