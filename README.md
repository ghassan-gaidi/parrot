# parrot

**Diff-scoped audits for tests that pass without verifying.**

`parrot` is a zero-config Rust CLI for TypeScript/JavaScript, Python, and Rust.
It looks only at the tests and production lines touched by a git diff, flags
**parroted tests** — tests written to satisfy a prompt or coverage number rather
than prove behavior — and mutation-tests the changed production code against the
project's own suite.

No config file. No network at runtime. No source uploads.

**Docs:** [Rules](docs/RULES.md) · [Mutation](docs/MUTATION.md) · [CLI](docs/CLI.md) · [Architecture](docs/ARCHITECTURE.md) · [Benchmarks](BENCHMARKS.md)

## Install

Requirements:

- Rust 1.85+ (build only)
- `git`
- `tar` (range-mode snapshots)
- Your project's test runner: `cargo test`, `pytest`, Vitest, or Jest

From the repository root:

```sh
cargo install --path .
```

Or run the release binary directly:

```sh
cargo build --release
./target/release/parrot
```

## Quick start

```sh
cd ../my-project

parrot                              # working tree vs HEAD
parrot check --static-only          # lint only, no test runs
parrot diff main..HEAD              # audit a committed range
parrot diff main..HEAD --dry-run    # show the mutant plan, run nothing
```

Abridged output:

```text
parrot 0.1.0 — diff-scoped test audit (main..HEAD)
repo: /work/api  files: 3  time: 48ms

static: 1 finding(s)
  PAR004 warning tests/pricing.test.ts:18  applies a discount
    oracle mirrors the implementation of 'applyDiscount'
    > expect(applyDiscount(100, 0.1)).toBe(100 - 100 * 0.1);
    fix: derive the expected value from a specification, example, or literal

mutation [vitest]: baseline passed (12 tests, 640ms) — scope tests/pricing.test.ts
  4 mutant(s): 3 killed, 1 survived, 0 timed out, 0 skipped

  SURVIVED MUT_ARITH  src/pricing.ts:22  in applyDiscount()
    arithmetic: * becomes /
    --- a/src/pricing.ts
    +++ b/src/pricing.ts
    ...
    passing tests: tests/pricing.test.ts > keeps the discount bounded

summary: 1 finding(s), 4 mutant(s) — 3 killed, 1 survived, 0 timed out, 0 skipped, 892ms
```

## What it finds

| Rule | Severity | Catches |
|---|---|---|
| `PAR001` | error | Tests that call code but assert nothing, or only assert that something throws. |
| `PAR002` | warning | Existence-only or truthiness-only assertions (`not null`, `toBeTruthy`, `assert x`). |
| `PAR003` | error | Tests that mock the production function changed in this diff, then assert on the mock. |
| `PAR004` | warning | Expected values that mirror the changed implementation instead of an independent oracle. |
| `PAR005` | warning | New inline snapshots or large hardcoded output blobs with no reviewed fixture. |

See [docs/RULES.md](docs/RULES.md) for triggers, examples, and fixes.

## Mutation testing

`parrot` mutates only operators on added lines inside changed production
functions, then runs the relevant tests against each mutant.

| Operator | Change |
|---|---|
| `MUT_GUARD_DELETE` | Neutralizes an early-return guard to `false` / `False`. |
| `MUT_BOUNDARY` | Flips comparisons such as `<` ↔ `<=`, `==` ↔ `!=`, `in` ↔ `not in`. |
| `MUT_COND_INVERT` | Negates an `if` condition; flips boolean AND/OR operators. |
| `MUT_RETURN_ZERO` | Replaces a returned value or implicit return with a neutral value. |
| `MUT_ARITH` | Swaps `+`/`-` and `*`/`/`; turns a constant `1` into `0`. |

A mutant is **killed** when the suite fails and **survives** when it still
passes. Survivors are reported with the changed line, a diff, and the tests that
were passing. See [docs/MUTATION.md](docs/MUTATION.md) for the execution model.

> [!TIP]
> Use `--dry-run` to inspect the capped mutant plan without running tests, or
> `--max-mutants 0` to disable mutation entirely while keeping static checks.

## Commands and options

