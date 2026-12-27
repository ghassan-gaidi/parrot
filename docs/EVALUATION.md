# Real-world PR evaluation

This is the trust-gate evaluation for the 1.0.0 release: Parrot's static audit
run on merged pull requests from public repositories, with every finding
triaged by hand, plus mutation-mode runs on a subset of those PRs. The raw
static data is under `studies/real_pr_eval/`:

- `results.json` - the final 60-PR run (one entry per PR, with findings and
  timing).
- `results_before_fixes.json` - the first run on the same corpus, before the
  defects it exposed were fixed.
- `triage.json` - the verdict and reason for each finding in `results.json`.

## Corpus

The harness `scripts/evaluate_prs.py` fetches merged PRs via the GitHub API,
keeps those that touch at least one test file and at least one supported source
file, checks out the PR's merge base and head in a shallow clone, and runs:

```sh
parrot diff BASE..HEAD --static-only --format json
```

| Language | Repositories | Merged PRs | Findings |
|---|---|---:|---:|
| TypeScript / JavaScript | ky, zustand, ofetch, zod, hono | 20 | 7 |
| Python | httpx, multidict, itsdangerous, starlette, packaging | 20 | 7 |
| Rust | log, anyhow, thiserror, semver, bitflags | 20 | 12 |
| **Total** | **15** | **60** | **26** |

Four PRs per repository are selected from recent merged PRs that touch tests,
ordered by GitHub's "recently updated" search. Merge dates span 2019-2026; one
old PR (`encode/httpx#1`, the 2019 initial import) appears because it was
updated recently. Each PR's diff range matched the PR's changed files
(`range_files_match: true` for all 60).

## Results after triage

| Rule | Findings | True positives | False positives | False-positive rate |
|---|---:|---:|---:|---:|
| PAR001 (no assertions / raises only) | 14 | 14 | 0 | 0% |
| PAR002 (existence or truthiness only) | 1 | 1 | 0 | 0% |
| PAR005 (unreviewed generated output) | 7 | 7 | 0 | 0% |
| PAR009 (removed or weakened test) | 4 | 2 | 2 | 50% |
| **Total** | **26** | **24** | **2** | **7.7%** |

- **Finding-level false-positive rate: 2/26 = 7.7%** (precision 92.3%).
- **PR-level:** 50 of 60 PRs (83%) produced no findings. 10 PRs produced at
  least one finding. One PR (`sindresorhus/ky#874`) produced only the two
  false positives. The other 9 flagged PRs had at least one true positive.
- **Time-to-first-result:** a single PR static run takes a median of
  **169 ms** inside Parrot (p95 445 ms, max 868 ms). Process wall time
  including startup has a median of **182 ms** (p95 470 ms, max 887 ms). All
  60 PRs together took 13.2 s of Parrot run time. The median diff touched 2
  scanned files (max 16).
- **Exit behavior:** 50 runs exited 0 (no findings), 10 exited 1 (findings).

### What the true positives are

- **PAR001 (14):** 11 are Rust macro compile/smoke tests in `rust-lang/log`
  (`tests/macros.rs`) that invoke `log!` and `all_log_macros!` without any
  assertion. They match the rule definition (exercise code, no assertion) but
  are low-value warnings for this repository. The other 3 are raises-only tests
  (`pytest.raises` around a call, with no check on resulting state) in
  `encode/httpx` and `aio-libs/multidict`; PAR001 deliberately covers
  raises-only tests.
- **PAR002 (1):** `dtolnay/anyhow#467` asserts
  `assert!(m::f(1).is_ok())` - existence/truthiness only, by design.
- **PAR005 (7):** 4 inline snapshots in a new zod test file (`zod#6828`), 3
  hardcoded expected output blobs in httpx tests (`httpx#482`, `httpx#3672`)
  with no snapshot fixture. The rule documentation explicitly includes inline
  snapshots in new test files.
- **PAR009 (2):** `httpx#1` rewrote `test_stream_response` from 6 assertions
  to 3 (dropping `is_closed` and repeated-body checks); `zod#6832` rewrote a
  test from 3 `expect` calls to 2 in a revert PR. Both are genuine count drops
  worth reviewer attention.

### The false positives

Both are PAR009 warnings in `sindresorhus/ky#874`:

- `RateLimit-Reset is treated the same as Retry-After` was reported as
  removed. The PR replaced it with new RateLimit-Reset tests (for example
  `RateLimit-Reset delay seconds are respected like Retry-After`) that carry
  the same intent in different words. The name-similarity heuristic misses
  that synonym rewrite.
