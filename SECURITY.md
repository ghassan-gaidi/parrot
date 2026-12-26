# Security policy

## Supported versions

| Version | Supported |
|---|---|
| 0.2.x | Yes |
| < 0.2 | No |

## Reporting a vulnerability

Report security issues privately through GitHub's
[private vulnerability reporting](https://github.com/ghassan-gaidi/parrot/security/advisories/new).
Do not open a public issue for a vulnerability.

Please include:

- the affected version and operating system,
- the command line used,
- a minimal repository or fixture that reproduces the issue,
- what an attacker could do (for example, write outside the copy directory,
  run an unexpected command, or leak local files).

You can expect an acknowledgement within a few days and a fix or mitigation
plan for confirmed issues. Parrot runs local code and the target project's
own test runner, so running it on untrusted repositories has the same risk as
running that project's tests yourself.

## Scope

In scope: the `parrot` binary, the library crate `parrot-audit`, and the
composite GitHub Action in this repository.

Out of scope: vulnerabilities in third-party runners (cargo, pytest, vitest,
jest) or in the repository under test.
