# Rules

`parrot` evaluates eleven static rules against the **test functions touched by
the diff** and the **production functions changed in the same diff**. Rules are
language-neutral: the AST layer lowers TypeScript, JavaScript, Python, and Rust
into one test/assertion/mock model. `PAR009` also reads the base revision to
compare removed or weakened tests.

## Scope

- A test is checked when it is new or one of its lines was added.
- Production correlation looks across all changed files, so a test can live in a
  different file from the function it exercises.
- Findings are sorted by file, line, rule, and test name for deterministic output.
- `parrot check --static-only` runs this stage without any test execution.

## Overview

| Rule | Severity | Question it asks |
|---|---|---|
| `PAR001` | error | Does the test verify any state or value? |
| `PAR002` | warning | Is the assertion only existence/truthiness? |
| `PAR003` | error | Is the changed function mocked instead of executed? |
| `PAR004` | warning | Is the oracle a copy of the implementation? |
| `PAR005` | warning | Is generated output accepted without a reviewed fixture? |
| `PAR006` | error | Can the assertion ever fail (tautology)? |
| `PAR007` | error | Does try/catch swallow the assertion failure? |
| `PAR008` | warning | Was a skip, focus, or ignore directive added? |
| `PAR009` | warning | Was a test removed or weakened versus the base revision? |
| `PAR010` | error | Does the test only exercise mocks? |
| `PAR011` | warning | Did production code change with no test change? (off by default) |

---

## PAR001 — No meaningful assertion

**Severity:** error

Triggers when a test calls code but has no assertions, or when every assertion
only proves that something throws or does not throw. Error-theater tests verify
that a path was reached, not that the result is correct.

```ts
// flagged: the call happened, but nothing was checked
test("creates user", async () => {
  await createUser({ name: "Ada" });
});
```

```ts
// better: assert observable state
test("creates user", async () => {
  const user = await createUser({ name: "Ada" });
  expect(user.name).toBe("Ada");
  expect(user.id).toBeDefined();
});
```

If a test has no calls and no assertions, it is ignored rather than reported.
A test with no assertions whose body is only bindings, loops, `use` items, and
macro invocations (for example `log!(...)` in Rust) is reported as a warning
instead of an error, because these tests often act as compile or smoke checks.
Add such a test name to `ignore_tests` if it is not useful to review.

Two precision exceptions apply. A test that calls a project assertion helper
(`assert_output(...)`, `assertSnapshot(...)` — names starting with `assert_` or
`assert` plus a capital letter) is not reported, because the helper's body is
outside the static pass. A raise assertion that pins a message
(`pytest.raises(..., match=...)`, `assertRaisesRegex`, `toThrow("message")`,
`#[should_panic(expected = "...")]`) is treated as a real behavioral check, not
as error theater.

## PAR002 — Existence-only assertion

**Severity:** warning

Triggers when the only assertions are weak checks such as `not null`, `toBeTruthy`,
`assert x`, or `assertIsNotNone`. These pass for many incorrect values.

```python
# flagged: any non-None result passes
assert result is not None
```

```python
# better: pin an independent expected value
assert result == {"id": 1, "name": "Ada"}
```

A test is exempt when it also contains a strong assertion or a snapshot
assertion. Assertions with a concrete compared value are strong. In Rust,
`assert!(is_valid(input))`, `assert!(a && b)`, and other predicate calls or
compound boolean expressions count as strong checks; bare values
(`assert!(flag)`, `assert!(ok == true)`) and `is_some()`/`is_ok()`-style calls
stay truthiness-only.

## PAR003 — Mocking the changed function

**Severity:** error

Triggers when a test mocks a production function changed in this diff and then
asserts on the mocked call. The test is validating the mock, not the change.

```ts
// flagged when calculateTotal changed in this diff
vi.mock("../src/pricing");
expect(calculateTotal(cart)).toBe(42);
```

```ts
// better: execute the real implementation against known inputs
import { calculateTotal } from "../src/pricing";
expect(calculateTotal([{ price: 20, qty: 2 }])).toBe(40);
```

The rule understands direct function mocks, module mocks, `jest.spyOn`,
`vi.mock`, Python `patch`/`patch.object`, `MagicMock`/`Mock`, and
`mocker.patch`/`monkeypatch.setattr`.

## PAR004 — Mirrored oracle

**Severity:** warning

Triggers when the expected value in an equality assertion has the same normalized
shape as the changed function's return expression, or the same shape plus shared
identifiers. Recomputing the implementation in the test makes the test tautological.

```ts
// production: return price - price * discount;
// flagged: the oracle repeats the implementation
expect(applyDiscount(100, 0.1)).toBe(100 - 100 * 0.1);
```

```ts
// better: use an independent, reviewable expectation
expect(applyDiscount(100, 0.1)).toBe(90);
```

The test must call the changed function. Arrow-function implicit returns, Rust
tail expressions, and Python returns all participate.

## PAR005 — Unreviewed generated output

**Severity:** warning

Triggers on an added inline snapshot or a large hardcoded multi-line output blob
when the repository has no reviewed snapshot fixture, or when the test file is
new. Accepting generated output freezes bugs instead of specifying behavior.

```ts
// flagged in a new test file with no reviewed fixture
test("renders receipt", () => {
  expect(renderReceipt(order)).toMatchInlineSnapshot(`
    ...
  `);
});
```

