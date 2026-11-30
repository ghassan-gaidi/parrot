# parrot benchmarks and findings

Measured on 2026-11-30 on the development machine:

- Linux, `rustc 1.99.0` / `cargo 1.99.0`, release profile (`lto = "thin"`).
- `cargo-mutants 27.1.0` installed from crates.io for comparison.
- Node 22.22.3 with Vitest 3, Python 3 with pytest 9.1.1.

All numbers below come from commands that were actually run; reproduce them with
the commands shown. No network access is needed to run `parrot` itself.

## Corpus acquisition

Reference data lives in gitignored `data/` and `refs/`:

```bash
python3 scripts/fetch_swebench.py 150    # 150 SWE-bench Verified instances
python3 scripts/fetch_aidev.py 120       # AIDev viewer sample (see limitation)
```

- **SWE-bench Verified** (`princeton-nlp/SWE-bench_Verified`) streams through the
  Hugging Face datasets-server rows API. 150 instances yielded production plus
  test patches; splitting multi-file diffs produced **403 reconstructed files**
  (354 test functions, 294 production functions).
- **AIDev** (`hao-li/AIDev`) could not be streamed at scale: the
  `pr_commit_details.parquet` file is **12.4 GB** and the datasets-server rows
  endpoint returns HTTP 422 (`Scan size limit exceeded`). The fetcher falls back
  to `first-rows`, whose first 70 commit-detail rows contain only 3 test-file
  changes (2 Go, 1 Python). Only **1 supported-language test file** entered the
  corpus. AIDev therefore informed rule design (test paths, agent-authored PR
  shape) but does not contribute statistically meaningful benchmark volume.
- Patches are reconstructed from hunk lines (context + added/removed lines).
  This preserves real AI/human test code, but files are approximate: findings on
  this corpus indicate rule behavior, not exact per-PR audit results.

## 1. Static engine throughput

Command: `cargo bench --bench oss_corpus`

| Metric | Result |
|---|---|
| Files parsed | 403 |
| Test functions extracted | 354 |
| Production functions extracted | 294 |
| Best of 3 rounds | **102.4 ms** |
| Mean of 3 rounds | 102.7 ms |
| Throughput | **3,924 files/s**, 255 µs/file |

This measures tree-sitter parsing plus the language-neutral IR lowering
(`extract_tests`, `extract_functions`) on real patch content.

## 2. End-to-end static run (git diff + parse + PAR rules)

Command: `cargo bench --bench oss_corpus` (same harness, git-backed corpus)

| Metric | Result |
|---|---|
| Changed files scanned | 395 |
| Findings | 37 |
| Best wall time | **181.6 ms** |
| Distribution | PAR001 = 15, PAR002 = 21, PAR004 = 1 |

The diff-scoped static path is **well under the 3-second target** even on 395
reconstructed real-world files. PAR002 (existence/truthiness-only) dominates the
corpus; PAR004 fires once because reconstructed test files often lack the
matching production context needed for mirror correlation.

## 3. Diff-scoped mutation vs cargo-mutants

Same fixture, same uncommitted diff (`tests/fixtures/rust_mutation`): new
`double()`, a touched `add()`, and an untested `total()`.

`parrot check --max-mutants 8` (release):

| Metric | parrot | cargo-mutants `--in-diff` |
|---|---|---|
| Mutants generated | 6 | 15 |
| Caught / killed | 4 | 9 |
| Missed / survived | 2 | 6 |
| Wall time | **1.07 s** | 3.34 s |
| Baseline | 186 ms | included |
| Mean per mutant | **144 ms** | ~223 ms |

Both tools independently identify the untested `total()` as the survivor:
`*` → `/` and implicit tail-return replacement survive the suite. parrot reports
the surviving mutant's diff plus the **passing test names** for each survivor;
cargo-mutants reports `MISSED` lines only. The mutant counts differ because
parrot only mutates operators on added lines and uses five defined operator
classes, while cargo-mutants mutates whole touched functions and includes
return-value replacements.

## 4. Runner integrations

### pytest (`/tmp/parrot-py`, 6 mutants, 4 killed / 2 survived)

- Baseline: 476 ms, 2 tests parsed.
- Wall time: **~1.5 s** end-to-end including isolated copies.
- Survivors were attributed to `tests/test_calc.py::test_adds` and
  `::test_doubles` (the untested `total()` again).
- Working tree unchanged after the run (`git status` showed only the user's own
  edits).

### Vitest (`/tmp/parrot-node`, 6 mutants, 4 killed / 2 survived)

- Baseline: 988 ms, 2 tests parsed.
- Wall time: **5.08 s** end-to-end.
- Vitest process startup dominates each mutant run; this exceeds the 3-second
  target for JS projects with a cold runner. Rust and pytest fixtures stay under
  it. Parallel workers (`--jobs`, default ≤4) are used for JS/Python; Rust runs
  serially to reuse its incremental target directory.

## 5. Safety verification

- `cargo test`: **22 unit tests + 13 integration tests pass**; clippy is clean.
- Integration tests assert the working tree is byte-identical after a mutation
  run, that baseline failure exits 3 without executing mutants, that
  `--max-mutants` caps execution, that range mode tests the right revision
  despite a dirty worktree, and that JSON output is well-formed.
- Range mode reads snapshot fixtures and detects the test runner from the
  materialized revision, not the user's dirty tree.
- An end-to-end SIGINT test interrupts a running baseline: parrot exits 130,
  restores the tree, removes its temp copies, and kills the test process group.
- `--dry-run` emits the capped mutant plan (IDs, operators, locations,
  descriptions) without spawning a test command; a test asserts no `target/`
  directory is created.
- Unit tests cover arrow implicit returns, `patch.object` mock targets, Vitest/
  Jest JSON parsing and runner detection, baseline spawn failures, `RestoreGuard`
  restoration on panic and on hardlinked files, plus process-group timeout
  killing.
- In-place fallback (only if copy creation fails) is protected by the same RAII
  registry; forcing that path was not tested end-to-end.

## Known limitations

- **Range mode** materializes the right-hand revision with `git archive` and
  overlays gitignored local paths (dependencies/build outputs) from the working
  tree; tracked dirty files and untracked tests are excluded. Git submodules and
  `.git` metadata are not materialized by `git archive`, so tests that read
  commit history need working-tree mode.
- Rust macros expose arguments as token trees, so macro-internal calls and
  expected expressions are matched textually.
- PAR002 treats meaningful boolean predicates such as `assert!(is_adult(18))` as
  truthiness-only; this is conservative and intentional, but can be noisy.
- PAR004 is a normalized-structure heuristic (exact normalized AST match, or
  matching shape plus shared identifiers). It requires the test to call the
  changed function, which limits false positives but can miss mirrored oracles
  with fully renamed locals.
- Snapshot fixture detection (`PAR005`) is repository-wide (`.snap` files or
  `__snapshots__`/`snapshots` directories), not per-test.
- Vitest/Jest require a local `node_modules/.bin` binary; parrot deliberately
  does not invoke `npx` (no hidden network installs).
