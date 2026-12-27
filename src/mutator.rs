//! Stage 2: diff-scoped mutant generation.
//!
//! Mutants are only emitted for operators that sit on added/changed lines and
//! inside changed production functions. Each mutant records the exact byte
//! range and replacement so the runner can apply/restore it without re-parsing.

use crate::ast::{self, FunctionSpan, Language, ParsedFile};
use serde::Serialize;
use std::path::{Path, PathBuf};
use tree_sitter::Node;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Operator {
    #[serde(rename = "MUT_GUARD_DELETE")]
    GuardDelete,
    #[serde(rename = "MUT_BOUNDARY")]
    Boundary,
    #[serde(rename = "MUT_COND_INVERT")]
    CondInvert,
    #[serde(rename = "MUT_RETURN_ZERO")]
    ReturnZero,
    #[serde(rename = "MUT_ARITH")]
    Arith,
    #[serde(rename = "MUT_BOOL_FLIP")]
    BoolFlip,
    #[serde(rename = "MUT_EMPTY_STRING")]
    EmptyString,
}

impl Operator {
    pub fn as_str(self) -> &'static str {
        match self {
            Operator::GuardDelete => "MUT_GUARD_DELETE",
            Operator::Boundary => "MUT_BOUNDARY",
            Operator::CondInvert => "MUT_COND_INVERT",
            Operator::ReturnZero => "MUT_RETURN_ZERO",
            Operator::Arith => "MUT_ARITH",
            Operator::BoolFlip => "MUT_BOOL_FLIP",
            Operator::EmptyString => "MUT_EMPTY_STRING",
        }
    }

    pub fn priority(self) -> u8 {
        match self {
            Operator::GuardDelete => 0,
            Operator::Boundary => 1,
            Operator::CondInvert => 2,
            Operator::Arith => 3,
            Operator::ReturnZero => 4,
            Operator::BoolFlip => 5,
            Operator::EmptyString => 6,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Mutant {
    pub id: String,
    pub file: String,
    #[serde(skip)]
    pub path: PathBuf,
    pub line: usize,
    pub operator: Operator,
    pub function: String,
    pub description: String,
    pub original: String,
    pub replacement: String,
    #[serde(skip)]
    pub start_byte: usize,
    #[serde(skip)]
    pub end_byte: usize,
    #[serde(skip)]
    pub line_text: String,
}

impl Mutant {
    pub fn apply(&self, source: &str) -> String {
        let start = self.start_byte.min(source.len());
        let end = self.end_byte.min(source.len()).max(start);
        format!("{}{}{}", &source[..start], self.replacement, &source[end..])
    }

    pub fn diff(&self) -> String {
        // Multi-line expressions (object literals, blocks, chained calls) do
        // not appear verbatim in `line_text`, so rewriting the first line
        // would print an unchanged `-`/`+` pair. Show the expression instead.
        let multiline = !self.original.is_empty() && !self.line_text.contains(&self.original);
        let (removed, added) = if self.original.is_empty() {
            (self.line_text.clone(), self.line_text.clone())
        } else if multiline {
            (self.original.clone(), self.replacement.clone())
        } else {
            (
                self.line_text.clone(),
                self.line_text
                    .replacen(&self.original, &self.replacement, 1),
            )
        };
        let removed = removed
            .lines()
            .map(|l| format!("-{l}"))
            .collect::<Vec<_>>()
            .join("\n");
        let added = added
            .lines()
            .map(|l| format!("+{l}"))
            .collect::<Vec<_>>()
            .join("\n");
        let label = if multiline { " (expression)" } else { "" };
        format!(
            "--- a/{file}\n+++ b/{file}\n@@ line {line}{label} @@\n{removed}\n{added}",
            file = self.file,
            line = self.line,
        )
    }
}

struct Gen<'a> {
    file: &'a ParsedFile,
    path: &'a Path,
    added: &'a [usize],
    functions: &'a [FunctionSpan],
    out: Vec<Mutant>,
}

pub fn generate(
    file: &ParsedFile,
    path: &Path,
    added: &[usize],
    functions: &[FunctionSpan],
) -> Vec<Mutant> {
    let mut gen = Gen {
        file,
        path,
        added,
        functions,
        out: Vec::new(),
    };
    gen.visit(file.root());
    let mut mutants = gen.out;
    mutants.sort_by(|a, b| {
        (a.operator.priority(), a.start_byte, &a.replacement).cmp(&(
            b.operator.priority(),
            b.start_byte,
            &b.replacement,
        ))
    });
    mutants.dedup_by(|a, b| {
        a.start_byte == b.start_byte && a.end_byte == b.end_byte && a.replacement == b.replacement
    });
    // Only keep mutants whose mutated file still parses. This drops provable
    // no-ops like turning a token into invalid syntax, which would otherwise
    // show up as trivially "killed" by every test run.
    let source = file.source.clone();
    mutants.retain(|m| ParsedFile::parse(&m.apply(&source), file.language).is_ok());
    mutants
}

impl Gen<'_> {
    fn src(&self) -> &[u8] {
        self.file.bytes()
    }

    fn encloses_added(&self, node: Node<'_>) -> bool {
        let start = ast::start_line(node);
        let end = ast::end_line(node);
        self.added.iter().any(|l| *l >= start && *l <= end)
    }

    fn enclosing_function(&self, line: usize) -> Option<&FunctionSpan> {
        self.functions
            .iter()
            .filter(|f| !f.is_test && f.contains_line(line))
            .min_by_key(|f| f.end_line.saturating_sub(f.start_line))
    }

    fn push(
        &mut self,
        node: Node<'_>,
        operator: Operator,
        range: (usize, usize),
        original: String,
        replacement: String,
        description: String,
    ) {
        if original.trim() == replacement.trim() || original.is_empty() {
            return;
        }
        let line = ast::start_line(node);
        let Some(func) = self.enclosing_function(line) else {
            return;
        };
        let line_text = self
            .file
            .source
            .lines()
            .nth(line.saturating_sub(1))
            .unwrap_or("")
            .to_string();
        self.out.push(Mutant {
            id: String::new(),
            file: self.path.to_string_lossy().replace('\\', "/"),
            path: self.path.to_path_buf(),
            line,
            operator,
            function: func.name.clone(),
            description,
            original,
            replacement,
            start_byte: range.0,
            end_byte: range.1,
            line_text,
        });
    }

    fn visit(&mut self, node: Node<'_>) {
        let kind = node.kind();
        let on_added = self.encloses_added(node);
        if on_added {
            match kind {
                "binary_expression" | "binary_operator" | "boolean_operator" => {
                    self.binary(node, kind);
                }
                "true" | "false" | "boolean_literal" => self.boolean(node),
                "comparison_operator" => self.comparison(node),
                "if_statement" | "if_expression" => self.if_node(node),
                "return_statement" | "return_expression" => self.return_node(node),
                "number" | "integer" | "integer_literal" | "float" | "float_literal" => {
                    self.literal(node)
                }
                "arrow_function" => self.arrow_body(node),
                "block" => self.block_tail(node),
                _ => {}
            }
        }
        for i in 0..node.named_child_count() {
            if let Some(child) = node.named_child(i as u32) {
                self.visit(child);
            }
        }
    }

    fn binary(&mut self, node: Node<'_>, kind: &str) {
        let Some(op_node) = node.child_by_field_name("operator") else {
            // Python comparison/boolean grammars sometimes omit the field.
            self.comparison(node);
            return;
        };
        let op = ast::text(op_node, self.src()).trim().to_string();
        let (replacement, operator, desc) = match op.as_str() {
            "<" => ("<=", Operator::Boundary, "boundary: < becomes <="),
            "<=" => ("<", Operator::Boundary, "boundary: <= becomes <"),
            ">" => (">=", Operator::Boundary, "boundary: > becomes >="),
            ">=" => (">", Operator::Boundary, "boundary: >= becomes >"),
            "==" => ("!=", Operator::Boundary, "boundary: == becomes !="),
            "!=" => ("==", Operator::Boundary, "boundary: != becomes =="),
            "===" => ("!==", Operator::Boundary, "boundary: === becomes !=="),
            "!==" => ("===", Operator::Boundary, "boundary: !== becomes ==="),
            "&&" => ("||", Operator::CondInvert, "condition: && becomes ||"),
            "||" => ("&&", Operator::CondInvert, "condition: || becomes &&"),
            "and" => ("or", Operator::CondInvert, "condition: and becomes or"),
            "or" => ("and", Operator::CondInvert, "condition: or becomes and"),
            "+" => ("-", Operator::Arith, "arithmetic: + becomes -"),
            "-" => ("+", Operator::Arith, "arithmetic: - becomes +"),
            "*" => ("/", Operator::Arith, "arithmetic: * becomes /"),
            "/" => ("*", Operator::Arith, "arithmetic: / becomes *"),
            _ => return,
        };
        let _ = kind;
        let range = op_node.byte_range();
        self.push(
            node,
            operator,
            (range.start, range.end),
            op.clone(),
            replacement.to_string(),
            desc.to_string(),
        );
    }

    fn comparison(&mut self, node: Node<'_>) {
        // Python: comparison_operator with no operator field. Locate the token
        // between the two operands.
        let (Some(left), Some(right)) = (
            node.child_by_field_name("left")
                .or_else(|| node.named_child(0)),
            node.child_by_field_name("right")
                .or_else(|| node.named_child(node.named_child_count().saturating_sub(1) as u32)),
        ) else {
            return;
        };
        if left.end_byte() > right.start_byte() {
            return;
        }
        let slice = &self.src()[left.end_byte()..right.start_byte()];
        let text = String::from_utf8_lossy(slice);
        let trimmed = text.trim();
        let (replacement, operator, desc) = match trimmed {
            "<" => ("<=", Operator::Boundary, "boundary: < becomes <="),
            "<=" => ("<", Operator::Boundary, "boundary: <= becomes <"),
            ">" => (">=", Operator::Boundary, "boundary: > becomes >="),
            ">=" => (">", Operator::Boundary, "boundary: >= becomes >"),
            "==" => ("!=", Operator::Boundary, "boundary: == becomes !="),
            "!=" => ("==", Operator::Boundary, "boundary: != becomes =="),
            "is" => ("is not", Operator::Boundary, "boundary: is becomes is not"),
            "in" => ("not in", Operator::Boundary, "boundary: in becomes not in"),
            "not in" => ("in", Operator::Boundary, "boundary: not in becomes in"),
            _ => return,
        };
        let offset = text.find(trimmed).unwrap_or(0);
        let start = left.end_byte() + offset;
        self.push(
            node,
            operator,
            (start, start + trimmed.len()),
            trimmed.to_string(),
            replacement.to_string(),
            desc.to_string(),
        );
    }

    fn if_node(&mut self, node: Node<'_>) {
        let Some(condition) = node.child_by_field_name("condition") else {
            return;
        };
        let Some(consequence) = node
            .child_by_field_name("consequence")
            .or_else(|| node.child_by_field_name("body"))
        else {
            return;
        };
        let cond_text = ast::text(condition, self.src()).trim().to_string();
        let consequence_text = ast::text(consequence, self.src());
        let is_guard = ["return", "throw", "raise", "panic", "Err("]
            .iter()
            .any(|kw| consequence_text.contains(kw));
        let lang = self.file.language;
        if is_guard {
            let false_literal = if lang == Language::Python {
                "False"
            } else {
                "false"
            };
            self.push(
                node,
                Operator::GuardDelete,
                (condition.start_byte(), condition.end_byte()),
                cond_text.clone(),
                false_literal.to_string(),
                "guard: neutralize early-return validation/authorization guard".into(),
            );
        }
        let inverted = match lang {
            Language::Python => format!("not ({cond_text})"),
            _ => format!("!({cond_text})"),
        };
        self.push(
            node,
            Operator::CondInvert,
            (condition.start_byte(), condition.end_byte()),
            cond_text,
            inverted,
            "condition: invert if condition".into(),
        );
    }

    fn boolean(&mut self, node: Node<'_>) {
        let raw = ast::text(node, self.src()).trim();
        let replacement = match raw {
            "true" => "false",
            "false" => "true",
            _ => return,
        };
        self.push(
            node,
            Operator::BoolFlip,
            (node.start_byte(), node.end_byte()),
            raw.to_string(),
            replacement.to_string(),
            format!("boolean: `{raw}` becomes `{replacement}`"),
        );
    }

    fn return_node(&mut self, node: Node<'_>) {
        let Some(arg) = node.named_child(0) else {
            return;
        };
        let original = ast::text(arg, self.src()).trim().to_string();
        if is_string_literal(&original) {
            self.push(
                node,
                Operator::EmptyString,
                (arg.start_byte(), arg.end_byte()),
                original.clone(),
                "\"\"".into(),
                "string: replace return value with an empty string".into(),
            );
        }
        if matches!(
            original.as_str(),
            "0" | "0.0"
                | "\"\""
                | "''"
                | "None"
                | "null"
                | "undefined"
                | "false"
                | "()"
                | "vec![]"
                | "Default::default()"
        ) {
            return;
        }
        let replacement = match self.file.language {
            Language::Python => "None",
            Language::Rust => "Default::default()",
            _ => "undefined",
        };
        self.push(
            node,
            Operator::ReturnZero,
            (arg.start_byte(), arg.end_byte()),
            original.clone(),
            replacement.to_string(),
            format!("return: replace return value with `{replacement}`"),
        );
    }

    fn arrow_body(&mut self, node: Node<'_>) {
        let Some(body) = node.child_by_field_name("body") else {
            return;
        };
        if body.kind() == "statement_block" {
            return;
        }
        let original = ast::text(body, self.src()).trim();
        if is_string_literal(original) {
            self.push(
                node,
                Operator::EmptyString,
                (body.start_byte(), body.end_byte()),
                original.to_string(),
                "\"\"".into(),
                "string: replace arrow return value with an empty string".into(),
            );
            return;
        }
        self.push(
            node,
            Operator::ReturnZero,
            (body.start_byte(), body.end_byte()),
            ast::text(body, self.src()).trim().to_string(),
            "undefined".into(),
            "return: replace arrow return value with `undefined`".into(),
        );
    }

    /// Rust implicit tail returns: `{ price * qty }` is the function's value.
    fn block_tail(&mut self, node: Node<'_>) {
        if node.parent().map(|p| p.kind()) != Some("function_item") {
            return;
        }
        for i in (0..node.named_child_count()).rev() {
            let Some(child) = node.named_child(i as u32) else {
                return;
            };
            if matches!(child.kind(), "line_comment" | "block_comment") {
                continue;
            }
            let kind = child.kind();
            if kind == "return_expression" {
                return;
            }
            if !(kind.ends_with("_expression")
                || kind.ends_with("_literal")
                || matches!(
                    kind,
                    "identifier" | "call_expression" | "block" | "if_expression"
                ))
            {
                return;
            }
            let original = ast::text(child, self.src()).trim().to_string();
            // Neutral tail values are already what the mutant would replace them
            // with; `None` -> `Default::default()` is an equivalent mutant.
            if matches!(
                original.as_str(),
                "0" | "0.0" | "false" | "None" | "()" | "vec![]" | "Default::default()"
            ) || is_string_literal(&original)
            {
                return;
            }
            self.push(
                child,
                Operator::ReturnZero,
                (child.start_byte(), child.end_byte()),
                original,
                "Default::default()".into(),
                "return: replace implicit tail return with `Default::default()`".into(),
            );
            return;
        }
    }

    fn literal(&mut self, node: Node<'_>) {
        let raw = ast::text(node, self.src()).trim();
        if raw != "1" {
            return;
        }
        self.push(
            node,
            Operator::Arith,
            (node.start_byte(), node.end_byte()),
            raw.to_string(),
            "0".into(),
            "arithmetic: constant 1 becomes 0".into(),
        );
    }
}