```ts
// better: either commit a reviewed fixture...
expect(renderReceipt(order)).toMatchSnapshot();

// ...or assert the properties that matter
expect(renderReceipt(order)).toContain("Total: $42.00");
```

A reviewed fixture suppresses the finding for an existing test file. Parrot
looks in the test file's sibling `__snapshots__` or `snapshots` directory for a
`.snap` file named after the test file (`calc.test.ts.snap`, or an insta name
such as `calc__test.snap`). A fixture for another test file does not count.
Range mode reads fixtures from the right-hand revision, not from a dirty
working tree.

## PAR006 - Tautological assertion

**Severity:** error

Triggers when an equality assertion compares a value with itself or a
constant in a way that can never fail.

```ts
// flagged
expect(total(2, 3)).toBe(total(2, 3));
expect(true).toBe(true);
```

```python
# flagged
assert 2 == 2
assert True
```

```rust
// flagged
assert_eq!(add(1, 2), add(1, 2));
assert!(true);
```

```ts
// better: compare against an independent expected value
expect(total(2, 3)).toBe(6);
```

## PAR007 - Swallowed assertion

**Severity:** error

Triggers when an assertion sits inside `try` and the `catch`/`except` handler
neither rethrows nor asserts. A failing assertion then never fails the test.

```ts
// flagged: the catch hides the failed expect()
try {
  expect(total(2, 3)).toBe(7);
} catch (e) {
  console.log(e);
}
```

```ts
// better: let the failure surface
expect(total(2, 3)).toBe(6);
```

## PAR008 - Added skip or focus directive

**Severity:** warning

Triggers when the diff adds a directive that disables or narrows tests:
`.skip`, `.only`, `.todo`, `@pytest.mark.skip`, `skipif`, `xfail`,
`pytest.skip`, `skipTest`, or `#[ignore]`. Only directives on added lines or
in new files are reported.

```ts
// flagged in the diff
it.skip("charges tax", () => { ... });
it.only("applies discount", () => { ... });
```

## PAR009 - Removed or weakened test

**Severity:** warning

Compares each changed test file against the base revision and reports tests
that were deleted, test files that were deleted, and tests that now have fewer
assertions than before. A test at the same position under a new name counts as
a rename, not a removal. A reworded name also counts as a rename when most
words of the shorter name are shared (at least two); word forms such as
`token`/`tokens` or `rejects`/`rejected` count as the same word. A rename
whose name shares no words with the old name also counts when the test body
is unchanged: the old body has at least two lines with code, at least 80% of
its lines remain in a new test, and that new test does not already match
another old test by name. A test moved to another changed test file also counts
as a move when its new name is similar or its body is unchanged, even when
both the file and the name changed. A test split into several new tests is not
reported as removed when its body lines or assertions survive across those
tests. An old test merged into another test is not reported when the surviving
test grew to absorb it. A test moved to another changed test file that also
lost assertions is reported as weakened at its new file and line, not as
removed from the old file. Parameterized tests keep one test name when their
cases change, so changing or adding cases does not count as a removed test.
Fewer assertions are not
reported when the old expressions all survive inside new combined assertions,
for example `t.true(a); t.true(b)` merged into `t.true(a && b)`. An assertion
whose expression was only edited (for example a timeout value changed) is
paired with the new assertion of the same kind and does not count as removed.

```diff
-  it("rejects expired tokens", () => {
-    expect(verify(token)).toBe(false);
-  });
```

A removed test is reported at the line it had in the base revision, and the
snippet quotes that line of the old file (also for a deleted test file). There
is no line left in the new file where a `parrot-ignore` comment could sit, so
for removed tests add the old test name to `ignore_tests` or use a baseline
file. For a weakened test, put `parrot-ignore PAR009` above the test, add the
name to `ignore_tests`, or set `PAR009 = "off"` in `.parrot.toml`.

## PAR010 - Mock-only test

**Severity:** error

Triggers when a test creates mocks and every call it makes targets one of those
mocks, so no project code runs under its assertions. When `PAR003` already
reports the same test for mocking the changed function, `PAR010` stays quiet.

```ts
// flagged: asserts on a vi.fn(), never on the real code
const total = vi.fn().mockReturnValue(6);
expect(total(2, 3)).toBe(6);
```

## PAR011 - Production change without test change

**Severity:** warning (off by default)

Triggers when the diff changes a production function and no test changed in
the same diff. Enable it for repositories where agents tend to change code
without adding tests:

```toml
[rules]
PAR011 = "warning"
```

Some pull requests are pure refactors, which is why this rule is off by
default. Its message names the changed function. Accept one refactor with
`// parrot-ignore PAR011 reason` on or above the first added line of the
function.

## Suppressing a finding

Add a comment on the finding's line or directly above it:

```ts
// parrot-ignore PAR004 literal comes from the published price list
expect(applyDiscount(100, 10)).toBe(90);
```

Name one or more rule IDs to suppress only those rules, or write a bare
`parrot-ignore` to suppress every rule on the next line. Suppressed findings
are removed from the report and counted in `summary.suppressed_findings`. For
many accepted findings, use a baseline file instead (see `docs/CLI.md`).

## Reading a finding

Text output includes the rule, severity, file, line, test name, message, the
source snippet, and a suggested fix. JSON findings expose the same fields plus
`rule`, `severity`, `file`, `line`, `test`, `message`, `suggestion`, and
`snippet`.
