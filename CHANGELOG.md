# Changelog

All notable changes to this project are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/)
and this project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.0] - 2026-12-26

### Added

- Report formats `--format sarif`, `--format github`, and `--format markdown`.
  SARIF includes rule metadata, snippets, and stable fingerprints so alerts
  deduplicate across runs. Surviving mutants are reported as `PAR-MUT` alerts.
- `--report-only` flag: run normally but always exit `0` on a completed run.
  Use it for first-time CI adoption and for report-only pull requests.
- `SECURITY.md`, `CONTRIBUTING.md`, issue templates, and a GitHub Actions CI
  workflow (fmt, clippy, test on Linux, macOS, and Windows, plus MSRV 1.85).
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
