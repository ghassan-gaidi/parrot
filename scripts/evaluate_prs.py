#!/usr/bin/env python3
"""Real-world PR evaluation harness for Parrot.

Fetches recent merged pull requests that touch test files from public
repositories in three languages, materializes the base and head commits in a
local shallow git repository, and runs:

    parrot diff BASE..HEAD --static-only --format json

Results (including every static finding and the run's wall time) are written
incrementally to a JSON file for triage. Only the GitHub CLI (`gh`) and git are
required.

Usage:
    python3 scripts/evaluate_prs.py --parrot target/release/parrot \
        --out studies/real_pr_eval/results.json --per-repo 4 --per-language 20
"""

import argparse
import json
import subprocess
import sys
import time
from pathlib import Path

# Public repositories with active maintenance and tests in each language.
REPOS = {
    "typescript": [
        "sindresorhus/ky",
        "pmndrs/zustand",
        "unjs/ofetch",
        "colinhacks/zod",
        "honojs/hono",
        "sindresorhus/p-queue",
        "trpc/trpc",
        "testing-library/react-testing-library",
    ],
    "python": [
        "pallets/itsdangerous",
        "Kludex/starlette",
        "encode/httpx",
        "pypa/packaging",
        "aio-libs/multidict",
        "pytest-dev/pluggy",
        "tiangolo/typer",
        "urllib3/urllib3",
    ],
    "rust": [
        "dtolnay/thiserror",
        "dtolnay/anyhow",
        "dtolnay/semver",
        "rust-lang/log",
        "bitflags/bitflags",
        "tokio-rs/bytes",
        "mitsuhiko/insta",
        "serde-rs/json",
    ],
}

# Source extensions by language (mirrors src/ast/mod.rs).
EXTENSIONS = {
    "typescript": {".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs"},
    "python": {".py"},
    "rust": {".rs"},
}

TEST_DIRS = {"tests", "test", "__tests__", "spec", "specs", "e2e", "integration_tests"}


def is_test_path(path: str) -> bool:
    """Mirror of git::is_test_path in src/git.rs."""
    s = path.replace("\\", "/").lower()
    file = s.rsplit("/", 1)[-1]
    parts = s.split("/")[:-1]
    return (
        any(part in TEST_DIRS for part in parts)
        or ".test." in file
        or ".spec." in file
        or "_test." in file
        or "test_" in file
        or file.endswith("_test.rs")
    )


def gh_api(endpoint: str, jq: str | None = None):
    cmd = ["gh", "api", endpoint]
    if jq:
        cmd += ["--jq", jq]
    for attempt in range(3):
        proc = subprocess.run(cmd, capture_output=True, text=True)
        if proc.returncode == 0:
            return proc.stdout if jq else json.loads(proc.stdout)
        if attempt == 2:
            print(f"  gh api failed: {endpoint}: {proc.stderr.strip()[:200]}", file=sys.stderr)
            return None
        time.sleep(2 + attempt * 3)
    return None


def git(repo_dir: Path, *args: str, timeout: int = 120) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["git", "-C", str(repo_dir), *args],
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def ensure_repo(repo_dir: Path, repo: str) -> bool:
    if (repo_dir / ".git").exists():
        return True
    repo_dir.mkdir(parents=True, exist_ok=True)
    git(repo_dir, "init", "-q")
    git(repo_dir, "remote", "add", "origin", f"https://github.com/{repo}.git")
    return True


def fetch_commit(repo_dir: Path, sha: str) -> bool:
    probe = git(repo_dir, "cat-file", "-e", f"{sha}^{{commit}}")
    if probe.returncode == 0:
        return True
    for _ in range(2):
        res = git(repo_dir, "fetch", "-q", "--depth", "1", "origin", sha, timeout=180)
        if res.returncode == 0:
            return True
    return False


def qualifying_prs(repo: str, language: str, want: int):
    """Return recent merged PRs that touch a supported test file."""
    ext = EXTENSIONS[language]
    search = gh_api(
        f"search/issues?q=repo:{repo}+is:pr+is:merged&sort=updated&order=desc&per_page=100"
    )
    if not search:
        return []
    found = []
    for item in search.get("items", []):
        number = item["number"]
        files = gh_api(f"repos/{repo}/pulls/{number}/files?per_page=100")
        if files is None:
            continue
        names = [f["filename"] for f in files]
        supported_tests = [
            n for n in names if is_test_path(n) and Path(n).suffix.lower() in ext
        ]
        supported_src = [
            n for n in names if not is_test_path(n) and Path(n).suffix.lower() in ext
        ]
        # Skip truncated listings and PRs without supported test changes.
        if len(files) >= 100 or not supported_tests:
            continue
        pr = gh_api(f"repos/{repo}/pulls/{number}")
        if not pr or not pr.get("merged_at"):
            continue
        # The PR diff is merge-base(base, head)..head. base.sha can be a newer
        # base tip, so ask the compare API for the actual merge base.
        base_sha = pr["base"]["sha"]
        compare = gh_api(
            f"repos/{repo}/compare/{base_sha}...{pr['head']['sha']}"
        )
        if compare and compare.get("merge_base_commit"):
            base_sha = compare["merge_base_commit"]["sha"]
        found.append(
            {
                "number": number,
                "title": pr.get("title", item.get("title", "")),
                "merged_at": pr["merged_at"],
                "base": base_sha,
                "head": pr["head"]["sha"],
                "files": names,
                "test_files": supported_tests,
                "source_files": supported_src,
            }
        )
        if len(found) >= want:
            break
        time.sleep(0.3)
    return found


