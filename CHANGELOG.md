# Changelog

All notable changes to this project are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- `--cargo-features <FEATURES>` (comma-separated or repeated) and
  `--all-features`, plus `cargo_features = [...]` and `all_features = true` in
  `.parrot.toml`. They add `--features` / `--all-features` to Rust baseline,
  compile, and mutant commands so feature-gated tests compile. This addresses
  the 8 scope-caused false survivors in the real-PR study, whose tests needed
  the `kv` features.

### Changed

- Survivor grouping: text, Markdown, HTML, and TUI views now list survivors
  ordered by group (`no_coverage` first, then `needs_test`) and print a group
  count line, for example `1 no_coverage · 2 needs_test`. JSON keeps generation
  order and still tags each survivor with `survivor_group`.

### Fixed

- PAR009 no longer reports a renamed test as removed when the new name is a
  different word form (`token`/`tokens`, `rejects`/`rejected`) or is fully
  reworded but keeps the old test body. A new test that matches another old
  test by exact name is never taken as the rename target. The same checks now
  look across other changed test files, so a test that was both moved to
  another file and renamed is not reported as removed.
- PAR009 no longer reports tests as removed when they were split into several
  tests or merged into another test that grew to hold them. Changing cases of
  a parameterized test does not count as a removal. A test that was moved to
  another changed test file and also lost assertions is reported as weakened
  at its new file and line, instead of as removed from the old file.
- PAR009 findings for removed tests now point at the line the test had in the
  base revision and quote that line, instead of always reporting line 1 with no
  snippet. This also applies to deleted test files.
- PAR002 no longer reports Rust `assert!(predicate(...))` or compound boolean
  conditions (`assert!(a && b)`) as truthiness-only checks. Bare values and
  `is_some()`/`is_ok()`-style calls stay weak. This removes a common Rust
  noise source and lets Parrot pass its own static audit.
- Rust production-function extraction no longer treats every attribute that
  contains the word `test` as a test marker (for example
  `#[cfg(feature = "testing")]`), and functions inside a `#[cfg(test)]` module
  are now classified as test-only code instead of production code.

- Mutation cache: a `--full-suite` run (and any run whose scope is the whole
  suite, plus Rust `--lib` unit tests that run with an integration target) now
  keys cached results on the contents of every test file it runs. Before, a
  cached survivor could be reported again after a new test would have killed it.
- `parrot-ignore` comments now also apply to PAR009 (removed/weakened test) and
  PAR011 (production change without a test) findings, as documented. `ignore_tests`
  in `.parrot.toml` now also silences PAR009 findings for matching old tests.
- `--baseline <file> --write-baseline <file>` in one run keeps the entries that
  were accepted by the loaded baseline instead of writing an empty file.

## [1.2.2] - 2026-12-30

### Fixed

- Preserve explicitly configured working directories when running test commands.
- Ctrl-C (SIGINT) while a test command is running now exits with code `130`
  instead of reporting a failed baseline (`3`).

### Changed

- Documentation site: redesigned with a branded landing page, light and dark
  themes, and a scrollspy table of contents.

## [1.2.1] - 2026-12-27

### Fixed

- **Data safety:** isolated test copies no longer hardlink to the original
  files. In 1.2.0 and earlier, a test that wrote a file in place during a
  mutation run changed the file in your repository.
- The GitHub Action no longer passes `--report-only`, so `fail-on-findings` and
  `--fail-on-survivors` now fail the step. Workflows that relied on a green
  check must pass `--report-only` in `args`.
- The GitHub Action no longer interpolates inputs into shell scripts. `args` is
  split on whitespace and shell quoting inside it is no longer interpreted.
- Mutants that do not compile are reported as skipped instead of killed.

### Changed

- Documentation layout: `BENCHMARKS.md` moved to `docs/`, the two case
  studies were renamed to name their targets
  (`docs/CASE_STUDY_FD.md`, `docs/CASE_STUDY_STARLETTE_ZUSTAND.md`), the README
  documentation index lists them, and `SECURITY.md` lists 1.2.x as supported.