| Command / flag | Purpose |
|---|---|
| `parrot` | Audit the working tree against `HEAD`. |
| `parrot diff [RANGE]` | Audit a range; tests run against the range's right-hand revision. |
| `parrot check [RANGE]` | Same as `diff`, with an explicit static-only switch. |
| `--static-only` | Run only PAR001–PAR005; never execute tests. |
| `--format text or json` | Human report or machine-readable JSON. Default: `text`. |
| `--max-mutants N` | Cap the mutant plan. Default: `25`; `0` disables mutation. |
| `--timeout-multiplier X` | Per-mutant timeout = baseline × X (minimum 1s). Default: `3`. |
| `--fail-on-survivors` | Exit `1` when any mutant survives. |
| `--jobs N` | Parallel workers for JS/Python. Default: CPUs, capped at 4. Rust runs serially. |
| `--dry-run` | Print the plan without running a baseline or mutants. |
| `--quiet` | Suppress progress on stderr. |

Full reference: [docs/CLI.md](docs/CLI.md).

## Diff scoping

- **Working-tree mode** (default) compares `HEAD` with your working tree,
  including untracked files.
- **Range mode** (`parrot diff main..HEAD`) reads changed files at the right-hand
  revision, materializes that revision, and runs tests there. Dirty tracked files
  and untracked tests do not leak into the audit.
- **No changed tests?** The full suite is used as the baseline. With changed test
  files, pytest, Vitest, and Jest are scoped to those files; Rust uses a test-name
  filter when exactly one test file changed, otherwise the full suite.

Range snapshots overlay gitignored paths (dependencies, build outputs, and other
ignored local files such as `node_modules`, `.venv`, and `target`) so the
project's runner still works.

## Supported runners

| Language | Runner | Notes |
|---|---|---|
| Rust | `cargo test` | Serial workers reuse one incremental target directory. |
| Python | `pytest` | Prefers `.venv`/`venv`; otherwise `python3 -m pytest`. |
| TypeScript / JavaScript | Vitest or Jest | Resolved from `node_modules/.bin`; JSON reporter used. |

`parrot` does not install dependencies. Run your normal setup (`npm install`,
`uv sync`, …) first.

## Safety

- Each worker gets an isolated hardlink copy of the project.
- Mutations are written to a temporary file and atomically renamed, so hardlinked
  originals are never corrupted.
- Every touched file is registered for restoration; RAII guards and
  SIGINT/SIGTERM handlers restore the tree and clean temp copies.
- Test commands run in their own process group and are killed on timeout.
- Exit code `130` on interruption.

A `SIGKILL` cannot be caught; run destructive test suites in a disposable
checkout if that risk matters.

## Exit codes

| Code | Meaning |
|---|---|
| `0` | Clean: no findings, no survivors requiring failure. |
| `1` | Static findings, or survivors when `--fail-on-survivors` is set. |
| `2` | Usage, git, or internal error. |
| `3` | Baseline tests failed; mutation was not attempted. |
| `130` | Interrupted. |

## JSON output

`--format json` writes one report to stdout. Top-level keys include `version`,
`mode`, `repo`, `duration_ms`, `files_scanned`, `static_findings`, `mutation`,
`mutants_generated`, `dry_run`, `planned_mutants`, and `summary`. See
[docs/CLI.md](docs/CLI.md#json-shape) for the nested shape.

## Performance

Measured on the development machine; reproduce with
`cargo bench --bench oss_corpus` on the reference corpus.

| Workload | Time |
|---|---|
| 403 changed files, static parse + rules | **102 ms** |
| 395 changed files, end-to-end static run | **182 ms** |
| 6 Rust mutants, isolated baseline + runs | **1.07 s** |

Full methodology and caveats: [BENCHMARKS.md](BENCHMARKS.md).

## Limits

- PAR rules are AST heuristics, not a proof of test quality.
- Mutation covers the five operators above; it is not a full mutation engine.
- Range snapshots omit `.git` metadata and submodules; tests that inspect git
  history need working-tree mode.
- Cold Vitest runs can exceed 3 seconds because each mutant pays runner startup.
- There is no config file or suppression syntax; findings are intentionally
  advisory and deterministic.

## Documentation

| Document | Contents |
|---|---|
| [docs/RULES.md](docs/RULES.md) | PAR001–PAR005: triggers, examples, fixes. |
| [docs/MUTATION.md](docs/MUTATION.md) | Operators, isolation, timeouts, survivor workflow. |
| [docs/CLI.md](docs/CLI.md) | Flags, range syntax, exit codes, JSON shape, CI examples. |
| [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) | Pipeline, modules, range snapshots, extension points. |
| [BENCHMARKS.md](BENCHMARKS.md) | Measured results and reference corpora. |

## Development

```sh
cargo test                 # unit + integration tests (real git repos and test runs)
cargo clippy --all-targets
cargo build --release
cargo bench --bench oss_corpus
```

Integration fixtures live under `tests/fixtures/`. Benchmark corpus fetchers are
in `scripts/` and write to the gitignored `data/` and `refs/` directories.

## License

MIT
