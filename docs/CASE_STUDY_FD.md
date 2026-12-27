# Case study: sharkdp/fd PR #2100

The first public Parrot case study, run against a real merged pull request on
**2026-12-01** using Parrot **0.1.0**.

## Target

| | |
|---|---|
| Repository | [`sharkdp/fd`](https://github.com/sharkdp/fd) |
| Popularity | 45,315 GitHub stars |
| License | MIT OR Apache-2.0 |
| Codebase | ~9,459 lines of Rust; 2.6 MB repository |
| Test runner | `cargo test` |
| Pull request | [#2100 — fix: don't let `--type executable/empty` filter out other requested types](https://github.com/sharkdp/fd/pull/2100) |
| Base revision | `6cf3302` |
| Audited revision | `b80cd53` |
| Diff size | 3 files, +85 / −3 |
| Relevant changes | `src/filetypes.rs`, `tests/tests.rs` |

### Why this repository

`fd` is a good fit for a realistic audit:

- Popular enough that its tests are maintained by people other than the author.
- Small enough to understand the whole diff, but not a toy repository.
- Uses a supported runner and an offline, deterministic test suite.
- The selected PR changes production logic and adds regression tests, which is
  exactly the shape Parrot is designed to inspect.

### Screening

| Candidate | Stars | Repo size | Stack | Result |
|---|---:|---:|---|---|
| `sharkdp/fd` | 45.3k | 2.6 MB | Rust / cargo test | **Selected** |
| `psf/requests` | 54.8k | 13.6 MB | Python / pytest | Larger suite; not evaluated further |
| `honojs/hono` | 33.2k | 10.5 MB | TypeScript / Vitest | More dependency and runner setup surface |
| `pallets/click` | 17.9k | 5.6 MB | Python / pytest | Strong runner-up; src-layout adds an install step |

The goal was not to find the easiest repository. It was to find a credible,
popular codebase whose test suite could be run without special infrastructure.

## Method

Parrot was built in release mode and pointed at the PR's merge commit. Range
mode materializes the right-hand revision, so the audit did not depend on the
state of the working tree.

```sh
cargo build --release

git clone https://github.com/sharkdp/fd.git
cd fd
git checkout b80cd53

# Fast, execution-free pass
parrot diff b80cd53^1..b80cd53 --static-only

# Full pass: static rules plus every generated mutant
parrot diff b80cd53^1..b80cd53 --max-mutants 9
```

### Environment

| | |
|---|---|
| OS | Linux 7.3.0, x86_64 |
| CPUs | 8 |
| Rust | 1.99.0 |
| Cargo | 1.99.0 |
| Git | 2.43.0 |
| Parrot | 0.1.0, release build (source `3fb2453`) |

The source tree was checked before and after the run.

## Results

| Phase | Result | Wall time |
|---|---|---:|
| Static rules | 2 findings; both manually triaged as false positives | 30 ms |
| Baseline | 291 tests passed | 91.645 s |
| Mutants | 9 generated, 9 killed, 0 survived, 0 timed out | 108.319 s total |
| Cleanup | Working tree unchanged; no `parrot-copy-*` directories left | — |

Parrot exited with status `1` because static findings were present. Mutation
alone did not fail the run: every generated mutant was killed.

The baseline dominates the wall time because Rust must compile the test suite
inside the isolated revision snapshot. After the baseline, the nine mutant runs
took approximately **16.7 seconds total**, or **~1.85 seconds per mutant**. Peak
resident memory was **682 MB**.

> **Scope note (2026-12-01):** this run used the full Rust suite because the
> changed integration test file could not be selected by cargo at the time. After
> the `--test` scoping fix made for the seeded study, the same audit runs the 126
> tests in `tests/tests.rs` only and still kills 9/9 mutants. The numbers above
> are the original 0.1.0 measurements.

## Static findings

Parrot reported two `PAR001` errors:

```text
static: 2 finding(s)
  PAR001 error tests/tests.rs:1664  test_type_executable_combined_with_symlink
    test 'test_type_executable_combined_with_symlink' exercises code but never asserts on state or a return value
    > fn test_type_executable_combined_with_symlink() {
    fix: assert a concrete return value or resulting state
  PAR001 error tests/tests.rs:1706  test_type_empty_combined_with_symlink
    test 'test_type_empty_combined_with_symlink' exercises code but never asserts on state or a return value
    > fn test_type_empty_combined_with_symlink() {
    fix: assert a concrete return value or resulting state
```

### Triage: both are false positives

Both tests assert through the project's helper:

```rust
te.assert_output(
    &["--type", "executable", "--type", "symlink"],
    "executable-file.sh\nsymlink\nbroken_symlink",
);
```

`TestEnv::assert_output` is defined in `tests/testenv/mod.rs`:

```rust
pub fn assert_output(&self, args: &[&str], expected: &str) {
    self.assert_output_subdirectory(".", args, expected)
}

pub fn assert_output_subdirectory<P: AsRef<Path>>(
    &self,
    path: P,
    args: &[&str],
    expected: &str,
) {
    let expected = normalize_output(expected, true, self.normalize_line);
    let actual = self.assert_success_and_get_normalized_output(path, args);

    if expected != actual {
        panic!("{}", format_output_error(args, &expected, &actual));
    }
}
```

The tests do verify behavior. PAR001 only sees the outer helper call and does not
follow it to the `assert_eq!`/`panic!` inside, so both findings are false
positives.

This is a real precision problem, not a cosmetic one: a developer using Parrot
as an advisory check would have to dismiss both findings. A safe improvement is
to recognize assertion helper calls whose method name starts with `assert_`
(for example, `assert_output`), then verify with a regression fixture. A
configurable helper allowlist would handle helpers with other names without
pretending every helper is an assertion.

> **Update (2026-12-01):** assertion-helper recognition was added while running
> the second case study. Re-running
> `parrot diff b80cd53^1..b80cd53 --static-only` on this revision now reports
> **0 static findings**. The triage above is kept as a record of the original
> 0.1.0 behavior. See
[`CASE_STUDY_STARLETTE_ZUSTAND.md`](CASE_STUDY_STARLETTE_ZUSTAND.md).

## Mutation results

The PR changed condition logic in `FileTypes::should_ignore`. Parrot generated
nine condition-inversion mutants across the changed expressions.

```text
mutation [cargo test]: baseline passed (291 tests, 91645ms) — scope tests/tests.rs
  9 mutant(s): 9 killed, 0 survived, 0 timed out, 0 skipped
```

| Mutant | Operator | Location | Result |
|---|---|---|---|
| M001 | `MUT_COND_INVERT` | `src/filetypes.rs:51` | killed |
| M002 | `MUT_COND_INVERT` | `src/filetypes.rs:52` | killed |
| M003 | `MUT_COND_INVERT` | `src/filetypes.rs:62` | killed |
| M004 | `MUT_COND_INVERT` | `src/filetypes.rs:62` | killed |
| M005 | `MUT_COND_INVERT` | `src/filetypes.rs:52` | killed |
| M006 | `MUT_COND_INVERT` | `src/filetypes.rs:65` | killed |
| M007 | `MUT_COND_INVERT` | `src/filetypes.rs:66` | killed |
| M008 | `MUT_COND_INVERT` | `src/filetypes.rs:65` | killed |
| M009 | `MUT_COND_INVERT` | `src/filetypes.rs:52` | killed |

No survivor means the regression tests genuinely constrain the changed logic.
That is the correct outcome for a bug-fix PR that added targeted tests; it is not
evidence that the whole `fd` suite is strong.

## What worked

- **Range mode was correct.** The audit used the PR's right-hand revision, not
  the current working tree.
- **Mutation scope was useful.** Only the changed `filetypes.rs` logic was
  mutated; the baseline still exercised the full Rust suite.
- **Every generated mutant was killed.** No timeout or runner-interpretation
  problems appeared.
- **Cleanup held.** The working tree was unchanged and no temporary copies
  remained.
- **The output was actionable.** Each survivor/finding identifies a file, line,
  rule, and test.

## What needs work

- **PAR001 did not recognize this project's custom assertion helper.** Both
  findings (2/2) were false positives on the new tests in this PR. Fixed after
  the second case study; a re-run reports 0 findings.
- **Cold Rust runs are not instant.** 91.6 seconds of the 108.3-second run was
  the baseline build/test; the mutation engine itself was much cheaper.
- **One PR is not a precision study.** This sample is intentionally small and
  was selected because it contains tests. It cannot establish false-positive
  rates across an ecosystem.
- **Equivalent mutants were not evaluated.** All mutants were killed, so this
  run does not test survivor classification.

## Recommendation

Use Parrot today as an **advisory PR check**, not a blocking gate. On this
sample, mutation results were trustworthy; static results needed manual review.

Before making static findings merge-blocking, add assertion-helper recognition
and rerun this case study alongside several PRs that contain weak tests. Until
then, `--fail-on-survivors` is the safer failure mode: it gates on concrete
mutation evidence rather than heuristic findings.

## Reproduction notes

A full clone is recommended so `b80cd53^1` is available:

```sh
git clone https://github.com/sharkdp/fd.git
cd fd
git checkout b80cd53

parrot diff b80cd53^1..b80cd53 --static-only
parrot diff b80cd53^1..b80cd53 --max-mutants 9
```

The first command needs no test execution. The second compiles and runs the
project's suite inside Parrot's isolated snapshot; expect the first run to pay
the full build cost.