def run_parrot(parrot: Path, repo_dir: Path, base: str, head: str):
    started = time.perf_counter()
    proc = subprocess.run(
        [
            str(parrot),
            "diff",
            f"{base}..{head}",
            "--static-only",
            "--format",
            "json",
        ],
        cwd=repo_dir,
        capture_output=True,
        text=True,
        timeout=120,
    )
    wall_ms = int((time.perf_counter() - started) * 1000)
    report = None
    try:
        report = json.loads(proc.stdout)
    except json.JSONDecodeError:
        pass
    return proc.returncode, report, wall_ms, proc.stderr


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--parrot", required=True, type=Path)
    parser.add_argument("--out", required=True, type=Path)
    parser.add_argument("--workdir", type=Path, default=Path("/tmp/parrot-pr-eval"))
    parser.add_argument("--per-repo", type=int, default=4)
    parser.add_argument("--per-language", type=int, default=20)
    parser.add_argument("--languages", default="typescript,python,rust")
    parser.add_argument(
        "--from-results",
        type=Path,
        default=None,
        help="Reuse the exact PRs and commits from an earlier results file instead "
        "of searching GitHub for recent merged PRs. Use this to compare two "
        "Parrot builds on the same corpus.",
    )
    args = parser.parse_args()

    parrot = args.parrot.resolve()
    languages = [l.strip() for l in args.languages.split(",") if l.strip()]
    args.out.parent.mkdir(parents=True, exist_ok=True)
    results = []
    if args.out.exists():
        try:
            results = json.loads(args.out.read_text())
        except json.JSONDecodeError:
            results = []

    done = {(r["repo"], r["number"]) for r in results}
    reuse: dict[tuple[str, int], dict] = {}
    if args.from_results:
        for entry in json.loads(args.from_results.read_text()):
            reuse[(entry["repo"], entry["number"])] = entry
    for language in languages:
        taken = sum(1 for r in results if r["language"] == language)
        for repo in REPOS[language]:
            if taken >= args.per_language:
                break
            print(f"== {language}: {repo} ({taken}/{args.per_language})", flush=True)
            if reuse:
                prs = []
                for entry in reuse.values():
                    if entry["language"] != language or entry["repo"] != repo:
                        continue
                    prs.append(
                        {
                            "number": entry["number"],
                            "title": entry["title"],
                            "merged_at": entry["merged_at"],
                            "base": entry["base"],
                            "head": entry["head"],
                            "files": None,
                            "files_changed": entry["files_changed"],
                            "test_files": entry["test_files"],
                            "source_files": entry["source_files"],
                        }
                    )
                    if len(prs) >= args.per_repo:
                        break
            else:
                prs = qualifying_prs(repo, language, args.per_repo)
            repo_dir = args.workdir / repo.replace("/", "__")
            ensure_repo(repo_dir, repo)
            for pr in prs:
                if taken >= args.per_language:
                    break
                key = (repo, pr["number"])
                if key in done:
                    continue
                print(f"  PR #{pr['number']} {pr['title'][:70]}", flush=True)
                if not (
                    fetch_commit(repo_dir, pr["base"])
                    and fetch_commit(repo_dir, pr["head"])
                ):
                    print("    fetch failed; skipped", file=sys.stderr)
                    continue
                # Parrot treats a repository without HEAD as empty; check out
                # the PR head so range mode reads the right revision.
                checkout = git(repo_dir, "checkout", "-q", "--detach", pr["head"], timeout=180)
                if checkout.returncode != 0:
                    print(
                        f"    checkout failed: {checkout.stderr.strip()[:200]}",
                        file=sys.stderr,
                    )
                    continue
                diff = git(repo_dir, "diff", "--name-only", pr["base"], pr["head"])
                git_files = sorted(
                    p for p in diff.stdout.splitlines() if p.strip()
                )
                if pr.get("files") is not None:
                    pr["range_files_match"] = git_files == sorted(pr["files"])
                else:
                    pr["range_files_match"] = len(git_files) == pr["files_changed"]
                rc, report, wall_ms, stderr = run_parrot(
                    parrot, repo_dir, pr["base"], pr["head"]
                )
                if report is None:
                    print(f"    parrot error rc={rc}: {stderr.strip()[:200]}", file=sys.stderr)
                    continue
                entry = {
                    "language": language,
                    "repo": repo,
                    "number": pr["number"],
                    "title": pr["title"],
                    "merged_at": pr["merged_at"],
                    "base": pr["base"],
                    "head": pr["head"],
                    "test_files": pr["test_files"],
                    "source_files": pr["source_files"],
                    "files_changed": (
                        len(pr["files"])
                        if pr.get("files") is not None
                        else pr["files_changed"]
                    ),
                    "range_files_match": pr["range_files_match"],
                    "exit_code": rc,
                    "wall_ms": wall_ms,
                    "duration_ms": report.get("duration_ms"),
                    "files_scanned": report.get("files_scanned"),
                    "findings": report.get("static_findings", []),
                }
                results.append(entry)
                done.add(key)
                taken += 1
                args.out.write_text(json.dumps(results, indent=2) + "\n")
                n = len(entry["findings"])
                rules = sorted({f["rule"] for f in entry["findings"]})
                print(
                    f"    {entry['duration_ms']} ms, {entry['files_scanned']} files, "
                    f"{n} finding(s) {','.join(rules)}",
                    flush=True,
                )
    total_findings = sum(len(r["findings"]) for r in results)
    print(f"done: {len(results)} PRs, {total_findings} finding(s)")


if __name__ == "__main__":
    main()
