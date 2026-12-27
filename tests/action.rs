//! Guards for the composite GitHub Action.

const ACTION: &str = include_str!("../action.yml");

#[test]
fn action_does_not_force_report_only() {
    assert!(!ACTION.contains("--report-only"));
}

#[test]
fn action_never_interpolates_expressions_into_shell() {
    let mut block_indent = None;
    for line in ACTION.lines() {
        let indent = line.len() - line.trim_start().len();
        if let Some(run) = block_indent {
            if line.trim().is_empty() || indent > run {
                assert!(!line.contains("${{"), "expression in run block: {line}");
                continue;
            }
            block_indent = None;
        }
        if let Some(rest) = line.trim_start().strip_prefix("run:") {
            assert!(!rest.contains("${{"), "expression in run line: {line}");
            if rest.trim() == "|" {
                block_indent = Some(indent);
            }
        }
    }
}
