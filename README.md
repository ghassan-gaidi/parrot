# Parrot

> **Your tests passed. Did they actually test anything?**
>
> Parrot audits the tests in your Git diff, exposes circular or hollow
> assertions, and mutation-tests changed code to reveal behavior your suite does
> not protect.

[Quick start](#quick-start) · [What it catches](#what-it-catches) · [Docs](#documentation)

## Green tests are not good tests

AI-assisted teams can merge high coverage, passing CI, and confident-looking
assertions while the tests merely repeat the implementation, assert on mocks, or
never exercise the behavior that matters. The result is a false sense of safety:
a discount rule, boundary check, permission branch, or error path can break
without a single test failing.

Parrot moves the quality check to the pull request. It is a zero-config,
local-first Rust CLI that audits only the tests and production lines touched by a
Git diff. It flags **parroted tests** — written to satisfy a prompt, coverage
target, or implementation rather than prove real behavior — then mutation-tests
the changed production code against the project's own suite.

If a changed comparison, guard, condition, return value, or arithmetic operation
can be mutated and every relevant test still passes, Parrot reports a **surviving
mutant**: concrete evidence that the diff is under-protected. It shows the weak
assertion, the changed production line, a diff, and the tests that failed to
catch the change — not an abstract quality score.

Parrot is the test-quality gate for AI-assisted development. It does not replace
your test suite, coverage tools, or reviewers; it gives them a second opinion on
whether green tests actually protect the code you just changed.

## What it does

- **Audit the diff.** Static rules find hollow assertions, mock-only tests, and
  oracles that copy the implementation.
- **Break the change.** Seven mutation operators probe the changed behavior.
- **Show the evidence.** Findings and surviving mutants point to the exact line
  and the tests that missed it.

```text
static: 1 finding(s)
  PAR004 warning tests/pricing.test.ts:18  applies a discount
    oracle mirrors the implementation of 'applyDiscount'

mutation [vitest]: baseline passed (12 tests, 640ms)
  4 mutant(s): 3 killed, 1 survived

  SURVIVED MUT_ARITH  src/pricing.ts:22  in applyDiscount()
    arithmetic: * becomes /
    passing tests: tests/pricing.test.ts > keeps the discount bounded
```

## Install

Requires Git and your project's existing test runner. The binary has no runtime
dependencies beyond your test toolchain.

```sh
# From crates.io
cargo install --locked parrot-audit

# Or a prebuilt binary (fast, no compile)
cargo binstall parrot-audit

# Or build from source (Rust 1.90 or newer)
git clone https://github.com/ghassan-gaidi/parrot.git
cd parrot && cargo install --path .
```

Prebuilt archives for Linux x86_64, macOS (Intel and Apple Silicon), and
Windows x86_64 are attached to each GitHub release with SHA-256 checksums.

## Quick start

```sh
cd /path/to/your/project

parrot                              # working tree vs HEAD
parrot check --static-only          # instant lint, no test runs
parrot diff main..HEAD --dry-run    # inspect the mutant plan
parrot diff main..HEAD --fail-on-survivors
```

**Catch tests that pass without proving anything — before they merge.**

## GitHub Actions

Add the audit to pull requests. The action installs Parrot, writes a SARIF
report, uploads it to GitHub code scanning, and fails the step on findings:

```yaml
name: Test quality
on: [pull_request]
permissions:
  contents: read
  security-events: write
jobs:
  parrot:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      - uses: ghassan-gaidi/parrot@v0.2.0
        with:
          range: origin/${{ github.base_ref }}...HEAD
          args: --static-only --report-only
```

Use `--static-only` for a fast instant gate, or drop it to run mutation
testing on changed production code. Add `--fail-on-survivors` when you want a
blocking gate. `--report-only` keeps the check green while you trial it.

Add `comment: true` (and `pull-requests: write` permission) to keep one
pull-request comment up to date with the latest findings.

## Use it with your coding agent

Claude Code, Codex, and Cursor can run Parrot before they commit or claim a
test is done:

```sh
parrot install-agent          # Claude Code + Codex + Cursor
parrot install-agent --tool claude
```

It writes a short skill that tells the agent to run `parrot check
--static-only` before a commit and `parrot` before claiming a test passes, plus
a Claude Code Stop hook that blocks the end of a turn while static findings
remain. Files are idempotent and never overwrite unrelated settings. See
[docs/AGENTS.md](docs/AGENTS.md) for manual setup.

## What it catches

| Rule | Severity | Catches |
|---|---|---|
| `PAR001` | error | Tests that call code but assert nothing, or only assert that something throws. |
| `PAR002` | warning | Existence-only or truthiness-only assertions. |
| `PAR003` | error | Tests that mock the changed production function, then assert on the mock. |
| `PAR004` | warning | Expected values that repeat the implementation instead of an independent oracle. |
| `PAR005` | warning | Inline snapshots or large output blobs with no reviewed fixture. |
| `PAR006` | error | Tautological assertions that can never fail. |
| `PAR007` | error | Assertions inside try/catch that swallow the failure. |
| `PAR008` | warning | Added skip, focus, or ignore directives. |
| `PAR009` | warning | Tests removed or weakened versus the base revision. |
| `PAR010` | error | Tests that only exercise mocks, not project code. |
| `PAR011` | warning | Production changed with no test change. Off by default. |

Mutation testing flips boundaries, neutralizes guards, inverts conditions,
replaces return values, flips booleans, empties strings, and swaps arithmetic.
A mutant that survives is behavior your suite does not protect. Results are
cached in `.parrot/cache.json` (gitignored), so a repeated run on unchanged
code only reruns the baseline. When no test file changed, tests that call the
changed function are selected automatically. Details: [rules](docs/RULES.md)
and [mutation testing](docs/MUTATION.md).

## Built for a developer workflow

- **Diff-scoped.** Reads only changed files, changed tests, and the production
  functions they touch.
- **Range mode.** `parrot diff main..HEAD` tests the right-hand revision, not a
  dirty working tree.
- **Local-first.** No configuration file, no runtime network calls, no source
  uploads.
- **Safe by default.** Isolated copies, per-mutant timeouts, and signal-safe
  restoration of every touched file.
- **Deterministic.** Stable text and JSON output, ready for CI artifacts.
- **Bounded.** Inspect with `--dry-run`, lint with `--static-only`, or cap work
  with `--max-mutants`.

The static engine parses and lowers about 400 changed files in **~100 ms**; a
full diff-scoped static run takes **~180 ms**, and a six-mutant Rust run about
**1 second**. On 60 merged PRs across TypeScript, Python, and Rust, the static
audit took a median of **169 ms** per PR and had a **7.7%** false-positive rate
after triage (24 true positives, 2 false positives out of 26 findings). See
[BENCHMARKS.md](BENCHMARKS.md) and [docs/EVALUATION.md](docs/EVALUATION.md).

## Works with your stack

| Language | Test runner |
|---|---|
| TypeScript / JavaScript | Vitest or Jest |
| Python | pytest |
| Rust | cargo test |

Bring the dependencies you already use. Parrot does not install or replace them.

## Commands

| Command | Purpose |
|---|---|
| `parrot` | Audit the working tree against `HEAD`. |
| `parrot diff [RANGE]` | Audit a branch, commit, or range. |
| `parrot check [RANGE]` | Alias for `diff`; use `--static-only` explicitly. |
| `parrot install-agent` | Write agent skill files and a Stop hook (`--tool claude|codex|cursor|all`). |
| `--static-only` | Run static rules only. |
| `--dry-run` | Print the mutant plan and run nothing. |
| `--max-mutants N` | Cap mutation work. Default: `25`; `0` disables it. |
| `--no-cache` | Ignore and skip the incremental mutation cache. |
| `--no-test-selection` | Do not narrow scope to tests that call changed functions. |
| `--fail-on-survivors` | Exit non-zero when any mutant survives. |
| `--fail-on <policy>` | Exit `1` on `none`, `errors`, `findings` (default), or `survivors`. |
| `--baseline <file>` | Accept findings and survivors recorded in a baseline file. |
| `--report-only` | Always exit `0` on a completed run, even with findings. |
| `--format json` | Machine-readable output for CI. |
| `--format sarif` | SARIF 2.1.0 for GitHub code scanning and other SARIF viewers. |
| `--format github` | Inline workflow annotations (`::error`, `::warning`). |
| `--format markdown` | Markdown summary for pull request comments. |

Full reference: [docs/CLI.md](docs/CLI.md).

### Tuning noise

No config is needed. When a repository has custom helpers or legacy debt, add
`.parrot.toml` at the repo root:

```toml
fail_on = "errors"
ignore_paths = ["vendor/**"]
assertion_helpers = ["verify*"]
cache = true            # incremental mutation cache (.parrot/cache.json)
test_selection = true   # run only tests that call changed functions

[rules]
PAR002 = "off"
```

Accept one finding with a comment on the line or the line above it:
`// parrot-ignore PAR004 reason`. Accept old findings in bulk with
`--write-baseline .parrot-baseline.json` and then `--baseline
.parrot-baseline.json` on later runs.

## Documentation

The documents below are also published as a static site in
[`docs/site/`](docs/site/index.html) (open the file, or rebuild it with
`python3 scripts/build_docs_site.py`).

| Document | Contents |
|---|---|
| [docs/RULES.md](docs/RULES.md) | PAR001–PAR011: triggers, examples, fixes. |
| [docs/MUTATION.md](docs/MUTATION.md) | Operators, isolation, timeouts, survivor workflow. |
| [docs/CLI.md](docs/CLI.md) | Flags, ranges, exit codes, report formats, CI. |
| [docs/AGENTS.md](docs/AGENTS.md) | Claude Code, Codex, and Cursor setup with `parrot install-agent`. |
| [CHANGELOG.md](CHANGELOG.md) | Release history. |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Pipeline, modules, snapshots, extension points. |
| [docs/CASE_STUDY.md](docs/CASE_STUDY.md) | Real-world audit of `sharkdp/fd` PR #2100, including a false-positive triage. |
| [docs/CASE_STUDY_2.md](docs/CASE_STUDY_2.md) | Starlette and Zustand PR audits, the tool defects they exposed, and the fixes with before/after evidence. |
| [docs/SEEDED_STUDY.md](docs/SEEDED_STUDY.md) | Measured precision and recall on a labelled seeded corpus in three unseen repositories. |
| [docs/EVALUATION.md](docs/EVALUATION.md) | Real-world evaluation on 60 merged PRs: triaged false-positive rate, time-to-first-result, survivor accuracy. |
| [BENCHMARKS.md](BENCHMARKS.md) | Measured results and reference corpora. |

## Development

```sh
cargo test
cargo clippy --all-targets
cargo build --release
pip install markdown && python3 scripts/build_docs_site.py   # rebuild docs/site
```

## License

[MIT](LICENSE)
