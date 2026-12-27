# Case study: Kludex/starlette and pmndrs/zustand

The second public Parrot case study, run on **2026-12-01** against two real
projects in two languages, using Parrot **0.1.0** built from the fixes described
at the end of this document.

Unlike the first study, this run was exploratory: each target was audited,
every questionable result was triaged by hand, and the defects that triage
exposed were fixed in Parrot before the next run. The before/after evidence is
part of the record.

## Targets

| | Starlette | Zustand |
|---|---|---|
| Repository | [`Kludex/starlette`](https://github.com/Kludex/starlette) (`encode/starlette` redirects here) | [`pmndrs/zustand`](https://github.com/pmndrs/zustand) |
| Popularity | 12,808 GitHub stars | 59,111 GitHub stars |
| License | BSD-3-Clause | MIT |
| Codebase | ~8,574 Python lines excluding tests; 8.3 MB | ~1,535 TypeScript/TSX lines excluding tests; 8.3 MB |
| Test runner | `pytest` (asyncio + trio parametrization) | `vitest` |
| Language of the audited changes | Python | TypeScript + TSX |

Three merged Starlette PRs and two merged Zustand PRs were audited. All are
small, recent bug fixes that touch production code and add regression tests —
the shape Parrot exists to inspect.

| Project | PR | Revision | Date | Diff | Production file |
|---|---|---|---|---|---|
| Starlette | [#3725](https://github.com/Kludex/starlette/pull/3725) — substitute URL path parameters in a single pass | `a85a5c3` | 2026-10-23 | +22 / −7 | `starlette/routing.py` |
| Starlette | [#3736](https://github.com/Kludex/starlette/pull/3736) — include `functools.partial` endpoints in the schema | `0f08970` | 2026-11-01 | +31 / −9 | `starlette/schemas.py` |
| Starlette | [#3772](https://github.com/Kludex/starlette/pull/3772) — use byte length for typed `memoryview` chunks | `3bc0e61` | 2026-11-01 | +37 / −1 | `starlette/responses.py` |
| Starlette | [#3783](https://github.com/Kludex/starlette/pull/3783) — support casts without `__name__` in `Config` errors | `271c277` | 2026-11-06 | +10 / −1 | `starlette/config.py` |
| Zustand | [#3592](https://github.com/pmndrs/zustand/pull/3592) — preserve external devtools action arguments | `da2706c` | 2026-10-22 | +52 / −3 | `src/middleware/persist.ts` |
| Zustand | [#3583](https://github.com/pmndrs/zustand/pull/3583) — persist migration supporting promise-like values | `e33b194` | 2026-11-06 | +282 / −45 | `src/middleware/persist.ts` |

### Why these repositories

- Popular, actively maintained, and reviewed by people other than the author.
- Small enough that every changed line can be triaged by hand, but not toys.
- Supported runners and offline, deterministic suites.
- Different ecosystems: Python/pytest and TypeScript/vitest exercise different
  extraction, scope and reporting paths than the first study's Rust target.

## Method

```sh
cargo build --release

git clone https://github.com/encode/starlette.git
git clone https://github.com/pmndrs/zustand.git

# Starlette: install the project's own test dependencies in a venv
uv venv .venv
uv pip install -e ".[full]" pytest trio

# Zustand: install the locked dependency tree
pnpm install

# Static pass (no test execution)
parrot diff <rev>^..<rev> --static-only

# Plan, then execute every generated mutant
parrot diff <rev>^..<rev> --dry-run
parrot diff <rev>^..<rev> --max-mutants 25 --timeout-multiplier 5
```

Range mode materializes the right-hand revision with `git archive`, overlays
only gitignored dependency directories (`.venv`, `node_modules`), and restores
the working tree afterwards.

### Environment

| | |
|---|---|
| OS | Linux 7.3.0, x86_64 |
| CPUs | 8 |
| Rust / Cargo | 1.99.0 |
| Git | 2.43.0 |
| Python | 3.13.14 (uv 0.13.9) |
| Node / pnpm | 22.22.3 / 12.8.1 |
| Parrot | 0.1.0, release build with the fixes below |

## Results

| Run | Baseline | Mutants | Wall time |
|---|---:|---:|---:|
| Starlette #3725 | 103 tests, 2.07 s | 9 generated — 8 killed, **1 survived** | 10.1 s |
| Starlette #3736 | 5 tests, 0.84 s | 6 generated — 6 killed | 3.1 s |
| Starlette #3772 | 192 tests, 1.30 s | 1 generated — 1 killed | 2.9 s |
| Starlette #3783 | static only | — | 13 ms |
| Zustand #3592 | 73 tests, 1.56 s | 1 generated — 1 killed | 5.0 s |
| Zustand #3583 | 8 tests, 1.20 s | 25 generated — 22 killed, **3 survived** | 18.2 s |

No baseline failed, no mutant timed out, and both working trees were unchanged
after every run. No `parrot-copy-*` directories were left behind.

## Survivor triage

### Starlette #3725 — equivalent mutant

Parrot deleted the new early-return guard:

```rust
-    if not path_params:
-        return path, path_params
+    if False:
```

This is an **equivalent mutant**, not a test gap. Without the guard the code
still runs `PARAM_FORMAT_REGEX.split(path)`; a path with no `{param}` markers
splits into a single part, the substitution loop does not execute, and
`"".join(parts)` returns the input unchanged. The guard is an allocation
optimization, so no test can distinguish the two versions by behavior.

This is the expected false-positive class of mutation testing and the reason
survivors need triage. Parrot does not yet classify equivalent mutants.

### Zustand #3583 — synchronous throws are untested

All three survivors are in the same error path: a callback that throws
synchronously rather than returning a rejected thenable.

| Mutant | Location | Change |
|---|---|---|
| M020 | `src/middleware/persist.ts:166` | the thenable returned from `toThenable`'s `catch` becomes `undefined` |
| M021 | `src/middleware/persist.ts:168` | `then`'s rejection branch becomes `undefined` |
| M024 | `src/middleware/persist.ts:349` | `rehydrate`'s `return Promise.reject(error)` becomes `undefined` |

The PR's new tests cover *asynchronous* rejection thoroughly: a promise-like
`migrate`, a promise-like `setItem`, rejected migrations, and rejected writes.
They never make `fn(input)` throw synchronously, so `toThenable`'s `catch` block
is never entered in the tests. The same is true of `rehydrate`'s synchronous
`try/catch`: the tests reject the returned promise, but nothing throws before
`hydrate()` returns one.

Concrete additions that would kill these mutants:

```ts
// toThenable's synchronous-throw path
const throwing = () => { throw new Error("sync boom") };
await expect(Promise.resolve(toThenable(throwing)(1))).rejects.toThrow("sync boom");

// rehydrate's synchronous-throw path
const store = createPersistedStore({ migrate: () => { throw new Error("sync") } });
await expect(store.persist.rehydrate()).rejects.toThrow("sync");
```

These are genuine coverage gaps in the PR, found by mutation rather than by
reading the diff.

## Tool defects found and fixed

Each defect below was reproduced on these real targets, fixed, covered by a
regression test, and re-verified against the same revision.

### 1. PAR001 ignored project assertion helpers

The first case study (`sharkdp/fd` #2100) produced two PAR001 false positives
because the tests assert through `TestEnv::assert_output(...)`. A call whose
final name starts with `assert_`, or with `assert` followed by an uppercase
letter, is now treated as an assertion whose body the static pass cannot see.

| Revision | Before | After |
|---|---:|---:|
| `sharkdp/fd` `b80cd53` | 2 PAR001 findings | **0 findings** |
| Starlette `271c277` | 1 PAR001 finding | **0 findings** |

### 2. Message-pinning error assertions were "error theater"

PAR001's second branch flagged any test whose only assertion was a raise. That
is wrong when the assertion pins the message:

- `pytest.raises(ValueError, match="...")` and `assertRaisesRegex`
- `expect(fn).toThrow("message")` / `.toThrow(/message/)`
- `#[should_panic(expected = "...")]`

These now classify as real behavioral assertions. Starlette #3783 went from one
finding to none; the accepted Python, TypeScript and Rust fixtures each gained a
regression case.

### 3. Survivor diffs for multi-line expressions printed a no-op

The diff renderer rewrote the mutant's first line by substring replacement. For
a multi-line expression (an object literal, a block, a chained call) the
original never matched the line, so the output showed the same line twice:

```text
-      return {
+      return {
```

The renderer now shows the mutated expression itself:

```text
@@ line 166 (expression) @@
-{
-        then(_onFulfilled, onRejected) {
-          return onRejected
-            ? toThenable(onRejected)(error)
-            : (this as PromiseLike<any>)
-        },
-      }
+undefined
```

### 4. TypeScript mutants ignored changed `.tsx` tests

A mutant in a `.ts` file built its test scope from files whose language was
exactly `TypeScript`, so changed `.tsx` tests were dropped and Vitest ran the
whole suite. JavaScript, TypeScript and TSX now share one runner family.

| Zustand #3592 | Tests run | Baseline | Total |
|---|---:|---:|---:|
| Before | 233 (all) | 5.12 s | 11.5 s |
| After | 73 (`tests/devtools.test.tsx`) | 1.56 s | 5.0 s |

### 5. Smaller reporting fixes

- `--static-only` used to print `mutation: no changed production operators to
  mutate`, which claims something untrue. It now prints
  `mutation: skipped (--static-only)`.
- A survivor listed every passing test name; Starlette #3725 printed 103.
  The text report now shows five and `… and N more (see --format json)`.

## What worked

- **Scope was correct.** Only changed production functions were mutated, while
  the baseline still ran the changed test files.
- **Survivors were actionable.** All four non-equivalent survivors pointed at
  concrete untested behavior, not at noise.
- **Cross-language coverage held.** Python `with` statements, TypeScript
  thenables and class methods were all lowered correctly enough to generate and
  kill mutants.
- **Cleanup held.** Both working trees were byte-identical before and after,
  with no temporary copies.

## Limitations

- **One PR per target** is a demonstration, not a precision or recall study.
- **The Zustand #3583 survivors are scoped to the PR's own new test file.**
  They mean "not covered by the tests this PR added", not "not covered by the
  project at all". The scope design is intentional; the wording matters.
- **Equivalent mutants are reported as survivors.** The Starlette #3725 guard
  is one; Parrot has no equivalence detection.
- **The Zustand #3592 diff only produced one mutant.** A one-line change to
  argument forwarding is close to the minimum useful mutation target.
- **Cold baselines vary.** The first Starlette run compiled and imported more
  than later runs; timings above are from the final verification pass.

## Re-validation of the first case study

After fixes 1 and 2, the original `sharkdp/fd` #2100 audit was re-run:

```text
parrot diff b80cd53^1..b80cd53 --static-only
static: no parroted-test findings
```

The two PAR001 false positives documented in
[`CASE_STUDY_FD.md`](CASE_STUDY_FD.md) are gone.

## Recommendation

Parrot is usable as an advisory PR check on real Python and TypeScript projects
today. The mutation results on these five PRs were trustworthy after triage:
three killed every generated mutant, one produced a single equivalent mutant,
and one exposed a real gap in its own regression tests.

Keep in mind that a survivor is a question, not a verdict. Check whether the
mutant is equivalent before asking for another test.

## Reproduction

```sh
git clone https://github.com/encode/starlette.git
cd starlette
uv venv .venv
uv pip install -e ".[full]" pytest trio
parrot diff a85a5c3^..a85a5c3 --max-mutants 25 --timeout-multiplier 5

git clone https://github.com/pmndrs/zustand.git
cd zustand
pnpm install
parrot diff e33b194^..e33b194 --max-mutants 25 --timeout-multiplier 5 --jobs 4
```
