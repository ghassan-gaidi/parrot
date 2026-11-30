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

Already-neutral returns (`0`, `None`, `null`, `false`, `()`, …) and already-zero
literals are not mutated. Rust tail expressions and concise arrow-function
bodies count as implicit returns.

## Execution model

1. **Baseline.** The selected test scope runs once in an isolated copy. If it
   fails, mutation is skipped and the command exits `3`.
2. **Per-mutant run.** Each mutant is applied inside a worker copy, the tests run,
   and the original bytes are restored before the next mutant.
3. **Classification.** A failing test run kills the mutant; a passing run means it
   survived. Timeouts and setup failures are reported separately.

Timeouts are `max(1s, baseline duration × --timeout-multiplier)` (default
multiplier `3`). Test commands run in their own process group, so a hung suite is
killed with its children.

Rust runs serially to reuse one incremental `target/` directory. JavaScript and
Python use up to `--jobs` workers (default: available CPUs, capped at 4).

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

Text reports show the surviving mutant's diff and the passing test names, which
are the fastest clue about which test should have caught it.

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
reported line and the passing tests, add a focused assertion, and rerun.
