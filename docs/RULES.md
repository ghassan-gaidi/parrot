# Rules

`parrot` evaluates five static rules against the **test functions touched by the
diff** and the **production functions changed in the same diff**. Rules are
language-neutral: the AST layer lowers TypeScript, JavaScript, Python, and Rust
into one test/assertion/mock model.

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
assertion. Assertions with a concrete compared value are strong.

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
