#!/usr/bin/env python3
"""Fetch a streamable SWE-bench Verified sample (patch + test_patch).

Uses the Hugging Face datasets-server rows endpoint (100 rows per request), so
no multi-GB parquet download is needed.

Output: data/swebench_corpus.jsonl (gitignored).
"""

import json
import pathlib
import sys
import time
import urllib.parse
import urllib.request

DATASET = "princeton-nlp/SWE-bench_Verified"
CONFIG = "default"
SPLIT = "test"
BASE = "https://datasets-server.huggingface.co/rows"
OUT = pathlib.Path("data/swebench_corpus.jsonl")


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
    wanted = int(sys.argv[1]) if len(sys.argv) > 1 else 150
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
                break
            rows = payload.get("rows", [])
            if not rows:
                break
            for wrapped in rows:
                row = wrapped["row"]
                if not row.get("patch") or not row.get("test_patch"):
                    continue
                out.write(
                    json.dumps(
                        {
                            "instance_id": row.get("instance_id"),
                            "repo": row.get("repo"),
                            "base_commit": row.get("base_commit"),
                            "patch": row.get("patch"),
                            "test_patch": row.get("test_patch"),
                            "fail_to_pass": row.get("FAIL_TO_PASS"),
                            "difficulty": row.get("difficulty"),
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
    print(f"wrote {kept} SWE-bench instances to {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
