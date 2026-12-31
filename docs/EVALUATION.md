# Real-world PR evaluation

This page records how Parrot performs on merged pull requests from public
repositories: the static audit with every finding triaged by hand, plus
mutation-mode runs on a subset of those PRs. The study was measured twice on
the same PRs and commits:

- **1.0 run** - the release build (`results.json`).
- **1.2 run** - the development build on `main` after the survivor-accuracy,
  report, and rule fixes (`results_1.2.json`). This is the current set of
  numbers.

The raw static data is under `studies/real_pr_eval/`:

- `results_1.2.json` - the 60-PR run on the 1.2 build (one entry per PR, with
  findings and timing).
- `triage_1.2.json` - the verdict and reason for each finding in
  `results_1.2.json`.
- `results.json` - the 60-PR run on the 1.0 build.
- `triage.json` - the verdict and reason for each finding in `results.json`.
- `results_before_fixes.json` - the first run on the same corpus, before the
  defects it exposed were fixed.

## Corpus

The harness `scripts/evaluate_prs.py` fetches merged PRs via the GitHub API,
keeps those that touch at least one test file and at least one supported source
file, checks out the PR's merge base and head in a shallow clone, and runs:

```sh
parrot diff BASE..HEAD --static-only --format json
```

The 1.2 run used `--from-results studies/real_pr_eval/results.json` so that it
ran on exactly the same 60 PRs and commits as the 1.0 run.

| Language | Repositories | Merged PRs | Findings (1.2) | Findings (1.0) |
|---|---|---:|---:|---:|
| TypeScript / JavaScript | ky, zustand, ofetch, zod, hono | 20 | 5 | 7 |
| Python | httpx, multidict, itsdangerous, starlette, packaging | 20 | 7 | 7 |
| Rust | log, anyhow, thiserror, semver, bitflags | 20 | 12 | 12 |
| **Total** | **15** | **60** | **24** | **26** |

Four PRs per repository are selected from recent merged PRs that touch tests,
ordered by GitHub's "recently updated" search. Merge dates span 2019-2026; one
old PR (`encode/httpx#1`, the 2019 initial import) appears because it was
updated recently. Each PR's diff range matched the PR's changed files
(`range_files_match: true` for all 60).

## Results after triage (1.2 build)

| Rule | Findings | True positives | False positives | False-positive rate |
|---|---:|---:|---:|---:|
| PAR001 (no assertions / raises only) | 14 | 14 | 0 | 0% |
| PAR002 (existence or truthiness only) | 1 | 1 | 0 | 0% |
| PAR005 (unreviewed generated output) | 7 | 7 | 0 | 0% |
| PAR009 (removed or weakened test) | 2 | 2 | 0 | 0% |
| **Total** | **24** | **24** | **0** | **0%** |

- **Finding-level false-positive rate: 0/24 = 0%** (measured on this corpus).
- **PR-level:** 51 of 60 PRs (85%) produced no findings. 9 PRs produced at
  least one finding, and each of those 9 has at least one true positive.
- **Time-to-first-result:** a single PR static run takes a median of
  **103 ms** inside Parrot (p95 404 ms, max 427 ms). Process wall time
  including startup has a median of **115 ms** (p95 423 ms, max 440 ms). All
  60 PRs together took 8.5 s of Parrot run time. The median diff touched 2
  scanned files (max 16). These timings were measured on the same machine as
  the 1.0 run, with the checkout directory and file caches already warm.
- **Exit behavior:** 51 runs exited 0 (no findings), 9 exited 1 (findings).
- **Severity:** 21 warnings and 3 errors. The 3 errors are the raises-only
  tests; the 11 macro smoke tests are now warnings.

### What the true positives are

