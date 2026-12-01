# Seeded corpus

Seed files for [`docs/SEEDED_STUDY.md`](../../docs/SEEDED_STUDY.md). Each
repository has three variants, all created from the same base revision:

| Variant | Production file | Test file |
|---|---|---|
| `seed-static` | `production_static.*` | `seeded_static.*` |
| `seed-partial` | `production_mutation.*` | `seeded_partial.*` |
| `seed-exhaustive` | `production_mutation.*` | `seeded_exhaustive.*` |

## Destinations

### anyhow (`dtolnay/anyhow`)

- Append `production_static.snippet.rs` or `production_mutation.snippet.rs` to
  `src/lib.rs`.
- Copy `seeded_static.rs`, `seeded_partial.rs` or `seeded_exhaustive.rs` to
  `tests/`.

### itsdangerous (`pallets/itsdangerous`)

- Copy `production_static.py` or `production_mutation.py` to
  `src/itsdangerous/seeded.py`.
- Copy `test_seeded_static.py`, `test_seeded_partial.py` or
  `test_seeded_exhaustive.py` to `tests/`.

### ofetch (`unjs/ofetch`)

- Copy `production_static.ts` or `production_mutation.ts` to `src/seeded.ts`.
- Copy `seeded_static.test.ts`, `seeded_partial.test.ts` or
  `seeded_exhaustive.test.ts` to `test/`.

## Pinned revisions

| Repository | Base | Static | Partial | Exhaustive |
|---|---|---|---|---|
| anyhow | `c89c9b8` | `a1f9097` | `1450282` | `8871f7d` |
| itsdangerous | `672971d` | `9ca2437` | `40783f0` | `9a56956` |
| ofetch | `1dbc37f` | `6bd4289` | `1791165` | `ef92390` |

## Running

```sh
parrot diff <base>..seed-static --static-only --format json
parrot diff <base>..seed-partial --max-mutants 100 --timeout-multiplier 5
parrot diff <base>..seed-exhaustive --max-mutants 100 --timeout-multiplier 5
```

The static corpus is not executed. The partial and exhaustive suites must pass on
the unmutated production file; the exhaustive suite is the ground truth for
whether a survivor is a real gap.
