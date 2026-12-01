# Seeded-corpus study: measured precision and recall

Run on **2026-12-01** with Parrot **0.1.0** against three repositories Parrot had
never been pointed at before. Unlike the two case studies, every expected result
here is known in advance: the weak tests, clean controls, and reference suites
were written for this study.

## Question

The earlier case studies produced anecdotal evidence. This study answers two
measurable questions:

1. **Static rules:** given a test that is weak by construction, does Parrot flag
   it, with the right rule? Given a test that is correct but looks similar, does
   Parrot stay quiet?
2. **Mutation stage:** given a hand-enumerated set of known-bad mutations, does
   Parrot generate them, and are the survivors it reports real test gaps rather
   than equivalent mutants?

## Targets

All three were unseen by the tool; none appears in the earlier case studies.

| Repository | Stars | Size | License | Stack |
|---|---:|---:|---|---|
| [`dtolnay/anyhow`](https://github.com/dtolnay/anyhow) | 6,790 | 1.1 MB | Apache-2.0 | Rust / `cargo test` |
| [`pallets/itsdangerous`](https://github.com/pallets/itsdangerous) | 3,146 | 0.9 MB | BSD-3-Clause | Python / `pytest`, src layout |
| [`unjs/ofetch`](https://github.com/unjs/ofetch) | 5,430 | 1.6 MB | MIT | TypeScript / `vitest` |

Pinned base revisions:

| Repository | Base | Static branch | Partial branch | Exhaustive branch |
|---|---|---|---|---|
| anyhow | `c89c9b8` | `a1f9097` | `1450282` | `8871f7d` |
| itsdangerous | `672971d` | `9ca2437` | `40783f0` | `9a56956` |
| ofetch | `1dbc37f` | `6bd4289` | `1791165` | `ef92390` |

## Corpus design

The seed files are committed under [`studies/seeded_corpus/`](../studies/seeded_corpus/).

### Static corpus

Each repository received one branch that adds a small production module and a
test file containing two labelled groups:

- **`weak_*` / `weak …`** — one test per intended rule. Names encode the expected
  rule (`weak_par003_patch_object` should be PAR003).
- **`strong_*` / `strong …`** — near-miss controls: correct tests that use the
  same APIs and often the same matchers as their weak neighbours.

The static corpus is never executed (`--static-only`), but it is valid code that
parses in its language. Counts:

| Repository | Weak cases | Strong controls | Rules covered |
|---|---:|---:|---|
| anyhow | 7 | 6 | PAR001, PAR002, PAR004, PAR005 |
| itsdangerous | 10 | 10 | PAR001–PAR005 |
| ofetch | 8 | 8 | PAR001–PAR005 |
| **Total** | **25** | **24** | PAR001–PAR005 |

Strong controls included:

- equality against an independent literal;
- message-pinned raises (`pytest.raises(..., match=)`, `toThrow("…")`,
  `should_panic(expected = "…")`);
- project assertion helpers (`assert_equal`, `assertIsPositive`, `assertTotal`);
- a truthy assertion *plus* a strong equality in the same test;
- a mock of a symbol that is not in the diff;
- general behavioral checks (`startswith`, `isinstance`, `toContain`,
  `toBeGreaterThan`).

### Mutation corpus

Each repository also received two branches sharing one seeded production
function with three guards and three return values:

```python
def tier(amount: int) -> int:
    if amount < 0:
        return 0
    if amount >= 100:
        return 10
    if amount >= 50:
        return 5
    return 1
```

**Partial suite** — three tests: one boundary assertion (`tier(0) == 1`), one
weak positivity assertion (`tier(120) > 0`), and one call with no assertion.

**Exhaustive suite** — six assertions covering `-1, 0, 49, 50, 99, 100`. This is
the ground truth: a mutant the exhaustive suite kills is a real behavioral
change and therefore a real gap when the partial suite misses it.

Hand-enumerated known-bad mutation classes, identical in all three languages:

| Class | Count |
|---|---:|
| Guard deletion (three early returns) | 3 |
| Boundary flip (`<`→`<=`, `>=`→`>` twice) | 3 |
| Condition inversion (three conditions) | 3 |
| Return-value zeroing (10, 5, 1) | 3 |
| Constant `1` → `0` | 1 |
| **Total** | **13** |

## Static results

```sh
parrot diff <base>..seed-static --static-only --format json
```

| Repository | Weak | TP | FN | FP (strong flagged) | Wrong rule | Time |
|---|---:|---:|---:|---:|---:|---:|
| anyhow | 7 | 7 | 0 | 0 | 0 | 16 ms |
| itsdangerous | 10 | 10 | 0 | 0 | 0 | 10 ms |
| ofetch | 8 | 8 | 0 | 0 | 0 | 9 ms |
| **Total** | **25** | **25** | **0** | **0** | **0** | — |

- **Recall: 25/25 = 100%**
- **Precision: 25/25 = 100%** (no strong control was flagged)
- **Rule attribution: 25/25 = 100%**

All five rules were exercised: PAR001 (8 cases), PAR002 (8), PAR003 (3),
PAR004 (3), PAR005 (3).

### Before the fixes in this study

The first static pass produced **27 findings**: the 25 weak cases plus two
PAR004 findings on weak tests whose *intended* rule was PAR003. Those two were
rule misattributions caused by the string-literal normalization bug described
below. Finding-level precision was therefore **25/27 = 92.6%**, with recall
still 100%. After the fix: 25 findings, 100% precision.

This is the main caution about the headline numbers: a single normalization bug
was enough to add 7.4 points of noise on a corpus this small.

## Mutation results

```sh
parrot diff <base>..seed-partial --max-mutants 100 --timeout-multiplier 5
parrot diff <base>..seed-exhaustive --max-mutants 100 --timeout-multiplier 5
```

| Repository | Generated | Partial killed | Partial survived | Exhaustive killed | Survivors that are real gaps | Equivalent survivors | False kills |
|---|---:|---:|---:|---:|---:|---:|---:|
| anyhow | 13 | 7 | 6 | 13 | 6 | 0 | 0 |
| itsdangerous | 13 | 7 | 6 | 13 | 6 | 0 | 0 |
| ofetch | 13 | 10 | 3 | 13 | 3 | 0 | 0 |
| **Total** | **39** | **24** | **15** | **39** | **15** | **0** | **0** |

- **Generator coverage: 13/13 hand-listed classes in every repository** (39/39).
- **Survivor precision: 15/15 = 100%** — every reported survivor is killed by the
  exhaustive reference suite, so none is equivalent.
- **Gap recall: 15/15 = 100%** — every mutant the partial suite actually failed to
  constrain was reported as a survivor.
- **False kills: 0** — no mutant was reported killed by the partial suite that
  the exhaustive suite failed to kill.

Mutation wall time for 13 mutants, warm caches:

| Repository | Partial | Exhaustive |
|---|---:|---:|
| anyhow | 4.56 s (13 mutants) | 4.68 s |
| itsdangerous | 2.17 s | 2.22 s |
| ofetch | 6.11 s | 5.84 s |

Gap recall is partly tautological: Parrot decides “survived” by running the
suite, so a correct runner will by construction report every missed mutant. The
value of the check is that it validates status parsing and isolation
end-to-end — a parsing bug would show up as a false kill or a false survivor.

## Defects found and fixed

### 1. PAR004 treated unrelated string literals as mirrors

Python normalization rendered a string as `(string " mocked ")`. The generic
`identifiers` helper then counted the node-kind token `string` as a shared
identifier, so `"mocked"` and `"negative"` had the same operator skeleton and a
0.5 identifier overlap — enough for `mirrors()` to fire.

```
PAR004  test_weak_par003_patch_object
  oracle in test 'test_weak_par003_patch_object' mirrors the implementation of 'classify'
  > assert classify(1) == "mocked"
```

String literals are now normalized to their text in every language
(`"mocked"` vs `"negative"` → different values, no mirror). This removed the two
misattributions and has a unit regression test.

### 2. Rust integration tests were scoped to zero tests

A mutant in production code built its scope from the changed test file. For
`tests/seeded_partial.rs`, Parrot passed the file stem as a **name filter**:

```text
cargo test seeded_partial
running 0 tests
test result: ok. 0 passed ... 3 filtered out
```

Cargo matches test function paths, not file stems, so the baseline “passed” with
zero tests and every mutant would have been reported as a survivor. Range mode
now selects the integration target directly:

```text
cargo test --test seeded_partial
running 3 tests
```

The baseline went from 0 to 3 tests, and a unit test covers the target
selection. Re-running `sharkdp/fd` #2100 after this change scopes to the changed
integration target (126 tests instead of the whole 291-test suite) and still
kills 9/9 mutants.

### 3. src-layout Python imported the original checkout, not the snapshot

`uv pip install -e .` writes a `.pth` with an absolute path:

```text
/tmp/parrot-seed/itsdangerous/src
```

Inside Parrot's range-mode snapshot, `import itsdangerous` therefore resolved to
the user's working tree instead of the revision under test. For itsdangerous
this produced a collection error and a failed baseline (0 tests, exit 3), which
at least failed safely; for a project without such an import error, mutants would
have been tested against unmutated code.

Pytest now gets `PYTHONPATH=<tree>/src:<tree>:<existing>` so the tree under test
wins. The itsdangerous baseline then runs 3 tests and its mutants kill correctly.
Starlette's earlier results were unaffected because its package lives at the repo
root and `python -m pytest` puts the working directory first; the change was
re-verified against Starlette (8 killed, 1 equivalent survivor).

## What these numbers do and do not mean

**They do mean:**

- On clear, labelled exemplars of all five rules, detection is exact: 25/25 weak
  tests flagged with the right rule, 24/24 correct controls left alone.
- The mutation generator covers the full hand-enumerated operator class set for
  this function shape, and its survivor reports are real gaps, not equivalence
  noise (15/15).
- Three real defects were found and fixed because the corpus made expected
  behavior explicit. Two of them could have produced silently wrong results.

**They do not mean:**

- **100% precision in the wild.** The corpus is author-designed, small (25 weak,
  24 strong, 3 repos), and built from unambiguous cases. Natural code contains
  ambiguous helpers, dynamically generated assertions, parameterized tests, and
  framework magic that this corpus does not model.
- **100% recall against real weak tests.** The weak cases were written to match
  each rule's definition. Recall on tests that are weak in subtler ways is
  unmeasured.
- **Mutation kill quality is proven.** 39 mutants from one function shape per
  language is a coverage check, not a benchmark of mutant quality.
- **Runners beyond cargo/pytest/vitest were exercised.** Jest detection exists
  but was not executed here.
- **Equivalent mutants are handled.** This seeded function produced none. The
  earlier Starlette audit did produce one, and Parrot reported it as a survivor.

## Reproducing

The seed files are in [`studies/seeded_corpus/`](../studies/seeded_corpus/), with
one directory per repository. To recreate a run:

1. Clone the repository and check out the pinned base revision.
2. Install its dependencies (`cargo test --no-run`, `uv venv && uv pip install -e .
   pytest`, or `pnpm install`).
3. Create one branch per variant from the base revision, copy the matching seed
   files into the paths shown in
   [`studies/seeded_corpus/README.md`](../studies/seeded_corpus/README.md), and
   append the production seed to the production file.
4. Run the three commands above with `<base>..seed-static`, `<base>..seed-partial`,
   and `<base>..seed-exhaustive`.

Environment: Linux 7.3.0 x86_64, 8 CPUs, Rust 1.99.0, Python 3.13.14
(uv 0.13.9), Node 22.22.3, pnpm 12.8.1, Parrot 0.1.0 release build.
