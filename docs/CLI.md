# CLI reference

```text
parrot [OPTIONS] [COMMAND] [RANGE]
```

`parrot` with no subcommand audits the working tree. `diff` and `check` accept
the same options.

## Commands

| Command | Description |
|---|---|
| `parrot` | Audit the working tree against `HEAD`. |
| `parrot diff [RANGE]` | Audit a branch, commit, or range. |
| `parrot check [RANGE]` | Same as `diff`, with an explicit static-only switch. |
| `parrot install-agent [--tool claude|codex|cursor|all]` | Write agent skill files and a Claude Code Stop hook. See [AGENTS.md](AGENTS.md). |
| `parrot mcp` | Run a small stdio MCP server for coding agents. See [MCP server](#mcp-server). |
| `parrot help [COMMAND]` | Show help. |

## Options

| Option | Default | Description |
|---|---|---|
| `--format <format>` | `text` | `text`, `json`, `sarif`, `github`, `markdown`, or `html`. See [Report formats](#report-formats). |
| `--static-only` | off | Run static rules only; do not execute tests. |
| `--max-mutants <N>` | `25` | Cap the number of mutants. `0` disables mutation. |
| `--timeout-multiplier <X>` | `3` | Per-mutant timeout = baseline × X, minimum 1s. Accepts 0.1–100. |
| `--fail-on-survivors` | off | Exit `1` when any finding is reported or any mutant survives. Same as `--fail-on survivors`. |
| `--fail-on <policy>` | `findings` | When to exit `1`: `none`, `errors`, `findings`, or `survivors`. See [Exit codes](#exit-codes). |
| `--baseline <file>` | off | Ignore findings and survivors listed in a baseline JSON file. |
| `--write-baseline <file>` | off | Write current findings and survivors to a baseline JSON file. |
| `--config <file>` | `.parrot.toml` | Config file path. Relative paths are resolved from the repository root. |
| `--jobs <N>` | CPUs, ≤4 | Parallel workers for JS/Python. Rust always runs serially. |
| `--dry-run` | off | Print the capped mutant plan and run nothing. |
| `--quiet` | off | Suppress progress on stderr. JSON and SARIF always imply quiet. |
| `--tui` | off | Browse the results in an interactive terminal view after the run. Text format only. Falls back to plain text when stdout is not a terminal. See [Interactive view](#interactive-view-tui). |
| `--full-suite` | off | Run every test for each language instead of the narrowed scope. Use when the narrowed scope may miss tests that cover the changed code. |
| `--no-confirm-survivors` | off | Report a survivor after one passing run. By default each survivor is run once more to rule out a flaky pass. |
| `--report-only` | off | Always exit `0` when the run completes, even with findings or survivors. Errors still exit `2`. |
| `--no-cache` | off | Ignore and do not write the incremental mutation cache. |
| `--no-test-selection` | off | Do not narrow the scope to tests that call changed functions. |
| `--cargo-features <FEATURES>` | off | Extra cargo features for Rust test runs, comma-separated or repeated (`cargo test --features a,b`). Compiles feature-gated tests. |
| `--all-features` | off | Run Rust tests with `cargo test --all-features`. Cannot be combined with `--cargo-features`. |

Options are global, so they work before or after the subcommand:

```sh
parrot --static-only diff main..HEAD
parrot diff main..HEAD --format json
```

## Ranges

| Invocation | Diff | Tests run against |
|---|---|---|
| `parrot` | `HEAD` → working tree | Working tree |
| `parrot diff HEAD~1` | `HEAD~1` → working tree | Working tree |
| `parrot diff main..HEAD` | `main` → `HEAD` | Right side (`HEAD`) snapshot |
| `parrot diff origin/main...feature` | Merge base → `feature` | Right side (`feature`) snapshot |

In range mode, changed files are read from the right-hand revision, that revision
is materialized with `git archive`, and gitignored local paths (dependencies,
build outputs, and similar) are overlaid from the working tree. Dirty tracked
files and untracked tests do not participate. The runner is detected from the
materialized revision.

Working-tree mode includes untracked files.

## Examples

```sh
# Fast local gate before committing
parrot check --static-only

# Browse the results interactively
parrot --tui

# Full audit of a feature branch, JSON for an artifact
parrot diff origin/main...HEAD --format json > parrot.json

# Mutation plan only
parrot diff main..HEAD --dry-run

# Fail CI on unconstrained behavior
parrot diff origin/main...HEAD --fail-on-survivors

# Keep a slow suite bounded
parrot diff main..HEAD --max-mutants 10 --timeout-multiplier 5
```

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Clean, or the policy does not fail. |
| `1` | The `--fail-on` policy is met. |
| `2` | Usage, git, or internal error. |
| `3` | Baseline tests failed; mutation was skipped. |
| `130` | Interrupted. |

### `--fail-on` policy

| Policy | Exits `1` when |
|---|---|
| `none` | Never on findings or survivors. Useful with `--report-only`-style trials. |
| `errors` | At least one finding has `error` severity. |
| `findings` | Any static finding is reported. This is the default and the old behavior. |
| `survivors` | Any static finding is reported, or at least one mutant survives. `--fail-on-survivors` selects this policy. |

A red baseline (exit `3`) and internal errors (exit `2`) take priority over
the policy. `--report-only` forces exit `0` for any completed run.

## Configuration

Parrot works with no configuration. Put an optional `.parrot.toml` at the
repository root (or pass `--config <file>`) to tune it:

```toml
# Exit policy when no --fail-on flag is given
fail_on = "errors"

# Runtime limits (flags override these)
max_mutants = 25
timeout_multiplier = 3.0
jobs = 4

# Incremental mutation cache in .parrot/cache.json (add .parrot/ to .gitignore)
cache = true
# Select tests that call changed functions (all languages)
test_selection = true
# Run every test for each language instead of the narrowed scope
full_suite = false
# Re-run a survived mutant once to rule out a flaky pass
confirm_survivors = true
# Extra cargo features for Rust test runs (or use all_features = true)
cargo_features = ["kv"]
all_features = false

# Skip changed files and tests by glob. `*` stays in one path segment,
# `**` crosses segments.
ignore_paths = ["vendor/**", "**/generated/**"]
ignore_tests = ["legacy *"]

# Extra project helpers that count as assertions (glob patterns allowed).
# assert_* and assertXxx names are always recognized.
assertion_helpers = ["verify*", "check_snapshot"]

# Per-rule setting: "off", "warning", or "error"
[rules]
PAR002 = "off"
PAR004 = "error"
```

Unknown keys and out-of-range values are errors (exit `2`), so a typo does not
silently do nothing. Command-line flags override config values.

## Baselines and inline ignores

Adopt Parrot on a repository with existing findings without fixing everything
first:

```sh
# Record current findings and survivors as accepted
parrot diff main..HEAD --write-baseline .parrot-baseline.json

# Later runs ignore accepted entries; new ones still report and fail
parrot diff main..HEAD --baseline .parrot-baseline.json
```

Baseline entries are stable keys (rule, file, test name, message for findings;
operator, file, function, description for survivors), not line numbers. The
report shows how many findings and survivors were suppressed.

For a single accepted finding, put a comment on the line or directly above it:

```ts
// parrot-ignore PAR004 literal comes from the published price list
expect(applyDiscount(100, 10)).toBe(90);
```

A bare `parrot-ignore` suppresses every rule for the next line. Inline ignores
are counted as suppressed in the report summary.

## JSON shape

`--format json` writes exactly one report to stdout and keeps progress on stderr.
The shape below is abridged; comments are for readability only.

```jsonc
{
  "version": "1.2.2",
  "mode": "main..HEAD",
  "repo": "/work/api",
  "duration_ms": 892,
  "files_scanned": 3,
  "static_findings": [
    {
      "rule": "PAR004",
      "severity": "warning",
      "file": "tests/pricing.test.ts",
      "line": 18,
      "test": "applies a discount",
      "message": "oracle ... mirrors the implementation",
      "suggestion": "derive the expected value ...",
      "snippet": "expect(applyDiscount(100, 0.1)).toBe(100 - 100 * 0.1);"
    }
  ],
  "mutation": [
    {
      "runner": "vitest",
      "scope": ["tests/pricing.test.ts"],
      "command": "...",
      "baseline": {
        "ok": true,
        "duration_ms": 640,
        "passed": 12,
        "failing": 0,
        "command": "...",
        "output_tail": "..."
      },
      "results": [
        {
          "mutant": {
            "id": "M002",
            "file": "src/pricing.ts",
            "line": 22,
            "operator": "MUT_ARITH",
            "function": "applyDiscount",
            "description": "arithmetic: * becomes /",
            "original": "*",
            "replacement": "/"
          },
          "status": "survived",
          "cached": false,
          "survivor_group": "needs_test",
          "duration_ms": 152,
          "passing_tests": ["tests/pricing.test.ts > keeps the discount bounded"],
          "failing_tests": [],
          "output_tail": "..."
        }
      ]
    }
  ],
  "mutants_generated": 4,
  "dry_run": false,
  "planned_mutants": [],
  "fail_on": "findings",
  "summary": {
    "findings": 1,
    "by_rule": { "PAR004": 1 },
    "mutants": 4,
    "killed": 3,
    "survived": 1,
    "timed_out": 0,
    "skipped": 0,
    "baseline_failed": false,
    "suppressed_findings": 0,
    "suppressed_survivors": 0,
    "cached": 0
  }
}
```

`status` is one of `killed`, `survived`, `timed_out`, `skipped`, or
`baseline_failed` in JSON; text output prints the uppercase form. `runner` is
one of `cargo`, `vitest`, `jest`, `pytest`, or `unknown`. A survived mutant
also has `survivor_group`: `no_coverage` (no test calls the changed function)
or `needs_test` (tests call it, but none pin the mutated behavior). Text,
Markdown, HTML, and TUI reports order survivors by group (`no_coverage` first)
and add a group count line; the JSON array keeps generation order.

In a dry run, `planned_mutants` contains the plan and `mutation` is empty.

## Report formats

| Format | Use | Notes |
|---|---|---|
| `text` | Humans in a terminal. | Default. Grouped by file with colored counts on a terminal; plain when piped. |
| `json` | CI artifacts and scripts. | One report on stdout; progress stays on stderr. |
| `sarif` | GitHub code scanning, SARIF viewers. | SARIF 2.1.0. Rules `PAR001`-`PAR011` plus `PAR-MUT` for surviving mutants. Stable `partialFingerprints.parrotFingerprint` for alert dedupe. |
| `github` | Inline annotations on a GitHub Actions step. | Workflow commands: `::error file=...,line=...,title=...::message` and `::warning`, plus a final `::notice` summary. |
| `markdown` | Pull request comments and job summaries. | Summary, findings table, and surviving mutants with diffs. |
| `html` | Sharing or archiving a full report. | One self-contained HTML file with inline CSS, no scripts and no network requests. Opens offline. |

All formats are written to stdout. Findings or survivors still set the exit
code unless `--report-only` is passed.

### Interactive view (`--tui`)

`parrot --tui` runs the audit, then opens a full-screen, read-only browser
for the results. It works with `--static-only`, `--dry-run`, and normal runs.

| Key | Action |
|---|---|
| `↑` / `↓`, `k` / `j` | Move through the list. |
| `g` / `G`, `Home` / `End` | Jump to the first or last item. |
| `PgUp` / `PgDn` | Scroll the details pane. |
| `Tab` / `Shift-Tab`, `←` / `→` | Next or previous tab. |
| `1` / `2` / `3` | Findings, survivors, all mutants. |
| `y` | Copy the details to the clipboard (OSC 52). |
| `?` | Show or close the help overlay. |
| `q` / `Esc` / `Ctrl-C` | Quit. |

Tabs cover static findings, surviving mutants, and every mutant with its
status. The details pane shows the message, hint, source snippet, full diff,
and the passing or failing tests for the selected item. Mouse capture stays
off, so you can still select text as usual.

`--tui` needs `--format text` and an interactive terminal. In a pipe or CI it
prints the plain text report instead. The exit code is the same as a normal
run, also after you quit.

## MCP server

`parrot mcp` starts a small Model Context Protocol server on stdio. Coding
agents can call it directly instead of running shell commands. It writes only
JSON-RPC messages to stdout; progress stays on stderr.

The server exposes one tool:

| Tool | Arguments | Result |
|---|---|---|
| `audit_diff` | `range` (optional git range), `static_only` (default `true`), `max_mutants`, `dry_run` | The full JSON report as text content. |

Example client configuration for an MCP-aware agent:

```json
{
  "mcpServers": {
    "parrot": { "command": "parrot", "args": ["mcp"] }
  }
}
```

With no `range`, the tool audits the working tree against `HEAD` from the
server's working directory. Set `static_only` to `false` to include
mutation testing.

## CI integration

### GitHub Actions composite action

The repository ships an `action.yml`. It installs `parrot-audit` with
`cargo-binstall`, runs the audit in SARIF mode, uploads the report to code
scanning, and applies the parrot exit code. It needs `security-events: write`
for the upload.

```yaml
permissions:
  contents: read
  security-events: write
steps:
  - uses: actions/checkout@v4
    with:
      fetch-depth: 0
  - uses: ghassan-gaidi/parrot@v1
    with:
      range: origin/${{ github.base_ref }}...HEAD
      args: --static-only
      # upload-sarif: "false"   # skip code scanning
      # fail-on-findings: "false"  # report only, never fail the step
      # comment: "true"           # post/update a PR comment (needs pull-requests: write)
```

`@v1` is a floating tag that follows the latest 1.x release. Pin an exact
release tag such as `@v1.2.0` if you want no automatic updates.

### Manual workflow

```yaml
# parrot must already be installed on the runner (cargo install --locked parrot-audit)
- name: Static audit
  run: |
    parrot diff origin/main...HEAD --static-only --report-only --format sarif > parrot-static.sarif

- name: Upload SARIF
  if: always()
  uses: github/codeql-action/upload-sarif@v3
  with:
    sarif_file: parrot-static.sarif
    category: parrot

- name: Mutation audit
  run: parrot diff origin/main...HEAD --fail-on-survivors
```

`--report-only` is useful while adopting the tool: the report is still written
and annotated, but the step stays green. JSON and SARIF reports are written to
stdout even when findings cause a non-zero exit.