fn is_string_literal(text: &str) -> bool {
    let t = text.trim();
    t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"'))
            || (t.starts_with('\'') && t.ends_with('\''))
            || (t.starts_with('`') && t.ends_with('`')))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Language;

    fn generate_for(src: &str, lang: Language, added: &[usize]) -> Vec<Mutant> {
        let parsed = ParsedFile::parse(src, lang).unwrap();
        let funcs = parsed.extract_functions();
        generate(&parsed, Path::new("src/lib.x"), added, &funcs)
    }

    #[test]
    fn typescript_guard_boundary_and_arith() {
        let src =
            "function f(total: number) {\n  if (total < 0) { return 0; }\n  return total * 2;\n}\n";
        let mutants = generate_for(src, Language::TypeScript, &[2, 3]);
        let ops: Vec<_> = mutants.iter().map(|m| m.operator).collect();
        assert!(ops.contains(&Operator::GuardDelete));
        assert!(ops.contains(&Operator::Boundary));
        assert!(ops.contains(&Operator::CondInvert));
        assert!(ops.contains(&Operator::Arith));
        for m in &mutants {
            assert_eq!(m.function, "f");
        }
    }

    #[test]
    fn python_mutants_use_python_literals() {
        let src = "def f(total):\n    if total < 0:\n        return 0\n    return None\n";
        let mutants = generate_for(src, Language::Python, &[2, 3, 4]);
        let guard = mutants
            .iter()
            .find(|m| m.operator == Operator::GuardDelete)
            .expect("guard");
        assert_eq!(guard.replacement, "False");
        // Neutral returns are not mutated into a different neutral value.
        assert!(!mutants
            .iter()
            .any(|m| m.operator == Operator::ReturnZero && m.line == 3));
    }

    #[test]
    fn only_added_lines_are_mutated() {
        let src = "fn a(x: i32) -> i32 {\n    x + 1\n}\n\nfn b(y: i32) -> i32 {\n    y * 2\n}\n";
        let mutants = generate_for(src, Language::Rust, &[6]);
        assert!(!mutants.is_empty());
        assert!(mutants.iter().all(|m| m.function == "b"));
        assert!(!mutants.iter().any(|m| m.line <= 3));
    }

    #[test]
    fn rust_implicit_tail_return_is_mutated() {
        let src = "fn total(price: i32, qty: i32) -> i32 {\n    price * qty\n}\n";
        let mutants = generate_for(src, Language::Rust, &[2]);
        let tail = mutants
            .iter()
            .find(|m| m.operator == Operator::ReturnZero)
            .expect("tail return mutant");
        assert_eq!(tail.replacement, "Default::default()");
    }

    #[test]
    fn rust_neutral_tail_return_is_not_mutated() {
        let src = "fn name() -> Option<&'static str> {\n    None\n}\n";
        let mutants = generate_for(src, Language::Rust, &[2]);
        assert!(!mutants.iter().any(|m| m.operator == Operator::ReturnZero));
    }

    #[test]
    fn multiline_replacement_diff_is_not_a_noop() {
        let mutant = Mutant {
            id: "M001".into(),
            file: "src/store.ts".into(),
            path: PathBuf::from("src/store.ts"),
            line: 12,
            operator: Operator::ReturnZero,
            function: "factory".into(),
            description: "return: replace return value with `undefined`".into(),
            original: "{\n  then(cb) {}\n}".into(),
            replacement: "undefined".into(),
            start_byte: 0,
            end_byte: 0,
            line_text: "      return {".into(),
        };
        let diff = mutant.diff();
        assert!(diff.contains("@@ line 12 (expression) @@"), "{diff}");
        assert!(diff.contains("-{\n-  then(cb) {}\n-}"), "{diff}");
        assert!(diff.contains("+undefined"), "{diff}");
    }

    #[test]
    fn boolean_and_empty_string_operators() {
        let src = "function label(ok: boolean) {\n  if (ok === true) { return \"gold\"; }\n  return \"basic\";\n}\n";
        let mutants = generate_for(src, Language::TypeScript, &[2, 3]);
        assert!(mutants.iter().any(|m| m.operator == Operator::BoolFlip));
        let empty: Vec<_> = mutants
            .iter()
            .filter(|m| m.operator == Operator::EmptyString)
            .collect();
        assert_eq!(empty.len(), 2, "{mutants:?}");
        assert!(empty.iter().all(|m| m.replacement == "\"\""));
    }

    #[test]
    fn test_functions_are_never_mutated() {
        let src = "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        assert_eq!(1 + 1, 2);\n    }\n}\n";
        assert!(generate_for(src, Language::Rust, &[1, 5]).is_empty());
    }
}
