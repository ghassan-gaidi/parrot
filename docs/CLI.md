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
| `parrot help [COMMAND]` | Show help. |

## Options

| Option | Default | Description |
|---|---|---|
| `--format <format>` | `text` | `text`, `json`, `sarif`, `github`, or `markdown`. See [Report formats](#report-formats). |
| `--static-only` | off | Run PAR001–PAR005 only; do not execute tests. |
| `--max-mutants <N>` | `25` | Cap the number of mutants. `0` disables mutation. |
| `--timeout-multiplier <X>` | `3` | Per-mutant timeout = baseline × X, minimum 1s. Accepts 0.1–100. |
| `--fail-on-survivors` | off | Exit `1` when at least one mutant survives. |
| `--jobs <N>` | CPUs, ≤4 | Parallel workers for JS/Python. Rust always runs serially. |
| `--dry-run` | off | Print the capped mutant plan and run nothing. |
| `--quiet` | off | Suppress progress on stderr. JSON and SARIF always imply quiet. |
| `--report-only` | off | Always exit `0` when the run completes, even with findings or survivors. Errors still exit `2`. |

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
| `0` | Clean. |
| `1` | Static findings, or survivors when `--fail-on-survivors` is set. |
| `2` | Usage, git, or internal error. |
| `3` | Baseline tests failed; mutation was skipped. |
| `130` | Interrupted. |

Static findings exit `1` regardless of `--fail-on-survivors`. A red baseline
always exits `3`.

## JSON shape

`--format json` writes exactly one report to stdout and keeps progress on stderr.
The shape below is abridged; comments are for readability only.

```jsonc
{
  "version": "0.1.0",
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
  "summary": {
    "findings": 1,
    "by_rule": { "PAR004": 1 },
    "mutants": 4,
    "killed": 3,
    "survived": 1,
    "timed_out": 0,
    "skipped": 0,
    "baseline_failed": false
  }
}
```

`status` is one of `killed`, `survived`, `timed_out`, `skipped`, or
`baseline_failed` in JSON; text output prints the uppercase form. `runner` is
one of `cargo`, `vitest`, `jest`, `pytest`, or `unknown`.

In a dry run, `planned_mutants` contains the plan and `mutation` is empty.

## Report formats

| Format | Use | Notes |
|---|---|---|
| `text` | Humans in a terminal. | Default. |
| `json` | CI artifacts and scripts. | One report on stdout; progress stays on stderr. |
| `sarif` | GitHub code scanning, SARIF viewers. | SARIF 2.1.0. Rules `PAR001`-`PAR005` plus `PAR-MUT` for surviving mutants. Stable `partialFingerprints.parrotFingerprint` for alert dedupe. |
| `github` | Inline annotations on a GitHub Actions step. | Workflow commands: `::error file=...,line=...,title=...::message` and `::warning`, plus a final `::notice` summary. |
| `markdown` | Pull request comments and job summaries. | Summary, findings table, and surviving mutants with diffs. |

All formats are written to stdout. Findings or survivors still set the exit
code unless `--report-only` is passed.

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
  - uses: ghassan-gaidi/parrot@v0.2.0
    with:
      range: origin/${{ github.base_ref }}...HEAD
      args: --static-only
      # upload-sarif: "false"   # skip code scanning
      # fail-on-findings: "false"  # report only, never fail the step
```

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
