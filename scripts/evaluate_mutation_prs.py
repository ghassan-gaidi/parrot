#!/usr/bin/env python3
"""Mutation-mode evaluation harness on real merged pull requests.

Materializes selected PRs from `studies/real_pr_eval/results.json` as shallow
git repositories under a work directory, runs Parrot's mutation mode on the PR
range, and records the JSON result for each PR. Dependencies and test runners
must be available in the checkout (the harness only fetches source).

Usage:
    python3 scripts/evaluate_mutation_prs.py \
        --parrot target/release/parrot \
        --sample studies/real_pr_mutation/sample.json \
        --work /tmp/parrot-mut-eval \
        --out studies/real_pr_mutation/results.json
"""

import argparse
import json
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def run(cmd, cwd=None, timeout=None):
    return subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, timeout=timeout)


def materialize(repo_dir: Path, repo: str, base: str, head: str) -> None:
    if (repo_dir / ".git").exists():
        return
    repo_dir.mkdir(parents=True, exist_ok=True)
    for args in (
        ["init", "-q"],
        ["remote", "add", "origin", f"https://github.com/{repo}.git"],
        ["fetch", "-q", "--depth", "1", "origin", base],
        ["fetch", "-q", "--depth", "1", "origin", head],
        ["checkout", "-q", "--detach", head],
    ):
        proc = run(["git", "-C", str(repo_dir), *args], timeout=180)
        if proc.returncode != 0:
            raise SystemExit(f"git {' '.join(args)} failed in {repo_dir}: {proc.stderr[-400:]}")


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--parrot", default=str(ROOT / "target/release/parrot"))
    ap.add_argument("--sample", default=str(ROOT / "studies/real_pr_mutation/sample.json"))
    ap.add_argument("--work", default="/tmp/parrot-mut-eval")
    ap.add_argument("--out", default=str(ROOT / "studies/real_pr_mutation/results.json"))
    ap.add_argument("--max-mutants", default="25")
    ap.add_argument("--timeout-multiplier", default="3")
    ap.add_argument("--only", action="append", default=[], help="repo#number to run")
    args = ap.parse_args()

    corpus = json.load(open(ROOT / "studies/real_pr_eval/results.json"))
    by_key = {(r["repo"], r["number"]): r for r in corpus}
    sample = json.load(open(args.sample))
    work = Path(args.work)
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    if out_path.exists():
        saved = json.load(open(out_path))
    else:
        saved = {"sample": [], "results": []}
    done = {(r["repo"], r["number"]) for r in saved["results"]}

    for entry in sample["prs"]:
        key = (entry["repo"], entry["number"])
        if args.only and f"{entry['repo']}#{entry['number']}" not in args.only:
            continue
        if key in done:
            print(f"skip {key} (already in {out_path})")
            continue
        pr = by_key[key]
        repo_dir = work / f"{entry['repo'].replace('/', '__')}__{entry['number']}"
        materialize(repo_dir, entry["repo"], pr["base"], pr["head"])
        cmd = [
            args.parrot, "diff", f"{pr['base']}..{pr['head']}",
            "--format", "json", "--no-cache", "--fail-on", "none",
            "--max-mutants", str(args.max_mutants),
            "--timeout-multiplier", str(args.timeout_multiplier),
        ]
        print(f"run {entry['repo']}#{entry['number']} ...", flush=True)
        start = time.monotonic()
        try:
            proc = run(cmd, cwd=repo_dir, timeout=1800)
            wall_ms = int((time.monotonic() - start) * 1000)
            try:
                payload = json.loads(proc.stdout)
            except json.JSONDecodeError:
                payload = None
            record = {
                "repo": entry["repo"],
                "number": entry["number"],
                "language": pr["language"],
                "title": pr["title"],
                "base": pr["base"],
                "head": pr["head"],
                "exit_code": proc.returncode,
                "wall_ms": wall_ms,
                "json": payload,
                "stderr_tail": proc.stderr[-1500:],
            }
        except subprocess.TimeoutExpired:
            record = {
                "repo": entry["repo"],
                "number": entry["number"],
                "language": pr["language"],
                "title": pr["title"],
                "base": pr["base"],
                "head": pr["head"],
                "exit_code": None,
                "wall_ms": int((time.monotonic() - start) * 1000),
                "json": None,
                "stderr_tail": "harness timeout after 1800s",
            }
        saved["results"].append(record)
        # Merge with the file on disk so an earlier run's entries are not lost.
        if out_path.exists():
            try:
                on_disk = json.load(open(out_path))
                keys = {(r["repo"], r["number"]) for r in saved["results"]}
                for item in on_disk.get("results", []):
                    if (item["repo"], item["number"]) not in keys:
                        saved["results"].append(item)
            except (json.JSONDecodeError, KeyError):
                pass
        out_path.write_text(json.dumps(saved, indent=2) + "\n")
        summary = (record["json"] or {}).get("summary", {})
        print(f"  exit={record['exit_code']} wall={record['wall_ms']}ms summary={summary}", flush=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
