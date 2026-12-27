#!/usr/bin/env python3
"""Re-check every surviving mutant against the repository's full test suite.

The mutation evaluation runs the project's diff-scoped test selection. To tell
a real coverage gap from a false survivor, each survivor is applied in turn to
the PR head checkout and the project's full suite is run. A survivor that the
full suite kills is a scope-caused false survivor; one that still passes is a
candidate real gap (or an equivalent mutant, judged by hand).

Usage:
    python3 scripts/triage_survivors.py --work /tmp/parrot-mut-eval \
        --results studies/real_pr_mutation/results.json \
        --out studies/real_pr_mutation/full_suite.json
"""

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Full-suite command per repository (run from the PR head checkout).
FULL_SUITE = {
    "bitflags/bitflags": (["cargo", "test", "--all-features"], {"CARGO_TERM_COLOR": "never"}),
    "dtolnay/anyhow": (["cargo", "test", "--all-features"], {"CARGO_TERM_COLOR": "never"}),
    "dtolnay/semver": (["cargo", "test", "--all-features"], {"CARGO_TERM_COLOR": "never"}),
    "dtolnay/thiserror": (["cargo", "test", "--all-features"], {"CARGO_TERM_COLOR": "never"}),
    # log's max_level_* features are mutually exclusive, so --all-features
    # cannot compile; enable the KV features instead.
    "rust-lang/log": (
        ["cargo", "test", "--features", "std,kv,kv_sval,kv_std,kv_serde"],
        {"CARGO_TERM_COLOR": "never"},
    ),
    "Kludex/starlette": ([".venv/bin/python", "-m", "pytest", "-q"], {"PYTHONPATH": "."}),
    "pypa/packaging": ([".venv/bin/python", "-m", "pytest", "-q"], {"PYTHONPATH": "src"}),
    "unjs/ofetch": (["npx", "vitest", "run"], {}),
    "pmndrs/zustand": (["npx", "vitest", "run"], {}),
}


def locate(src: str, line: int, original: str) -> tuple[int, int]:
    """Find the byte range of `original` on/after `line` (1-based)."""
    lines = src.splitlines(keepends=True)
    if line < 1 or line > len(lines):
        raise ValueError(f"line {line} out of range")
    base = sum(len(l.encode()) for l in lines[: line - 1])
    idx = src.encode().find(original.encode(), base)
    if idx < 0:
        idx = src.find(original, base)
        if idx < 0:
            raise ValueError(f"original text not found from line {line}: {original[:60]!r}")
        return idx, idx + len(original)
    return idx, idx + len(original.encode())


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", default="/tmp/parrot-mut-eval")
    ap.add_argument("--results", default=str(ROOT / "studies/real_pr_mutation/results.json"))
    ap.add_argument("--out", default=str(ROOT / "studies/real_pr_mutation/full_suite.json"))
    ap.add_argument("--only", action="append", default=[])
    ap.add_argument("--timeout", type=int, default=900)
    args = ap.parse_args()

    results = json.load(open(args.results))["results"]
    out_path = Path(args.out)
    saved = json.load(open(out_path)) if out_path.exists() else {"checks": []}
    done = {(c["repo"], c["number"], c["mutant"]) for c in saved["checks"]}

    for entry in results:
        repo, number = entry["repo"], entry["number"]
        key = f"{repo}#{number}"
        if args.only and key not in args.only:
            continue
        survivors = []
        for run in (entry.get("json") or {}).get("mutation", []):
            for result in run.get("results", []):
                if result["status"] == "survived":
                    survivors.append(result["mutant"])
        if not survivors:
            continue
        repo_dir = Path(args.work) / f"{repo.replace('/', '__')}__{number}"
        cmd, extra_env = FULL_SUITE[repo]
        env = dict(os.environ)
        env.update(extra_env)
        for mutant in survivors:
            if (repo, number, mutant["id"]) in done:
                continue
            source = repo_dir / mutant["file"]
            original_bytes = source.read_bytes()
            text = original_bytes.decode("utf-8")
            try:
                start, end = locate(text, mutant["line"], mutant["original"])
                mutated = text[:start] + mutant["replacement"] + text[end:]
                source.write_text(mutated, encoding="utf-8")
                began = time.monotonic()
                proc = subprocess.run(
                    cmd, cwd=repo_dir, env=env, capture_output=True, text=True,
                    timeout=args.timeout,
                )
                duration_ms = int((time.monotonic() - began) * 1000)
                output = (proc.stdout + "\n" + proc.stderr)[-4000:]
                killed = proc.returncode != 0
                record = {
                    "repo": repo,
                    "number": number,
                    "mutant": mutant["id"],
                    "file": mutant["file"],
                    "line": mutant["line"],
                    "operator": mutant["operator"],
                    "function": mutant.get("function"),
                    "original": mutant["original"],
                    "replacement": mutant["replacement"],
                    "full_suite_command": " ".join(cmd),
                    "full_suite_exit_code": proc.returncode,
                    "full_suite_killed": killed,
                    "duration_ms": duration_ms,
                    "output_tail": output,
                }
            except subprocess.TimeoutExpired:
                record = {
                    "repo": repo, "number": number, "mutant": mutant["id"],
                    "file": mutant["file"], "line": mutant["line"],
                    "operator": mutant["operator"], "function": mutant.get("function"),
                    "original": mutant["original"], "replacement": mutant["replacement"],
                    "full_suite_command": " ".join(cmd),
                    "full_suite_exit_code": None,
                    "full_suite_killed": False,
                    "duration_ms": args.timeout * 1000,
                    "output_tail": "full-suite timeout",
                }
            finally:
                source.write_bytes(original_bytes)
                subprocess.run(["git", "-C", str(repo_dir), "checkout", "--", "."],
                               capture_output=True)
            saved["checks"].append(record)
            out_path.parent.mkdir(parents=True, exist_ok=True)
            out_path.write_text(json.dumps(saved, indent=2) + "\n")
            print(f"{key} {mutant['id']}: full suite {'KILLED' if record['full_suite_killed'] else 'passed'} "
                  f"({duration_ms}ms) {mutant['file']}:{mutant['line']} {mutant['operator']}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