- `totalTimeout with retryOnTimeout: true caps total time across retries` was
  reported as having fewer assertions (3 -> 2). The PR merged two `t.true(...)`
  invariants into one combined `&&` assertion. No check was removed; the count
  is lower but the "weakened test" implication is wrong.

Both are warning severity; the removal finding needs a synonym-aware rename
check or cross-language token matching, and the fewer-assertions finding needs
to recognize equivalent merged boolean conditions.

## Defects the evaluation exposed and fixed

The first run on the same 60 PRs produced **91 findings** (PAR001 45, PAR009
22, PAR002 17, PAR005 7). Triaging them exposed these parser defects, all
fixed before the final run (91 -> 26 findings):

- TypeScript/JavaScript matchers were incomplete: AVA `t.is`/`t.true`/
  `t.throwsAsync`, chai `.deep.eq`, jest-dom `toBeInTheDocument`, and mock
  matchers such as `toHaveBeenCalledOnce` were not recognized as assertions.
  This produced most of the PAR001/PAR002 noise in ky, ofetch, hono, and
  zustand.
- A `try/catch` inside a callback argument (for example an IIFE computing an
  expected value) was counted as a catch-only assertion, inflating old
  assertion counts in zustand and hiding the real count.
- Python decorators caused a decorated test to be extracted twice, with one
  duplicate and a wrong name (httpx).
- Rust treated any attribute containing `test` as a test marker, so
  `#[cfg(test)]` helper functions were audited as tests. Plain assertion
  helpers (`assert(...)`) and same-file helpers (`case(...)`, `filter(...)`,
  including transitive calls) were not recognized.
- PAR009 reported dynamically named tests (`<anonymous at line:col>`), renamed
  tests, and tests moved to another changed test file as removals. It now uses
  name similarity (including same position with a shared keyword and folding
  into an existing test name) and a cross-file moved-test check.

## Survivor accuracy on real PRs

The static corpus above ran in `--static-only` mode. To measure mutation
survivors on real PRs, 25 merged PRs from the same corpus repositories were
selected for mutation runs (dependencies installed in each checkout, baseline
test command green). Two `unjs/ofetch` PRs were excluded because their
baseline tests fail under the evaluation environment (Node 24 changed the 404
status text and the 204 body), not because of the PR. The remaining **23 PRs**
were measured with:

```sh
parrot diff BASE..HEAD --format json --no-cache --max-mutants 25 \
  --timeout-multiplier 3 --fail-on none
```

The raw data is under `studies/real_pr_mutation/`:

- `sample.json` - the 23 measured PRs and the 2 exclusions.
- `results.json` - the final mutation-mode run per PR, with all mutants.
- `results_before_fixes.json` - the run before the scope and neutral-tail
  defects below were fixed (`bitflags#489` and `rust-lang/log#727`).
- `full_suite.json` - each survivor re-run against the repository's full test
  suite (`scripts/triage_survivors.py`).
- `triage.json` - the hand verdict and reason for every survivor.

### Mutation-mode results

| Language | PRs measured | PRs with mutants | Mutants | Killed | Survived |
|---|---:|---:|---:|---:|---:|
| TypeScript / JavaScript | 5 | 3 | 35 | 35 | 0 |
| Python | 5 | 4 | 40 | 40 | 0 |
| Rust | 13 | 8 | 51 | 34 | 17 |
| **Total** | **23** | **15** | **126** | **109** | **17** |

All runs finished with `0` timed out and `0` skipped, using the default timeout
multiplier (`3`). Wall time per PR with mutants ranged from 9 s to 81 s on a
2-vCPU machine (median 34 s); most of that time is the first cold build or
dependency setup in an isolated copy, not the mutants themselves.

Eight PRs had no mutants in their diff (the added production lines contained no
mutated operator or literal); they are kept in the results as measured runs
with `0` mutants.

### Survivor triage

Each of the 17 survivors was applied to its PR head checkout and the
repository's full test suite was run:

| Verdict | Survivors | Share |
|---|---:|---:|
| Real coverage gap (full suite still passes) | 7 | 41% |
| Equivalent mutant (no observable behavior change) | 2 | 12% |
| Scope-caused false survivor (full suite kills it) | 8 | 47% |
| **Total** | **17** | |

