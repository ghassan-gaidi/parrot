#!/usr/bin/env python3
"""Fetch a small, reproducible AIDev (hao-li/AIDev) sample.

Streams `pr_commit_details` rows through the Hugging Face datasets-server
(100 rows per request) instead of downloading the multi-GB parquet file, and
keeps only rows whose changed file is a supported test file.

Output: data/aidev_corpus.jsonl (gitignored).
"""

import json
import pathlib
import sys
import time
import urllib.parse
import urllib.request

DATASET = "hao-li/AIDev"
CONFIG = "pr_commit_details"
SPLIT = "train"
BASE = "https://datasets-server.huggingface.co/rows"
OUT = pathlib.Path("data/aidev_corpus.jsonl")

TEST_MARKERS = (".test.", ".spec.", "_test.", "test_", "/tests/", "/test/", "__tests__")


def is_test_file(name: str) -> bool:
    lowered = name.lower()
    return any(marker in lowered for marker in TEST_MARKERS)


def language(name: str):
    extension = name.rsplit(".", 1)[-1].lower()
    return {
        "ts": "typescript",
        "tsx": "tsx",
        "js": "javascript",
        "jsx": "javascript",
        "mjs": "javascript",
        "py": "python",
        "rs": "rust",
    }.get(extension)


def fetch(offset: int, length: int):
    query = urllib.parse.urlencode(
        {
            "dataset": DATASET,
            "config": CONFIG,
            "split": SPLIT,
            "offset": offset,
            "length": length,
        }
    )
    with urllib.request.urlopen(f"{BASE}?{query}", timeout=60) as response:
        return json.load(response)


def main() -> int:
    wanted = int(sys.argv[1]) if len(sys.argv) > 1 else 120
    page = 100
    offset = 0
    kept = 0
    OUT.parent.mkdir(parents=True, exist_ok=True)
    with OUT.open("w", encoding="utf-8") as out:
        while kept < wanted:
            try:
                payload = fetch(offset, page)
            except Exception as error:  # noqa: BLE001
                print(f"fetch failed at offset {offset}: {error}", file=sys.stderr)
                # The full pr_commit_details parquet is ~12 GB, so the viewer's
                # random-access endpoint refuses it. Fall back to the
                # first-rows endpoint, which returns the first 70 rows.
                if offset == 0:
                    try:
                        with urllib.request.urlopen(
                            "https://datasets-server.huggingface.co/first-rows"
                            f"?dataset={DATASET}&config={CONFIG}&split={SPLIT}",
                            timeout=60,
                        ) as response:
                            payload = json.load(response)
                    except Exception as inner:  # noqa: BLE001
                        print(f"first-rows fallback failed: {inner}", file=sys.stderr)
                        break
                else:
                    break
            rows = payload.get("rows", [])
            if not rows:
                break
            for wrapped in rows:
                row = wrapped["row"]
                filename = row.get("filename") or ""
                lang = language(filename)
                if not lang or not is_test_file(filename):
                    continue
                patch = row.get("patch") or ""
                if "@@" not in patch:
                    continue
                out.write(
                    json.dumps(
                        {
                            "pr_id": row.get("pr_id"),
                            "sha": row.get("sha"),
                            "author": row.get("author"),
                            "committer": row.get("committer"),
                            "filename": filename,
                            "status": row.get("status"),
                            "additions": row.get("additions"),
                            "deletions": row.get("deletions"),
                            "language": lang,
                            "patch": patch,
                        }
                    )
                    + "\n"
                )
                kept += 1
                if kept >= wanted:
                    break
            offset += page
            print(f"scanned {offset} rows, kept {kept}", file=sys.stderr)
            time.sleep(0.2)
    print(f"wrote {kept} test-file patches to {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
