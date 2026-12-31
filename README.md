# Parrot

[![CI](https://github.com/ghassan-gaidi/parrot/actions/workflows/ci.yml/badge.svg)](https://github.com/ghassan-gaidi/parrot/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/parrot-audit.svg?style=flat-square)](https://crates.io/crates/parrot-audit)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue?style=flat-square)](LICENSE)

> **Your tests passed. Did they actually test anything?**
>
> Parrot audits the tests in your Git diff and mutation-tests the changed code
> to show what your suite does not protect.

```sh
cargo install --locked parrot-audit && parrot
```

[Install](#install) · [Quick start](#quick-start) · [Website](https://ghassan-gaidi.github.io/parrot/)

Parrot is a local-first Rust CLI for TypeScript/JavaScript, Python, and Rust.
It reads only the tests and production lines your Git diff touches. No config
file is needed to start.

## What it does

- **Audit the diff.** Finds tests with no real assertions, mock-only tests,
  tautologies, skipped tests, and tests removed or weakened in the change.
- **Track test changes.** A renamed test, a test moved to another changed test
  file, a split or merged test, and a changed parameterized case are not
  reported as removed. A moved test that loses assertions is reported as
  weakened at its new file and line.
- **Break the change.** Mutation testing changes comparisons, guards,
  conditions, returns, and arithmetic in your changed code, then runs your
  tests. If the tests still pass, Parrot reports a **surviving mutant**: proof
  that the behavior is not protected.
- **Show the evidence.** Each finding and survivor shows the file, line, test,
  and a diff of the change.

```text
parrot 1.2.2 · working tree

repo      /home/dev/shop
files     3 changed files scanned
time      1.4s

Static findings  · 1 warning
  tests/pricing.test.ts
    ▲ warning  PAR004  line 18 · test: applies a discount
      oracle mirrors the implementation of 'applyDiscount'
      │ expect(discount).toBe(price * 0.9);
      hint compare against an independent expected value

Mutation  · vitest
  baseline  passed · 12 tests · 640ms
  scope     tests/pricing.test.ts
  outcome   4 mutants  3 killed · 1 survived · 0 timed out · 0 skipped

  ✖ SURVIVED  MUT_ARITH  src/pricing.ts:22  in applyDiscount()
    arithmetic: * becomes /
    hint  no test pins the numeric result of this computation
    --- a/src/pricing.ts
    +++ b/src/pricing.ts
    @@ line 22 @@
    -    return price * discount;
    +    return price / discount;
    tests  tests/pricing.test.ts > keeps the discount bounded

Result    1 warning · 1 surviving mutant
```

## Install

Requires Git and your project's test runner. The binary has no runtime
dependencies beyond your test toolchain.

```sh
# From crates.io
cargo install --locked parrot-audit

# Prebuilt binary
cargo binstall parrot-audit

# Install script (Linux x86_64, macOS Intel and Apple Silicon)
curl -fsSL https://raw.githubusercontent.com/ghassan-gaidi/parrot/main/scripts/install.sh | sh

# From source (Rust 1.90 or newer)
git clone https://github.com/ghassan-gaidi/parrot.git
cd parrot && cargo install --path .
```

Prebuilt archives for Linux x86_64, macOS (Intel and Apple Silicon), and
Windows x86_64 are on the [releases page](https://github.com/ghassan-gaidi/parrot/releases)
with SHA-256 checksums.

## Quick start

```sh
cd /path/to/your/project

parrot                              # working tree vs HEAD
parrot --tui                        # browse the results in the terminal
parrot check --static-only          # static checks only, no test runs
parrot diff main..HEAD --dry-run    # inspect the mutant plan
parrot diff main..HEAD --fail-on-survivors
```

Parrot writes a grouped, colored report to the terminal by default (plain
when piped). Add `--tui` to browse findings, survivors, and mutants in a
full-screen view with a `?` help overlay. Use `--format json`,
`--format sarif`, `--format markdown`, `--format github`, or `--format html`
for CI and reports. Agents can call Parrot through `parrot mcp` (a small
stdio MCP server).

Survivors are re-checked with one repeat run, so a flaky pass is not reported
as a gap. Each survivor is grouped as `no test calls this function` or
`tests call this function, but none pin this behavior`. Reports list the first
group before the second and show the counts (for example
`1 no_coverage · 2 needs_test`).

## Works with your stack

| Language | Test runner |
|---|---|
| TypeScript / JavaScript | Vitest or Jest |
| Python | pytest |
| Rust | cargo test |

Bring the dependencies you already use. Parrot does not install or replace them.

## Add it to pull requests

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
      - uses: ghassan-gaidi/parrot@v1
        with:
          range: origin/${{ github.base_ref }}...HEAD
          args: --static-only --report-only
```

The action installs Parrot, writes a SARIF report, and uploads it to GitHub
code scanning. Use `--static-only` for a fast check, or remove it to run
mutation testing too. Add `--fail-on-survivors` to fail on survivors.
`--report-only` keeps the check green while you trial it. Add
`comment: true` (and `pull-requests: write`) to keep one pull request comment
up to date.

## Use it with your coding agent

```sh
parrot install-agent          # Claude Code + Codex + Cursor
parrot install-agent --tool claude
```

This writes a short skill that tells the agent to run `parrot check
--static-only` before a commit and `parrot` before claiming a test passes. It
also adds a Claude Code Stop hook that blocks the end of a turn while static
findings remain. See [docs/AGENTS.md](docs/AGENTS.md) for manual setup.

## Tune the noise

No config is needed. When a repository has custom helpers or old findings, add
`.parrot.toml` at the repo root:

```toml
fail_on = "errors"
ignore_paths = ["vendor/**"]
assertion_helpers = ["verify*"]
cache = true            # incremental mutation cache (.parrot/cache.json)
test_selection = true   # run only tests that call changed functions
cargo_features = ["kv"] # pass --features to cargo for Rust runs (or all_features = true)

[rules]
PAR002 = "off"
```

To accept one finding, add `// parrot-ignore PAR004 reason` on the line or the
line above it. To accept old findings in bulk, run
`parrot --write-baseline .parrot-baseline.json`, then pass
`--baseline .parrot-baseline.json` on later runs.

## Commands

| Command or flag | Purpose |
|---|---|
| `parrot` | Audit the working tree against `HEAD`. |
| `parrot diff [RANGE]` | Audit a branch, commit, or range. |
| `parrot check [RANGE]` | Alias for `diff`; add `--static-only` for static checks only. |
| `parrot install-agent` | Write agent skill files and a Stop hook. |
| `parrot mcp` | Run a small stdio MCP server so coding agents can call Parrot. |
| `--tui` | Browse findings, survivors, and mutants in an interactive terminal view. |
| `--full-suite` | Run every test for each language instead of the narrowed scope. |
| `--cargo-features <list>` | Add `--features` to Rust runs, so feature-gated tests compile. |
| `--all-features` | Run Rust tests with `--all-features`. |
| `--dry-run` | Print the mutant plan and run nothing. |
| `--max-mutants N` | Cap mutation work. Default: `25`; `0` disables it. |
| `--fail-on <policy>` | Exit `1` on `none`, `errors`, `findings` (default), or `survivors`. |
| `--baseline <file>` | Accept findings and survivors recorded in a baseline file. |
| `--format <format>` | Output `text`, `json`, `sarif`, `github`, `markdown`, or `html`. |

Full reference: [docs/CLI.md](docs/CLI.md).

## Documentation

| Document | Contents |
|---|---|
| [Website](https://ghassan-gaidi.github.io/parrot/) | All docs in one place. |
| [docs/RULES.md](docs/RULES.md) | PAR001–PAR011: triggers, examples, fixes. |
| [docs/MUTATION.md](docs/MUTATION.md) | Operators, isolation, timeouts, survivor workflow. |
| [docs/AGENTS.md](docs/AGENTS.md) | Claude Code, Codex, and Cursor setup. |
| [docs/EVALUATION.md](docs/EVALUATION.md) | Real-PR evaluation: false-positive rate and survivor accuracy. |
| [docs/SEEDED_STUDY.md](docs/SEEDED_STUDY.md) | Measured precision and recall on a labelled corpus. |
| [docs/CASE_STUDY_FD.md](docs/CASE_STUDY_FD.md) | Audit of a real Rust pull request, with triage. |
| [docs/CASE_STUDY_STARLETTE_ZUSTAND.md](docs/CASE_STUDY_STARLETTE_ZUSTAND.md) | Audits of real Python and TypeScript pull requests. |
| [docs/BENCHMARKS.md](docs/BENCHMARKS.md) | Throughput and comparison with cargo-mutants. |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Pipeline, modules, snapshots, extension points. |
| [CHANGELOG.md](CHANGELOG.md) | Release history. |

## Development

```sh
cargo test
cargo clippy --all-targets
cargo build --release
```

## License

[MIT](LICENSE)