- The published crate excludes `studies/`, `docs/site/`, and `/target`.

## [1.2.0] - 2026-12-27

### Added

- `--format html`: a single-file, self-contained HTML report (no scripts, no
  network requests) with findings, survivors, and a table of all mutants.
- `parrot mcp`: a small stdio MCP server with one tool, `audit_diff`, so coding
  agents can run the audit and get the JSON report without shell parsing.
- `scripts/install.sh`: a one-line installer for the prebuilt Linux x86_64 and
  macOS archives, with SHA-256 verification.
- `--full-suite` flag and `full_suite` config key to run every test for each
  language when the narrowed scope is not trusted.
- Survivor groups: each surviving mutant gets `survivor_group` in JSON
  (`no_coverage` when no test calls the changed function, `needs_test` when
  tests call it but none pin the behavior). Text, Markdown, HTML, and the TUI
  show the label.
- `--no-confirm-survivors` flag and `confirm_survivors` config key to skip the
  survivor confirmation run.

### Changed

- Rust test scope now includes library unit tests (`cargo test --lib --test
  <name>`) when the scope is one integration test file, and call-based test
  selection now applies to Rust as well as JavaScript and Python. In the
  real-PR study this did not change the 8 scope-caused survivors in
  `rust-lang/log#727`: those tests need the `kv` features, which the scoped
  command does not enable ([EVALUATION.md](docs/EVALUATION.md)).
- A survived mutant is applied and run once more before it is reported, so a
  single flaky pass is not reported as a coverage gap.
- PAR001 reports macro smoke tests (a Rust test body of bindings, loops, and
  macro calls, such as `log!`) as a warning with an `ignore_tests` hint instead
  of an error. In the real-PR study this changes 11 findings from error to
  warning.

### Fixed

- PAR009 treats a reworded test name as a rename when most words of the
  shorter name are shared, and does not report fewer assertions when the old
  expressions all survive inside new combined assertions (for example
  `t.true(a); t.true(b)` merged into `t.true(a && b)`). This removes both
  false positives from the 1.0 real-PR study; the 1.2 re-run has 24 findings
  and 0 false positives ([EVALUATION.md](docs/EVALUATION.md)).
- A baseline run that executes zero tests (for example a cargo filter that
  matches nothing) is now a failed baseline (exit `3`) instead of reporting
  every mutant as killed or survived.
- Removed the unused `walkdir` dependency.
- Docs: fixed the action example version and JSON version in `docs/CLI.md`, and
  the rule range and report formats in `docs/ARCHITECTURE.md`.

## [1.1.0] - 2026-12-27

### Added

- Interactive terminal view: `parrot --tui` opens the results in a two-pane
  browser built on `ratatui`. It has tabs for findings, survivors, and all
  mutants, a scrollable detail pane with the full diff and test names, a `?`
  help overlay, and `y` to copy the details over OSC 52. It falls back to
  plain text output when stdout is not a terminal.
- Default text output groups findings by file, adds colored severity badges,
  counts, and diff lines when stdout is a terminal (plain when piped or when
  `NO_COLOR` is set), and ends with a one-line `Result` summary.

## [1.0.0] - 2026-12-27

### Added

- Static documentation site generated from the Markdown sources by
  `scripts/build_docs_site.py` into `docs/site/` (14 pages with shared
  navigation and stylesheet; deterministic `--check` mode for CI).
- Real-PR mutation evaluation: `scripts/evaluate_mutation_prs.py`,
  `scripts/triage_survivors.py`, and raw data in `studies/real_pr_mutation/`
  (sample, results, before-fix results, full-suite checks, per-survivor
  triage). 23 merged PRs measured, 126 mutants, 109 killed, 17 survivors
  triaged as 7 real gaps, 2 equivalent mutants, and 8 scope-caused false
  survivors. `docs/EVALUATION.md` now reports survivor accuracy on real PRs.

### Fixed