- **Real gaps (7):** one in `rust-lang/log#727` (`into_kvs` returning `None`
  instead of `Some(self)` drops structured key-values) and six in
  `dtolnay/thiserror#459` (turbofish depth boundary, decrement, and four
  `||`-to-`&&` flips in the `begin_expr` token chain). In each case the
  repository's full suite still passes; the changed behavior is not pinned by
  any test.
- **Equivalent (2):** both are `MUT_BOOL_FLIP` mutants on the `false` return
  values of `closes_turbofish` in `thiserror#459`. The value is only read when
  the current token is `>`, so the mutated branch cannot change the result.
- **Scope-caused (8):** all in `rust-lang/log#727`. Parrot scoped Rust runs to
  the changed test file (`tests/macros.rs`); the full suite also runs the unit
  tests and `tests/integration.rs`, which kill all eight. The one real gap in
  the same PR (M001) survives the full suite.

On the labelled seeded corpus ([SEEDED_STUDY.md](SEEDED_STUDY.md)), survivor
accuracy was 15/15 real gaps with 0 equivalents; on this real-PR subset it is
7 real gaps, 2 equivalents, and 8 scope-caused false survivors out of 17. The
real-PR result is smaller and noisier, and exposes the limitation below.

### Defects the mutation evaluation exposed and fixed

- **Rust integration-test scope.** `src/tests/<name>.rs` (a unit-test module)
  was treated as a cargo `--test <name>` target, so `bitflags#489` failed its
  baseline with `no test target named iter_equal_names`. Nested fixtures such as
  trybuild's `tests/ui/*.rs` were also treated as test-name filters, which runs
  zero tests and can pass vacuously. `rust_scope` now uses `--test <name>` only
  for a file directly inside `tests/`, uses a name filter for `src/` modules,
  and ignores nested fixture files (falling back to the full suite).
- **Rust compile time counted against the test timeout.** A mutant's crate
  rebuild is much slower than the tests. `anyhow#452` timed out when the
  baseline-scaled timeout covered compilation; Rust runs now compile first with
  `cargo test --no-run` under a separate 180 s budget, and a compile failure is
  reported as killed (`compile error`).
- **Equivalent neutral tail returns.** `None` as a Rust tail expression was
  mutated to `Default::default()`, which is also `None`. This produced one
  equivalent survivor in `bitflags#489` and one in `log#727`. Neutral tail
  values (`None`, `false`, `()`, `vec![]`, `0.0`, strings) are no longer
  mutated. After the fix, `bitflags#489` has 6 mutants and 0 survivors, and
  `log#727` has 9 mutants instead of 10.

## Limitations

- Triage was done by one reviewer (the author) using the rule definitions in
  [RULES.md](RULES.md). Findings that match a rule's documented definition
  (raises-only tests, inline snapshots in new test files, smoke tests with no
  assertions) are counted as true positives even when they are low-value.
- The static corpus is a convenience sample of 15 well-known libraries, 4 PRs
  each; it is not a random sample of all merged PRs. The mutation subset (23
  PRs) is smaller and depends on which checkouts had working dependencies in
  the evaluation environment.
- Mutation mode scopes Rust runs to the changed test files only. When a PR
  changes production code and only one test file, tests elsewhere in the suite
  are not run, which produced 8 of the 17 survivors above (all false). The same
  risk applies to JavaScript and Python when no test file changed and call-based
  test selection does not find the tests.
- Two `ofetch` PRs could not be measured because their baseline tests fail on
  Node 24 in the evaluation environment; they are listed in `sample.json`.
- The harness uses the GitHub search API and a shallow clone per repository;
  the checkout is detached at each PR's head commit.

## Reproduce

```sh
# Static corpus. Requires gh (authenticated) and git; reuses /tmp/parrot-pr-eval.
python3 scripts/evaluate_prs.py \
  --parrot target/release/parrot \
  --out studies/real_pr_eval/results.json \
  --per-repo 4 --per-language 20

# Mutation subset. Checkouts must have dependencies installed.
python3 scripts/evaluate_mutation_prs.py \
  --parrot target/release/parrot \
  --sample studies/real_pr_mutation/sample.json \
  --work /tmp/parrot-mut-eval \
  --out studies/real_pr_mutation/results.json

# Re-run every survivor against the repository's full suite.
python3 scripts/triage_survivors.py \
  --work /tmp/parrot-mut-eval \
  --results studies/real_pr_mutation/results.json \
  --out studies/real_pr_mutation/full_suite.json
```
