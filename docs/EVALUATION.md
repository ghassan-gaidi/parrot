# Real-world PR evaluation

This is the trust-gate evaluation for the 0.7.0 release: Parrot's static
audit run on merged pull requests from public repositories, with every finding
triaged by hand. The raw data is under `studies/real_pr_eval/`:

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

## Survivor accuracy

The real-PR corpus above ran in `--static-only` mode: mutation testing needs
each repository's own dependencies and test suite, which is out of scope for
the static corpus run.

Survivor accuracy is measured on the labelled seeded corpus in
[SEEDED_STUDY.md](SEEDED_STUDY.md), where both a partial and an exhaustive
suite exist for the same diff:

| Metric | Result |
|---|---:|
| Mutants generated | 39 |
| Surviving mutants reported (partial suite) | 15 |
| Survivors that are real gaps (killed by exhaustive suite) | 15/15 (100%) |
| Equivalent survivors | 0 |
| False kills (reported killed when exhaustive survived) | 0 |

So every reported survivor was a real coverage gap and none was equivalent.
This is evidence from three seeded repositories, not yet a measurement on
real-world merged PRs. Measuring mutation survivors on a real-PR subset is the
main open validation item after 0.7.0.

## Limitations

- Triage was done by one reviewer (the author) using the rule definitions in
  [RULES.md](RULES.md). Findings that match a rule's documented definition
  (raises-only tests, inline snapshots in new test files, smoke tests with no
  assertions) are counted as true positives even when they are low-value.
- The corpus is a convenience sample of 15 well-known libraries, 4 PRs each;
  it is not a random sample of all merged PRs.
- Static-only evaluation: mutation behavior, runtime cost of test suites, and
  survivor accuracy on real PRs were not measured here.
- The harness uses the GitHub search API and a shallow clone per repository;
  the checkout is detached at each PR's head commit.

## Reproduce

```sh
# Requires gh (authenticated) and git; reuses checkouts in /tmp/parrot-pr-eval.
python3 scripts/evaluate_prs.py \
  --parrot target/release/parrot \
  --out studies/real_pr_eval/results.json \
  --per-repo 4 --per-language 20
```
