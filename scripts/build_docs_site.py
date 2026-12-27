#!/usr/bin/env python3
"""Build the static documentation site from the repository's Markdown files.

Requires the `markdown` package (`pip install markdown`). Output goes to
`docs/site/` and is self-contained: HTML pages plus one stylesheet. The script
is deterministic, so it can run in CI and be checked for drift.

Usage:
    python3 scripts/build_docs_site.py
    python3 scripts/build_docs_site.py --out docs/site --check
"""

import argparse
import html
import posixpath
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SITE_NAME = "Parrot"
REPO_URL = "https://github.com/ghassan-gaidi/parrot"

# (source markdown, output html, nav group, nav label)
PAGES = [
    ("README.md", "index.html", "Overview", "Home"),
    ("docs/RULES.md", "rules.html", "Guides", "Static rules"),
    ("docs/MUTATION.md", "mutation.html", "Guides", "Mutation testing"),
    ("docs/CLI.md", "cli.html", "Guides", "Command line"),
    ("docs/AGENTS.md", "agents.html", "Guides", "Agent setup"),
    ("docs/ARCHITECTURE.md", "architecture.html", "Guides", "Architecture"),
    ("docs/EVALUATION.md", "evaluation.html", "Evidence", "Real-PR evaluation"),
    ("docs/SEEDED_STUDY.md", "seeded-study.html", "Evidence", "Seeded study"),
    ("docs/CASE_STUDY.md", "case-study.html", "Evidence", "Case study: fd"),
    ("docs/CASE_STUDY_2.md", "case-study-2.html", "Evidence", "Case study: Starlette and Zustand"),
    ("BENCHMARKS.md", "benchmarks.html", "Evidence", "Benchmarks"),
    ("CHANGELOG.md", "changelog.html", "Project", "Changelog"),
    ("CONTRIBUTING.md", "contributing.html", "Project", "Contributing"),
    ("SECURITY.md", "security.html", "Project", "Security"),
]
SOURCE_TO_HTML = {src: out for src, out, _, _ in PAGES}
NAV_GROUPS = ["Overview", "Guides", "Evidence", "Project"]

LINK_RE = re.compile(r"(!?)(\[[^\]]*\])\(([^)\s]+)(\s+\"[^\"]*\")?\)")

CSS = """:root {
  --bg: #ffffff;
  --fg: #1b1f24;
  --muted: #5b6470;
  --line: #d8dee6;
  --accent: #0b6e4f;
  --code-bg: #f4f6f8;
  --side: #f7f9fb;
}
* { box-sizing: border-box; }
html { scroll-behavior: smooth; }
body {
  margin: 0;
  color: var(--fg);
  background: var(--bg);
  font: 16px/1.6 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
}
a { color: var(--accent); text-decoration: none; }
a:hover { text-decoration: underline; }
.layout { display: flex; min-height: 100vh; }
.sidebar {
  width: 260px;
  flex: 0 0 260px;
  border-right: 1px solid var(--line);
  background: var(--side);
  padding: 24px 18px 40px;
  position: sticky;
  top: 0;
  align-self: flex-start;
  max-height: 100vh;
  overflow-y: auto;
}
.brand { display: block; font-size: 22px; font-weight: 700; color: var(--fg); margin-bottom: 2px; }
.tagline { color: var(--muted); font-size: 13px; margin: 0 0 22px; }
.nav-group { margin: 0 0 18px; }
.nav-group h2 {
  font-size: 11px;
  letter-spacing: 0.08em;
  text-transform: uppercase;
  color: var(--muted);
  margin: 0 0 6px;
}
.nav-group a {
  display: block;
  padding: 3px 8px;
  border-radius: 6px;
  color: var(--fg);
  font-size: 14px;
}
.nav-group a:hover { background: #e9eef3; text-decoration: none; }
.nav-group a.active { background: #dcefe6; color: var(--accent); font-weight: 600; }
.sidebar .repo { font-size: 13px; margin-top: 24px; display: block; }
main { flex: 1; min-width: 0; padding: 32px 44px 80px; max-width: 980px; }
main h1 { font-size: 32px; line-height: 1.2; margin: 0 0 20px; }
main h2 { font-size: 24px; margin: 36px 0 12px; padding-top: 4px; }
main h3 { font-size: 19px; margin: 28px 0 8px; }
main p, main li { max-width: 78ch; }
main blockquote {
  margin: 0 0 20px;
  padding: 4px 18px;
  border-left: 4px solid var(--accent);
  background: #f2f8f5;
  color: #243b32;
}
main code {
  font: 13.5px/1.5 ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
  background: var(--code-bg);
  padding: 1px 5px;
  border-radius: 4px;
}
main pre {
  background: var(--code-bg);
  border: 1px solid var(--line);
  border-radius: 8px;
  padding: 14px 16px;
  overflow-x: auto;
}
main pre code { background: none; padding: 0; font-size: 13px; }
main table { border-collapse: collapse; margin: 16px 0 24px; font-size: 14.5px; }
main th, main td { border: 1px solid var(--line); padding: 7px 11px; text-align: left; vertical-align: top; }
main th { background: var(--side); }
main img { max-width: 100%; }
main hr { border: 0; border-top: 1px solid var(--line); margin: 32px 0; }
footer { color: var(--muted); font-size: 13px; border-top: 1px solid var(--line); margin-top: 48px; padding-top: 16px; }
@media (max-width: 820px) {
  .layout { display: block; }
  .sidebar { width: auto; position: static; max-height: none; border-right: 0; border-bottom: 1px solid var(--line); }
  main { padding: 24px 20px 60px; }
}
"""


