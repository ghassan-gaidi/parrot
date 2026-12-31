# Architecture

`parrot` is a single Rust binary with two stages: a static AST audit and a
diff-scoped mutation run. Both stages share one parsed view of the changed code.

## Pipeline

```text
git diff
   │
   ▼
changed files + added line numbers
   │
   ▼
tree-sitter parse ──► language-neutral IR ──► PAR001–PAR011
   │                         │
   │                         └────────────► mutant plan
   │
   ▼
test scope + project runner
   │
   ▼
isolated baseline ──► mutants ──► confirm survivors ──► restore ──► report
```

1. Discover the repository and collect a zero-context diff (`git diff -U0`) plus
   untracked files in working-tree mode.
2. Read each changed file from the correct revision and parse it with tree-sitter.
3. Lower tests, assertions, mocks, and production functions into the IR.
4. Evaluate rules against added test functions and the cross-file production index.
5. Generate mutants on added operators inside changed production functions.
6. Run a baseline and the mutants in isolated copies, restoring every touched file.
7. Emit the report (text, JSON, SARIF, GitHub, Markdown, or HTML) and apply the
   exit-code policy.

## Modules

| Path | Responsibility |
|---|---|
| `src/main.rs` | Clap CLI, option validation, exit codes. |
| `src/lib.rs` | Orchestration, diff analysis, rule/mutant assembly, report creation. |
| `src/git.rs` | Repository discovery, diff parsing, revision reads, snapshot fixtures. |
| `src/ast/mod.rs` | Language detection, IR types, normalization and mirror heuristics. |
| `src/ast/typescript.rs` | TypeScript/JavaScript lowering. |
| `src/ast/python.rs` | Python lowering. |
| `src/ast/rust.rs` | Rust lowering. |
| `src/rules.rs` | PAR001–PAR011 and finding construction. |
| `src/mutator.rs` | Operator definitions, mutant generation, byte-range application. |
| `src/runner.rs` | Runner detection, scoped commands, isolation, timeouts, parsing, signals. |
| `src/report.rs` | Deterministic text, JSON, SARIF, GitHub, Markdown, and HTML output, plus the exit policy. |
| `src/config.rs` | Optional `.parrot.toml` parsing and glob matching. |
| `src/cache.rs` | Incremental mutation cache (`.parrot/cache.json`). |
| `src/baseline.rs` | Accepted findings and survivors for legacy repositories. |
| `src/agent.rs` | `parrot install-agent` skill files and Stop hook. |
| `src/tui.rs` | Interactive terminal view (`--tui`) built on ratatui. |
| `src/mcp.rs` | Small stdio MCP server (`parrot mcp`) for coding agents. |

The IR is intentionally small: test functions with calls, assertions, mocks, and
snapshot lines; production functions with normalized returns and raw expressions.
Rule and mutation decisions never depend on the grammar at the decision point.

## Range mode

`parrot diff <range>` must test the right-hand revision, not a dirty working tree.

1. Parse the right-hand revision from the range (if one exists).
2. Materialize it with `git archive` piped into `tar` under a tracked temp dir.
3. Overlay gitignored local paths (dependency/build outputs such as
   `node_modules`, `.venv`, and `target`) as copies.
4. Read changed sources with `git show <rev>:<path>`.
5. Detect the runner from the snapshot, then run the baseline and mutants there.

Git submodules and `.git` metadata are not materialized. Working-tree mode uses
the user's checkout directly and includes untracked files.

## Isolation and restoration

- Each worker gets its own copy of the repository, excluding `.git`
  (`cp -a --reflink=auto`, so copy-on-write filesystems stay cheap). Hardlinks
  are not used, because a test that writes a file in place would change the
  original. Symlinks are preserved and can still point outside the copy.
- Mutations are written to a unique temp file and atomically renamed into place.
- Every touched file is registered with a restore guard. RAII restores on normal
  return and panic.
- A SIGINT/SIGTERM handler kills running test process groups, restores files, and
  removes temp copies before exiting `130`.
- Test commands run in their own process group and are killed on timeout.
- A survived mutant is applied and run once more before it is reported, so a
  single flaky pass is not reported as a gap. Disable with
  `--no-confirm-survivors`.
- If copy creation fails, an in-place fallback uses the same restore registry.

## Determinism

- Findings are sorted by file, line, rule, and test name.
- Mutants are sorted by operator priority, file, byte position, and replacement,
  deduplicated, capped, then assigned stable IDs.
- Summary maps use ordered collections; JSON field order is fixed by the struct.
- Test output parsing is normalized before reporting.

The same diff and the same test suite produce the same finding and mutant
ordering; only timings and raw test output vary between runs.

## Extending

**Language.** Add a `Language` variant with its grammar and extension mapping,
then implement test/function lowering in a new `src/ast/<language>.rs` module.
Populate assertions, mocks, calls, normalized returns, and snapshot lines.

**Runner.** Extend runner detection with the project manifest and installed
binary, add its command construction (including changed-file scope and cargo
feature flags in `Scope::features` / `Scope::all_features`), and parse its
verbose or JSON output into passed/failed test names.

**Rule.** Add a function in `rules.rs`, call it from `evaluate`, and consume only
IR plus diff evidence. Add a unit test and a fixture under `tests/fixtures/`.

**Mutator.** Recognize the relevant node kinds in the visitor, emit an operator
with a priority, and cover it with a generation unit test. Keep replacements
syntactically valid for every supported language.

## Tests and benchmarks

| Path | Contents |
|---|---|
| `tests/integration.rs` | Real git repos, tree-sitter parsing, baseline/mutation runs, signals, dry run, range isolation. |
| `tests/fixtures/` | TypeScript, Python, and Rust projects for static, mutation, range, baseline-failure, and signal paths. |
| `benches/oss_corpus.rs` | Static throughput and end-to-end runs over fetched corpus data. |
| `scripts/` | Reproducible corpus fetchers; outputs stay gitignored. |

Run `cargo test`, `cargo clippy --all-targets`, and `cargo bench --bench
oss_corpus`. See [BENCHMARKS.md](BENCHMARKS.md) for measured results.