- Rust test scope: `src/tests/<name>.rs` unit-test modules are run with a test
  name filter instead of being passed as a cargo `--test` target, and nested
  fixtures such as trybuild's `tests/ui/*.rs` no longer produce a filter that
  runs zero tests (the full suite runs instead).
- Rust mutation runs compile each mutant first (`cargo test --no-run`, 180 s
  budget) so rebuild time does not count against the baseline-scaled test
  timeout. Mutants that fail to compile are reported as killed with the failing
  test name `compile error`.
- Neutral Rust tail returns (`None`, `false`, `()`, `vec![]`, `0.0`, strings)
  are no longer mutated to `Default::default()`, which produced equivalent
  survivors when the neutral value was already `None`.

## [0.7.0] - 2026-12-26

### Added

- Real-world evaluation harness `scripts/evaluate_prs.py`, raw results and
  per-finding triage in `studies/real_pr_eval/`, and `docs/EVALUATION.md`:
  60 merged PRs (20 TypeScript/JavaScript, 20 Python, 20 Rust), 26 findings,
  24 true positives and 2 false positives (7.7% false-positive rate), median
  static run 169 ms.
- Matcher support for AVA (`t.is`, `t.deepEqual`, `t.true`, `t.throwsAsync`,
  `t.snapshot`, ...), chai `eq`/`deep.eq`, jest-dom matchers
  (`toBeInTheDocument`, `toBeVisible`, ...), and Jest/Vitest mock matchers
  (`toHaveBeenCalledOnce`, `toHaveBeenCalledBefore`, `toHaveNthCalledWith`,
  `toHaveReturned*`, ...).

### Fixed

- TypeScript/JavaScript no longer treats a `try/catch` inside a callback
  argument (for example an IIFE that computes an expected value) as a
  catch-only assertion. Only a `try` in the test body sets catch-only.
- Python no longer extracts a decorated test twice with a wrong duplicate
  name.
- Rust only treats `#[test]`, `#[tokio::test]`, `#[rstest]`, `#[quickcheck]`,
  and `#[proptest]` as test markers, not test-only `#[cfg(test)]` functions.
  Calls to same-file assertion helpers (including transitive helpers and a
  plain `assert(...)` helper) now count as assertions.
- PAR009 skips dynamically named tests, treats renamed tests (similar name, or
  same position with a shared keyword, including folding into an existing test
  name) and tests moved to another changed test file as moves, not removals.
- Corrected the declared minimum Rust version to 1.90. The dependency tree
  (tree-sitter 0.27) requires 1.90, so the CI minimum-version job failed on 1.85.
- Made an integration test independent of CRLF line endings so it passes on
  Windows.

## [0.6.0] - 2026-12-26

### Added

- `parrot install-agent [--tool claude|codex|cursor|all]`: writes a Parrot
  skill file for Claude Code, Codex, and Cursor, a Claude Code `Stop` hook that
  blocks the end of a turn while static findings remain, and merges the hook
  into `.claude/settings.json` without touching other keys or duplicating it.
- GitHub Action `comment` input: posts or updates one pull-request comment with
  the SARIF findings (deduped with a hidden marker, requires
  `pull-requests: write`).
- Monorepo runner detection: JavaScript/TypeScript and Python runs detect the
  runner from the nearest package manifest for changed files, run the package's
  test binary from that package directory, and keep scope paths package-relative.
- `docs/AGENTS.md` with the agent workflow and manual setup.

## [0.5.0] - 2026-12-26

### Added

- Incremental mutation cache in `.parrot/cache.json`: results are keyed by
  language, file, byte range, operator, replacement, source hash, and test
  scope fingerprint. Repeated runs reuse results and report `cached` in JSON.
  Disable with `--no-cache` or `cache = false` in `.parrot.toml`.
- Call-based test selection for JavaScript and Python: when no test file
  changed, unchanged test files that call a changed production function are
  selected automatically (merged with changed test files). Disable with
  `--no-test-selection` or `test_selection = false`.
- New mutation operators `MUT_BOOL_FLIP` (`true` ↔ `false`) and
  `MUT_EMPTY_STRING` (returned string literal becomes `""`).
