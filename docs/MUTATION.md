# Mutation testing

Mutation testing checks whether the test suite actually constrains the changed
production code. `parrot` applies a small, deterministic set of mutations to
operators on added lines, runs the relevant tests for each one, and reports
whether the suite noticed.

## What gets mutated

- Only **production functions** whose span overlaps an added line.
- Only **operators and literals on added lines** — unchanged code is untouched.
- Test files are excluded from mutation generation.
- Duplicate mutants (same file, byte range, replacement) are removed.
- Mutants that make the file fail to parse are dropped, so invalid-syntax
  no-ops cannot show up as trivially killed.
- The plan is sorted by operator priority, file, position, and replacement, then
  capped by `--max-mutants` (default `25`). IDs are assigned as `M001`, `M002`, …

This keeps a diff-scoped run fast and focused, unlike whole-function or
whole-repository mutation tools.

## Operators

| Operator | Mutations | Example |
|---|---|---|
| `MUT_GUARD_DELETE` | Replaces an `if` condition guarding an early `return`/`throw`/`raise`/`panic`/`Err(...)` with `false` / `False`. | `if (!user) return;` → `if (false) return;` |
| `MUT_BOUNDARY` | Flips boundaries and equality: `<`↔`<=`, `>`↔`>=`, `==`↔`!=`, `===`↔`!==`; Python `is`↔`is not`, `in`↔`not in`. | `total < limit` → `total <= limit` |
| `MUT_COND_INVERT` | Negates an `if` condition and flips boolean AND/OR operators. | `if (a && b)` → `if (!(a && b))` |
| `MUT_RETURN_ZERO` | Replaces a return value or implicit return with a neutral value: `undefined`, `None`, or `Default::default()`. | `return price * qty` → `return undefined` |
| `MUT_ARITH` | Swaps `+`↔`-`, `*`↔`/`; turns a constant `1` into `0`. | `subtotal + tax` → `subtotal - tax` |
| `MUT_BOOL_FLIP` | Flips boolean literals `true`↔`false`. | `if (ok === true)` → `if (ok === false)` |
| `MUT_EMPTY_STRING` | Replaces a returned string literal with `""`. | `return "gold"` → `return ""` |

Already-neutral returns (`0`, `None`, `null`, `false`, `()`, `""`, `vec![]`, …)
and already-zero literals are not mutated, including Rust tail expressions such
as `None` (which would otherwise become the equivalent `Default::default()`).
Rust tail expressions and concise arrow-function bodies count as implicit
returns.

## Execution model

1. **Baseline.** The selected test scope runs once in an isolated copy. If it
   fails or runs zero tests, mutation is skipped and the command exits `3`.
2. **Per-mutant run.** Each mutant is applied inside a worker copy, the tests run,
   and the original bytes are restored before the next mutant. For Rust, a
   scoped `cargo test --no-run` compile step runs first with its own 180 s budget,
   so the per-mutant timeout only bounds test execution, not recompilation.
3. **Classification.** A failing test run kills the mutant; a passing run means it
   survived. To rule out a flaky pass, a survivor is applied and run once more,
   and is reported only if the second run also passes. Disable that with
   `--no-confirm-survivors` or `confirm_survivors = false` in `.parrot.toml`.
   A mutant that does not compile is reported as skipped, not killed. Timeouts and setup failures are reported separately.

Timeouts are `max(1s, baseline duration × --timeout-multiplier)` (default
multiplier `3`). Test commands run in their own process group, so a hung suite is
killed with its children.

Rust runs serially to reuse one incremental `target/` directory. JavaScript and
Python use up to `--jobs` workers (default: available CPUs, capped at 4).

## Speed: test selection and caching

**Test selection.** All three languages scan unchanged test files for tests
that call a changed production function and scope the run to those files
(changed test files stay in scope too). The search is capped at 400 candidate
test files per run. Disable with `--no-test-selection` or
`test_selection = false` in `.parrot.toml`.