- **PAR001 (14):** 11 are Rust macro smoke tests in `rust-lang/log`
  (`tests/macros.rs`, PRs #673 and #724) that call `log!` and
  `all_log_macros!` with no assertion. They match the rule definition and are
  reported as warnings with an `ignore_tests` hint. The other 3 are raises-only
  tests (`pytest.raises` around a call, with no check on resulting state) in
  `encode/httpx` and `aio-libs/multidict`; PAR001 deliberately covers
  raises-only tests.
- **PAR002 (1):** `dtolnay/anyhow#467` asserts `assert!(m::f(1).is_ok())` -
  existence/truthiness only, by design.
- **PAR005 (7):** 4 inline snapshots in a new zod test file (`zod#6828`), 3
  hardcoded expected output blobs in httpx tests (`httpx#482`, `httpx#3672`)
  with no snapshot fixture. The rule documentation explicitly includes inline
  snapshots in new test files.
- **PAR009 (2):** `httpx#1` rewrote `test_stream_response` from 6 assertions
  to 3 (dropping `is_closed` and repeated-body checks); `zod#6832` rewrote a
  test from 3 `expect` calls to 2 in a revert PR. Both are genuine count drops
  worth reviewer attention.

### Change since the 1.0 run

The 1.0 run produced 26 findings, including 2 false positives (both PAR009 in
`sindresorhus/ky#874`) and 14 PAR001 errors. The 1.2 run produces 24 findings
with 0 false positives:

- The reworded rename in `ky#874` (`RateLimit-Reset is treated the same as
  Retry-After`) is now accepted as a rename by the name-similarity containment
  check. That finding is gone.
- The merged-assertion finding in `ky#874` (two `t.true(...)` checks combined
  into one `a && b` check while a `throwsAsync` argument changed) is gone. The
  merged-assertion check pairs assertions with the same kind and a similar
  expression, then requires every other old expression to appear inside a new
  one. `ky#874` now has no findings.
- The 11 Rust macro smoke tests in `log#673` and `log#724` changed from error
  to warning with an `ignore_tests` hint. The 3 raises-only tests stay errors.

### First run and defects fixed before 1.0

The first run on the same 60 PRs produced **91 findings** (PAR001 45, PAR009
22, PAR002 17, PAR005 7). Triaging them exposed these parser defects, all
fixed before the 1.0 release (91 -> 26 findings):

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

The 1.2 run used the same 23 PRs, commits, and checkouts. The raw data is under
`studies/real_pr_mutation/`:

- `sample.json` - the 23 measured PRs and the 2 exclusions.
- `results_1.2.json` - the mutation-mode run per PR on the 1.2 build.
- `full_suite_1.2.json` - each 1.2 survivor re-run against the repository's
  full test suite (`scripts/triage_survivors.py`).
- `triage_1.2.json` - the hand verdict and reason for every 1.2 survivor.
- `results.json`, `full_suite.json`, `triage.json` - the same files for the
  1.0 build.
- `results_before_fixes.json` - the run before the 1.0 scope and neutral-tail
  defects below were fixed (`bitflags#489` and `rust-lang/log#727`).

### Mutation-mode results

| Language | PRs measured | PRs with mutants | Mutants | Killed | Survived |
|---|---:|---:|---:|---:|---:|
| TypeScript / JavaScript | 5 | 3 | 35 | 35 | 0 |
| Python | 5 | 4 | 40 | 40 | 0 |
| Rust | 13 | 8 | 51 | 34 | 17 |
| **Total** | **23** | **15** | **126** | **109** | **17** |

The 1.2 run produced the same counts as the 1.0 run, PR by PR. All runs
finished with `0` timed out and `0` skipped, using the default timeout
multiplier (`3`). In the 1.2 run, wall time per PR with mutants ranged from 8 s
to 45 s (median 18 s) on a 2-vCPU machine with warm build caches; the 1.0 run
ranged from 9 s to 81 s (median 34 s) with cold caches. Most of that time is
the first build or dependency setup in an isolated copy, not the mutants
themselves. Each survivor was run twice (the confirmation run is on by
default), with the same counts.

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
- **Scope-caused (8):** all in `rust-lang/log#727`. Parrot's scoped run for
  `tests/macros.rs` (`cargo test --lib --test macros.rs`, default features)
  never compiles the changed `src/kv/key.rs`, because that module is behind
  the `kv` features and the scoped run does not enable them. The full suite
  with `--features std,kv,kv_sval,kv_std,kv_serde` kills all eight: six fail to
  compile and two fail `kv` unit tests. The one real gap in the same PR (M001)
  survives the full suite.

The 1.2 change that adds library unit tests to the Rust scope did not remove
these 8 survivors: the killing tests need the `kv` features, which the scoped
command does not enable.

On the labelled seeded corpus ([SEEDED_STUDY.md](SEEDED_STUDY.md)), survivor
accuracy was 15/15 real gaps with 0 equivalents; on this real-PR subset it is
7 real gaps, 2 equivalents, and 8 scope-caused false survivors out of 17. The
real-PR result is smaller and noisier, and exposes the limitation below.

### Defects the mutation evaluation exposed and fixed before 1.0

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

- The 1.2 static run reuses the 60 PRs whose triage drove the rule fixes, so its
  false-positive rate is not a held-out measurement.
- These runs predate the change that reports mutants that fail to compile as
  skipped. Rust kill counts above can include compile errors.
- Triage was done by one reviewer (the author) using the rule definitions in
  [RULES.md](RULES.md). Findings that match a rule's documented definition
  (raises-only tests, inline snapshots in new test files, smoke tests with no
  assertions) are counted as true positives even when they are low-value. The
  0% false-positive rate comes from this corpus and these rule definitions; it
  is not a guarantee for other repositories.
- The static corpus is a convenience sample of 15 well-known libraries, 4 PRs
  each; it is not a random sample of all merged PRs. The mutation subset (23
  PRs) is smaller and depends on which checkouts had working dependencies in
  the evaluation environment.
- Mutation mode scopes Rust runs to the changed test files (plus library unit
  tests when the scope is one integration test file) with default features.
  Tests behind feature flags or in other test targets are not run, which
  produced 8 of the 17 survivors above (all false). Pass `--cargo-features` or
  `--all-features` (or `cargo_features` / `all_features` in `.parrot.toml`) to
  compile feature-gated tests; the numbers above were measured without them.
  The same risk applies to JavaScript and Python when no test file changed and
  call-based test selection does not find the tests.
- Two `ofetch` PRs could not be measured because their baseline tests fail on
  Node 24 in the evaluation environment; they are listed in `sample.json`.
- The harness uses the GitHub search API and a shallow clone per repository;
  the checkout is detached at each PR's head commit. The 1.2 static run reused
  the 1.0 PR list and commits through `--from-results`, so both runs cover the
  same corpus.

## Reproduce

```sh
# Static corpus, 1.2 build on the same 60 PRs as the 1.0 run. Requires gh
# (authenticated) and git; reuses /tmp/parrot-pr-eval.
python3 scripts/evaluate_prs.py \
  --parrot target/release/parrot \
  --out studies/real_pr_eval/results_1.2.json \
  --from-results studies/real_pr_eval/results.json \
  --per-repo 4 --per-language 20

# Mutation subset, 1.2 build. Checkouts must have dependencies installed.
python3 scripts/evaluate_mutation_prs.py \
  --parrot target/release/parrot \
  --sample studies/real_pr_mutation/sample.json \
  --work /tmp/parrot-mut-eval \
  --out studies/real_pr_mutation/results_1.2.json

# Re-run every survivor against the repository's full suite.
python3 scripts/triage_survivors.py \
  --work /tmp/parrot-mut-eval \
  --results studies/real_pr_mutation/results_1.2.json \
  --out studies/real_pr_mutation/full_suite_1.2.json
```