- Mutants whose mutated source no longer parses are dropped from the plan.
- Survivor hints: text and Markdown reports explain why each surviving mutant
  probably passed, based on its operator.
- Jest fixture and end-to-end integration test; `summary.cached` in JSON.

## [0.4.0] - 2026-12-26

### Added

- `PAR006` (error): tautological assertions that can never fail, such as
  `expect(x).toBe(x)`, `expect(true).toBe(true)`, `assert x == x`,
  `assert True`, `assert_eq!(x, x)`, and `assert!(true)`.
- `PAR007` (error): assertions inside `try`/`catch` or `try`/`except` where the
  handler swallows the failure instead of rethrowing or asserting.
- `PAR008` (warning): skip, focus, or ignore directives added in the diff
  (`.skip`, `.only`, `.todo`, `@pytest.mark.skip`, `skipif`, `xfail`,
  `pytest.skip`, `skipTest`, `#[ignore]`).
- `PAR009` (warning): tests removed or weakened compared with the base revision
  (a test deleted, a test file deleted, or fewer assertions than before). A
  test at the same position with a new name counts as a rename, not a removal.
- `PAR010` (error): tests that only exercise mocks, with no project code running
  under their assertions. Skipped when `PAR003` already reports the test.
- `PAR011` (warning): production functions changed in the diff while no test
  changed. Off by default; enable with `[rules] PAR011 = "warning"`.
- SARIF rule metadata for all new rules.

## [0.3.0] - 2026-12-26

### Added

- Optional `.parrot.toml` config: per-rule `off`/`warning`/`error`, `ignore_paths`,
  `ignore_tests`, extra `assertion_helpers`, `max_mutants`,
  `timeout_multiplier`, `jobs`, and `fail_on`. Unknown keys are errors.
- Inline suppression comments: `parrot-ignore PAR004 reason` on a finding's line
  or the line above it; a bare `parrot-ignore` suppresses every rule.
- `--baseline <file>` and `--write-baseline <file>` to accept existing findings
  and survivors for legacy repositories. Suppressed counts are reported in the
  JSON summary (`suppressed_findings`, `suppressed_survivors`).
- `--fail-on <none|errors|findings|survivors>` exit policy. The default stays
  `findings`; `--fail-on-survivors` maps to `survivors`.
- `--config <file>` to point at a config file outside the repository root.

### Changed

- Snapshots (PAR005) now require a fixture next to the test file and named after
  it, not just any `.snap` file in the repository.

## [0.2.0] - 2026-12-26

### Added

- Report formats `--format sarif`, `--format github`, and `--format markdown`.
  SARIF includes rule metadata, snippets, and stable fingerprints so alerts
  deduplicate across runs. Surviving mutants are reported as `PAR-MUT` alerts.
- `--report-only` flag: run normally but always exit `0` on a completed run.
  Use it for first-time CI adoption and for report-only pull requests.
- `SECURITY.md`, `CONTRIBUTING.md`, issue templates, and a GitHub Actions CI
  workflow (fmt, clippy, test on Linux, macOS, and Windows, plus the minimum
  supported Rust version).
- GitHub Action (`action.yml`): installs `parrot-audit`, runs a diff audit,
  writes and uploads SARIF to code scanning, and applies the parrot exit code.
- Release workflow for tagged versions: prebuilt Linux/macOS/Windows archives
  with SHA-256 checksums, and `cargo-binstall` metadata in `Cargo.toml`.
- Install instructions in the README and a CI section in `docs/CLI.md`.

### Changed

- The CLI now keeps progress on stderr for SARIF output, like JSON.

## [0.1.0] - 2026-12-01

Initial public version.

- Diff-scoped static rules `PAR001`-`PAR005` for TypeScript/JavaScript,
  Python, and Rust.
- Diff-scoped mutation testing with five operators and cargo/pytest/vitest
  runners, isolated copies, timeouts, and signal-safe restoration.
- Range mode, dry run, JSON output, exit-code policy, and benchmark fixtures.
