# Contributing

Thanks for helping improve Parrot. Issues and pull requests are welcome.

## Development setup

Requirements: Rust 1.90 or newer, Git, and (for mutation tests on other
projects) the target project's own test runner.

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo build --release
```

The integration tests in `tests/` create real temporary git repositories from
`tests/fixtures/` and run real cargo/pytest/vitest processes. They need a C
compiler and network-free access to the toolchains already installed on the
machine.

## Adding a rule

1. Extend the language-neutral IR in `src/ast/mod.rs` if the rule needs a new
   fact. Lower that fact in each of `typescript.rs`, `python.rs`, and
   `rust.rs`.
2. Add the rule function in `src/rules.rs` and call it from `evaluate`.
3. Add a unit test in `rules.rs` and an integration fixture under
   `tests/fixtures/`.
4. Document the rule in `docs/RULES.md` with a weak example, a good example,
   and the severity.

Keep rule behavior stable after release. New checks get new rule IDs instead
of changing an existing rule's meaning.

## Adding a language or runner

Follow `docs/ARCHITECTURE.md`. Lowering goes in `src/ast/<language>.rs`; runner
detection, command construction, and output parsing go in `src/runner.rs`.
Every new runner needs an integration fixture that proves detection, scoping,
baseline parsing, and restoration.

## Pull requests

- Keep one logical change per commit.
- Run the three commands above locally.
- Describe what you changed and how you checked it. Include a failing example
  for new rules and false-positive fixes.
- Update `CHANGELOG.md` under `[Unreleased]`.

## Reporting a wrong finding

Open a bug report with the rule ID, the smallest test that triggers it, and
the output of `parrot ... --format json`. A false positive is a real bug.