**Rust scope.** When the scope is a single Rust integration test file
(`tests/<name>.rs`), cargo runs that target together with the library unit
tests (`cargo test --lib --test <name>`). Changed integration tests are often
not the only tests that cover a changed function. If the narrowed scope still
misses tests, use `--full-suite` (or `full_suite = true`) to run every test for
the language.

**Rust features.** Cargo tests behind a feature flag are not compiled by a
default `cargo test` run. When the changed code or its tests need optional
features, pass `--cargo-features a,b` (or `--all-features`) to add
`--features a,b` (or `--all-features`) to the baseline, compile, and mutant
commands, or set `cargo_features = ["a", "b"]` / `all_features = true` in
`.parrot.toml`. In the real-PR study, all 8 scope-caused false survivors came
from tests behind the `kv` features and disappeared in the full-suite run that
enabled them.

**Incremental cache.** Each mutant result is stored in `.parrot/cache.json`
(add `.parrot/` to `.gitignore`) under a key built from the language, file,
byte range, operator, replacement, a hash of the mutated file's source, and a
fingerprint of the test scope (runner selection plus every in-scope test file's
content). A repeated run on unchanged code reuses the stored status and
passing tests without rerunning the mutant; the baseline still runs once.
Disable with `--no-cache` or `cache = false`. The cache is local and safe to
delete at any time.

## Statuses

| Status | Meaning |
|---|---|
| `KILLED` | At least one scoped test failed against the mutant. |
| `SURVIVED` | The suite still passed; the behavior is unconstrained. |
| `TIMED_OUT` | The mutant exceeded its timeout. Usually treated as suspicious. |
| `SKIPPED` | The mutant could not be applied or the command could not start. |
| `BASELINE_FAILED` | The baseline was red, so no mutant result is meaningful. |

Text reports show these statuses in uppercase. JSON uses lowercase values:
`killed`, `survived`, `timed_out`, `skipped`, and `baseline_failed`.

Text and Markdown reports show the surviving mutant's diff, a group, a one-line
hint for its operator (for example "no test checks values at and around this
boundary"), and the passing test names, which are the fastest clue about which
test should have caught it. JSON results include `"cached": true` for entries
reused from the cache, and `summary.cached` counts them.

Each survivor has a group (`survivor_group` in JSON):

| Group | Meaning |
|---|---|
| `no_coverage` | No test in the repository calls the changed function. Start here. |
| `needs_test` | Tests call the function, but none of them pins the mutated behavior. |

Text, Markdown, HTML, and TUI views list survivors in that group order
(`no_coverage` first) and print a count line such as
`groups   1 no_coverage · 2 needs_test`. JSON keeps the generation order; each
survivor has its own `survivor_group` value.

## Dry run

Use `--dry-run` to review the plan without starting a test process:

```sh
parrot diff main..HEAD --dry-run
```

```text
mutation: 2 mutant(s) planned (dry run)
  M001 MUT_BOUNDARY  src/pricing.ts:14  applyDiscount()
    boundary: < becomes <=
  M002 MUT_ARITH  src/pricing.ts:22  applyDiscount()
    arithmetic: * becomes /
```

The same plan appears in JSON as `planned_mutants`, with `dry_run: true`.
`--max-mutants 0` disables mutation entirely.

## Tuning

```sh
# Spend more time only on the most suspicious operator classes
parrot diff main..HEAD --max-mutants 10 --timeout-multiplier 5

# Make CI fail when behavior is unconstrained
parrot diff origin/main...HEAD --fail-on-survivors

# Keep static checks and skip test execution entirely
parrot check --static-only

# More parallel workers for a JS/Python diff
parrot diff main..HEAD --jobs 8
```

Survivors are not automatically defects: a survivor may be an equivalent mutant,
an intentionally unconstrained edge case, or a real missing test. Start with the
reported line and the passing tests, add a focused assertion, and rerun. Use
`--full-suite` when you suspect the narrowed test scope missed a test that
covers the changed function, or `--cargo-features` / `--all-features` when the
project gates tests or code behind cargo features.