def rewrite_links(markdown_text, source_rel, depth):
    def replace(match):
        bang, label, target, title = match.groups()
        title = title or ""
        if target.startswith(("http://", "https://", "mailto:", "#")):
            return match.group(0)
        path, _, anchor = target.partition("#")
        path = path.split("?", 1)[0]
        resolved = posixpath.normpath(posixpath.join(posixpath.dirname(source_rel), path))
        if resolved in SOURCE_TO_HTML:
            new_target = SOURCE_TO_HTML[resolved]
            if anchor:
                new_target += "#" + anchor
            return f"{bang}{label}({new_target}{title})"
        exists = (ROOT / resolved).exists()
        if path.endswith("/") or (exists and (ROOT / resolved).is_dir()):
            url = f"{REPO_URL}/tree/main/{resolved}"
            if not path.endswith("/"):
                url += "/"
        elif path in ("", "."):
            url = f"{REPO_URL}/tree/main"
        else:
            url = f"{REPO_URL}/blob/main/{resolved}"
        return f"{bang}{label}({url}{title})"

    return LINK_RE.sub(replace, markdown_text)


def render_page(source_rel, out_rel, body_html, depth):
    title_match = re.search(r"<h1[^>]*>(.*?)</h1>", body_html, re.S)
    title = re.sub(r"<[^>]+>", "", title_match.group(1)).strip() if title_match else SITE_NAME
    title = html.unescape(title)
    page_title = title if out_rel == "index.html" else f"{title} - {SITE_NAME}"
    nav_parts = []
    for group in NAV_GROUPS:
        items = []
        for src, out, grp, label in PAGES:
            if grp != group:
                continue
            cls = ' class="active"' if out == out_rel else ""
            items.append(f'<a href="{out}"{cls}>{html.escape(label)}</a>')
        nav_parts.append(
            f'<div class="nav-group"><h2>{group}</h2>{"".join(items)}</div>'
        )
    sidebar = (
        '<aside class="sidebar">'
        f'<a class="brand" href="index.html">{SITE_NAME}</a>'
        '<p class="tagline">Audit tests. Break the change. Show the evidence.</p>'
        f'{"".join(nav_parts)}'
        f'<a class="repo" href="{REPO_URL}">Source on GitHub</a>'
        "</aside>"
    )
    return (
        "<!doctype html>\n"
        '<html lang="en">\n<head>\n<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        f"<title>{html.escape(page_title)}</title>\n"
        '<link rel="stylesheet" href="assets/style.css">\n'
        "</head>\n<body>\n"
        f'<div class="layout">{sidebar}'
        f"<main>\n{body_html}\n"
        f'<footer>Parrot documentation. Edit the Markdown in the repository and rebuild with <code>scripts/build_docs_site.py</code>.</footer>'
        "</main></div>\n</body>\n</html>\n"
    )


def build(out_dir, check_only=False):
    try:
        import markdown  # noqa: F401
    except ImportError:
        raise SystemExit("The 'markdown' Python package is required: pip install markdown")
    md = markdown.Markdown(
        extensions=["tables", "fenced_code", "toc", "sane_lists", "attr_list"],
        extension_configs={"toc": {"permalink": False}},
    )
    files = {}
    for src, out, _, _ in PAGES:
        text = (ROOT / src).read_text(encoding="utf-8")
        rewritten = rewrite_links(text, src, 0)
        md.reset()
        body = md.convert(rewritten)
        files[out] = render_page(src, out, body, 0)
    files["assets/style.css"] = CSS

    if check_only:
        stale = []
        for rel, content in files.items():
            target = out_dir / rel
            if not target.exists() or target.read_text(encoding="utf-8") != content:
                stale.append(rel)
        if stale:
            print("stale docs/site files:", ", ".join(stale), file=sys.stderr)
            return 1
        print(f"docs site is up to date ({len(files)} files)")
        return 0

    if out_dir.exists():
        for child in out_dir.iterdir():
            if child.is_dir():
                shutil.rmtree(child)
            else:
                child.unlink()
    out_dir.mkdir(parents=True, exist_ok=True)
    for rel, content in files.items():
        target = out_dir / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")
    print(f"built {len(files)} files in {out_dir}")
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "docs/site"))
    ap.add_argument("--check", action="store_true")
    args = ap.parse_args()
    sys.exit(build(Path(args.out), args.check))


if __name__ == "__main__":
    main()
