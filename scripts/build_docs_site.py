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
    (
        "docs/CASE_STUDY_FD.md",
        "case-study-fd.html",
        "Evidence",
        "Case study: fd",
    ),
    (
        "docs/CASE_STUDY_STARLETTE_ZUSTAND.md",
        "case-study-starlette-zustand.html",
        "Evidence",
        "Case study: Starlette and Zustand",
    ),
    ("docs/BENCHMARKS.md", "benchmarks.html", "Evidence", "Benchmarks"),
    ("CHANGELOG.md", "changelog.html", "Project", "Changelog"),
    ("CONTRIBUTING.md", "contributing.html", "Project", "Contributing"),
    ("SECURITY.md", "security.html", "Project", "Security"),
]
SOURCE_TO_HTML = {src: out for src, out, _, _ in PAGES}
NAV_GROUPS = ["Overview", "Guides", "Evidence", "Project"]

LINK_RE = re.compile(r"(!?)(\[[^\]]*\])\(([^)\s]+)(\s+\"[^\"]*\")?\)")

CSS = """:root {
  --bg: #ffffff;
  --bg-soft: #f7f9fb;
  --fg: #0f172a;
  --fg-soft: #334155;
  --muted: #64748b;
  --line: #e2e8f0;
  --line-strong: #cbd5e1;
  --accent: #047857;
  --accent-strong: #065f46;
  --accent-soft: #ecfdf5;
  --code-bg: #0f172a;
  --code-fg: #e2e8f0;
  --radius: 10px;
  --shadow: 0 1px 2px rgba(15, 23, 42, 0.06), 0 8px 24px rgba(15, 23, 42, 0.05);
  --sans: "Inter", ui-sans-serif, system-ui, -apple-system, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
  --mono: "JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
}
* { box-sizing: border-box; }
html { scroll-behavior: smooth; -webkit-text-size-adjust: 100%; }
body {
  margin: 0;
  color: var(--fg);
  background: var(--bg);
  font: 16px/1.65 var(--sans);
  -webkit-font-smoothing: antialiased;
  text-rendering: optimizeLegibility;
}
a { color: var(--accent); text-decoration: none; }
a:hover { color: var(--accent-strong); text-decoration: underline; text-underline-offset: 2px; }
a:focus-visible, button:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; border-radius: 4px; }
.skip {
  position: absolute; left: -9999px; top: 8px; z-index: 100;
  background: var(--fg); color: #fff; padding: 8px 14px; border-radius: 6px;
}
.skip:focus { left: 8px; }
.layout { display: flex; min-height: 100vh; }

/* Sidebar */
.sidebar {
  width: 272px;
  flex: 0 0 272px;
  border-right: 1px solid var(--line);
  background: var(--bg-soft);
  padding: 26px 18px 28px;
  position: sticky;
  top: 0;
  align-self: flex-start;
  max-height: 100vh;
  overflow-y: auto;
  display: flex;
  flex-direction: column;
  gap: 22px;
}
.sidebar-head { padding: 0 8px; }
.brand { display: inline-flex; align-items: center; gap: 10px; color: var(--fg); font-size: 18px; font-weight: 700; letter-spacing: -0.01em; }
.brand:hover { text-decoration: none; color: var(--fg); }
.brand svg { display: block; border-radius: 8px; box-shadow: 0 2px 6px rgba(4, 120, 87, 0.28); }
.tagline { color: var(--muted); font-size: 12.5px; line-height: 1.5; margin: 10px 0 0; }
.nav { display: flex; flex-direction: column; gap: 18px; }
.nav-group h2 {
  font-size: 11px;
  font-weight: 600;
  letter-spacing: 0.09em;
  text-transform: uppercase;
  color: var(--muted);
  margin: 0 0 6px;
  padding: 0 10px;
}
.nav-group a {
  display: block;
  padding: 6px 10px;
  border-radius: 7px;
  border-left: 2px solid transparent;
  color: var(--fg-soft);
  font-size: 14px;
  line-height: 1.4;
  transition: background 0.12s ease, color 0.12s ease;
}
.nav-group a:hover { background: #eef2f6; color: var(--fg); text-decoration: none; }
.nav-group a.active {
  background: var(--accent-soft);
  border-left-color: var(--accent);
  color: var(--accent-strong);
  font-weight: 600;
}
.sidebar-foot {
  margin-top: auto;
  padding: 16px 10px 0;
  border-top: 1px solid var(--line);
  display: flex;
  flex-wrap: wrap;
  gap: 6px 14px;
  font-size: 12.5px;
}
.sidebar-foot a { color: var(--muted); }
.sidebar-foot a:hover { color: var(--accent); }
.scrim { display: none; }

/* Content column */
.content { flex: 1; min-width: 0; display: flex; flex-direction: column; }
.topbar {
  position: sticky;
  top: 0;
  z-index: 20;
  display: flex;
  align-items: center;
  gap: 12px;
  height: 56px;
  padding: 0 40px;
  background: rgba(255, 255, 255, 0.88);
  backdrop-filter: saturate(180%) blur(8px);
  border-bottom: 1px solid var(--line);
}
.crumbs { display: flex; align-items: center; gap: 8px; font-size: 13.5px; color: var(--muted); min-width: 0; }
.crumbs a { color: var(--muted); }
.crumbs a:hover { color: var(--accent); text-decoration: none; }
.crumbs .sep { color: var(--line-strong); }
.crumbs .current { color: var(--fg); font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.topbar-right { margin-left: auto; display: flex; align-items: center; gap: 12px; font-size: 13px; }
.topbar-right .repo-link { color: var(--fg-soft); font-weight: 500; }
.topbar-right .repo-link:hover { color: var(--accent); text-decoration: none; }
.version {
  border: 1px solid var(--line);
  background: var(--bg-soft);
  color: var(--muted);
  padding: 2px 8px;
  border-radius: 999px;
  font-size: 12px;
  font-weight: 500;
}
.menu-btn {
  display: none;
  align-items: center;
  gap: 6px;
  border: 1px solid var(--line);
  background: var(--bg);
  color: var(--fg);
  font: 500 13px var(--sans);
  padding: 5px 10px;
  border-radius: 7px;
  cursor: pointer;
}
main {
  width: 100%;
  max-width: 960px;
  padding: 40px 56px 72px;
  flex: 1;
}
main h1 { font-size: 34px; line-height: 1.2; letter-spacing: -0.025em; margin: 0 0 18px; font-weight: 700; }
main h2 {
  font-size: 23px;
  line-height: 1.3;
  letter-spacing: -0.015em;
  margin: 44px 0 12px;
  padding-top: 8px;
  border-top: 1px solid var(--line);
  scroll-margin-top: 72px;
}
main h3 { font-size: 18px; line-height: 1.35; margin: 28px 0 8px; scroll-margin-top: 72px; }
main h1:first-child { margin-top: 0; }
main p, main li { max-width: 76ch; color: var(--fg-soft); }
main li { margin: 4px 0; }
main strong { color: var(--fg); font-weight: 600; }
main blockquote {
  margin: 0 0 24px;
  padding: 16px 20px;
  border: 1px solid #d1fae5;
  border-left: 4px solid var(--accent);
  border-radius: var(--radius);
  background: var(--accent-soft);
  color: #064e3b;
}
main blockquote p { margin: 6px 0; color: inherit; }
.page-home main > blockquote:first-of-type {
  padding: 22px 26px;
  font-size: 18px;
  line-height: 1.55;
  box-shadow: var(--shadow);
}
.page-home main > blockquote:first-of-type strong { color: #064e3b; }
.page-home main > h1 { font-size: 42px; letter-spacing: -0.03em; margin-bottom: 14px; }
main code {
  font: 0.85em/1.5 var(--mono);
  background: #eef2f6;
  border: 1px solid #e6ebf1;
  color: #0f172a;
  padding: 1px 5px;
  border-radius: 5px;
}
main pre {
  position: relative;
  background: var(--code-bg);
  color: var(--code-fg);
  border: 1px solid #1e293b;
  border-radius: var(--radius);
  padding: 16px 18px;
  margin: 16px 0 24px;
  overflow-x: auto;
  box-shadow: var(--shadow);
  font-size: 13.5px;
  line-height: 1.6;
}
main pre code {
  background: none;
  border: 0;
  padding: 0;
  color: inherit;
  font-size: inherit;
}
.copy-btn {
  position: absolute;
  top: 8px;
  right: 8px;
  border: 1px solid #334155;
  background: rgba(15, 23, 42, 0.9);
  color: #cbd5e1;
  font: 500 11.5px var(--sans);
  padding: 3px 8px;
  border-radius: 6px;
  cursor: pointer;
  opacity: 0;
  transition: opacity 0.12s ease;
}
main pre:hover .copy-btn, .copy-btn:focus-visible { opacity: 1; }
.copy-btn:hover { background: #1e293b; color: #fff; }
.table-wrap { overflow-x: auto; margin: 16px 0 26px; border: 1px solid var(--line); border-radius: var(--radius); box-shadow: 0 1px 2px rgba(15, 23, 42, 0.04); }
main table { border-collapse: collapse; width: 100%; font-size: 14px; line-height: 1.5; }
main th, main td { padding: 9px 14px; text-align: left; vertical-align: top; border-bottom: 1px solid var(--line); }
main th { background: var(--bg-soft); color: var(--fg); font-weight: 600; font-size: 12.5px; letter-spacing: 0.02em; white-space: nowrap; }
main tbody tr:last-child td { border-bottom: 0; }
main tbody tr:nth-child(even) td { background: #fbfcfd; }
main img { max-width: 100%; height: auto; }
main hr { border: 0; border-top: 1px solid var(--line); margin: 36px 0; }
.site-footer {
  margin-top: 56px;
  padding-top: 18px;
  border-top: 1px solid var(--line);
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: 8px 18px;
  color: var(--muted);
  font-size: 13px;
}
.site-footer a { color: var(--muted); }
.site-footer a:hover { color: var(--accent); }

@media (max-width: 960px) {
  .sidebar {
    position: fixed;
    inset: 0 auto 0 0;
    z-index: 40;
    width: 286px;
    transform: translateX(-102%);
    transition: transform 0.18s ease;
    box-shadow: 12px 0 32px rgba(15, 23, 42, 0.14);
  }
  body.nav-open .sidebar { transform: none; }
  body.nav-open .scrim {
    display: block;
    position: fixed;
    inset: 0;
    z-index: 30;
    background: rgba(15, 23, 42, 0.35);
  }
  .menu-btn { display: inline-flex; }
  .topbar { padding: 0 18px; height: 54px; }
  .topbar-right .repo-link { display: none; }
  main { padding: 28px 20px 56px; }
  main h1 { font-size: 30px; }
  .page-home main > h1 { font-size: 34px; }
  main h2 { margin-top: 34px; }
}
@media print {
  .sidebar, .topbar, .copy-btn, .site-footer { display: none; }
  main { padding: 0; max-width: none; }
  main pre { box-shadow: none; }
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


LOGO = (
    '<svg width="28" height="28" viewBox="0 0 28 28" fill="none" aria-hidden="true">'
    '<rect width="28" height="28" rx="7" fill="#047857"/>'
    '<path d="M8.5 20.5c0-6.2 3.9-11 11.5-12.2-1 4.2-2.2 6.8-4.4 8.8" '
    'stroke="#fff" stroke-width="2.1" stroke-linecap="round" stroke-linejoin="round"/>'
    '<circle cx="10" cy="19.5" r="1.7" fill="#fff"/>'
    "</svg>"
)
FAVICON = (
    "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 28 28'%3E"
    "%3Crect width='28' height='28' rx='7' fill='%23047857'/%3E"
    "%3Cpath d='M8.5 20.5c0-6.2 3.9-11 11.5-12.2-1 4.2-2.2 6.8-4.4 8.8' "
    "fill='none' stroke='white' stroke-width='2.1' stroke-linecap='round'/%3E"
    "%3Ccircle cx='10' cy='19.5' r='1.7' fill='white'/%3E%3C/svg%3E"
)
SCRIPT = """<script>
(function () {
  var body = document.body;
  var toggle = document.querySelector('[data-menu]');
  var scrim = document.querySelector('[data-close-nav]');
  function setNav(open) { body.classList.toggle('nav-open', open); }
  if (toggle) toggle.addEventListener('click', function () { setNav(!body.classList.contains('nav-open')); });
  if (scrim) scrim.addEventListener('click', function () { setNav(false); });
  document.addEventListener('keydown', function (e) { if (e.key === 'Escape') setNav(false); });
  document.querySelectorAll('.sidebar a').forEach(function (a) {
    a.addEventListener('click', function () { setNav(false); });
  });
  document.querySelectorAll('main pre').forEach(function (pre) {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'copy-btn';
    btn.textContent = 'Copy';
    btn.addEventListener('click', function () {
      var code = pre.querySelector('code');
      var text = code ? code.innerText : pre.innerText;
      if (!navigator.clipboard) { btn.textContent = 'Unavailable'; return; }
      navigator.clipboard.writeText(text).then(function () {
        btn.textContent = 'Copied';
        setTimeout(function () { btn.textContent = 'Copy'; }, 1400);
      }, function () { btn.textContent = 'Failed'; });
    });
    pre.appendChild(btn);
  });
})();
</script>"""


def site_version() -> str:
    try:
        text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        match = re.search(r'(?m)^version\s*=\s*"([^"]+)"', text)
        return match.group(1) if match else ""
    except OSError:
        return ""


def render_page(source_rel, out_rel, body_html, depth):
    title_match = re.search(r"<h1[^>]*>(.*?)</h1>", body_html, re.S)
    title = re.sub(r"<[^>]+>", "", title_match.group(1)).strip() if title_match else SITE_NAME
    title = html.unescape(title)
    page_title = title if out_rel == "index.html" else f"{title} - {SITE_NAME}"
    is_home = out_rel == "index.html"
    version = site_version()
    body_html = body_html.replace("<table>", '<div class="table-wrap"><table>')
    body_html = body_html.replace("</table>", "</table></div>")

    nav_parts = []
    active_group = ""
    for group in NAV_GROUPS:
        items = []
        for src, out, grp, label in PAGES:
            if grp != group:
                continue
            if out == out_rel:
                items.append(
                    f'<a href="{out}" class="active" aria-current="page">{html.escape(label)}</a>'
                )
                active_group = group
            else:
                items.append(f'<a href="{out}">{html.escape(label)}</a>')
        nav_parts.append(
            f'<div class="nav-group"><h2>{group}</h2>{"".join(items)}</div>'
        )
    sidebar = (
        '<aside class="sidebar" id="sidebar">'
        '<div class="sidebar-head">'
        f'<a class="brand" href="index.html">{LOGO}<span>{SITE_NAME}</span></a>'
        '<p class="tagline">Audit tests. Break the change.<br>Show the evidence.</p>'
        "</div>"
        f'<nav class="nav" aria-label="Documentation">{"".join(nav_parts)}</nav>'
        '<div class="sidebar-foot">'
        f'<a href="{REPO_URL}">GitHub</a>'
        '<a href="https://crates.io/crates/parrot-audit">crates.io</a>'
        '<a href="index.html#quick-start">Quick start</a>'
        "</div>"
        "</aside>"
    )
    crumb_current = "Overview" if is_home else title
    crumb_group = f"{active_group} / " if active_group and not is_home else ""
    topbar = (
        '<header class="topbar">'
        '<button class="menu-btn" type="button" data-menu aria-label="Open navigation">'
        '<svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">'
        '<path d="M2 4h12M2 8h12M2 12h12" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>'
        "</svg>Menu</button>"
        '<nav class="crumbs" aria-label="Breadcrumb">'
        '<a href="index.html">Docs</a><span class="sep">/</span>'
        f'<span class="current">{crumb_group}{html.escape(crumb_current)}</span>'
        "</nav>"
        '<div class="topbar-right">'
        f'<a class="repo-link" href="{REPO_URL}">ghassan-gaidi/parrot</a>'
        f'<span class="version">v{html.escape(version)}</span>'
        "</div>"
        "</header>"
    )
    footer = (
        '<footer class="site-footer">'
        '<span>Parrot docs &middot; MIT License &middot; '
        f'<a href="{REPO_URL}">source</a></span>'
        f'<a href="{REPO_URL}/edit/main/{source_rel}">Edit this page on GitHub</a>'
        "</footer>"
    )
    body_class = ' class="page-home"' if is_home else ""
    return (
        "<!doctype html>\n"
        '<html lang="en">\n<head>\n<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        f"<title>{html.escape(page_title)}</title>\n"
        '<meta name="description" content="Parrot documentation: test audit and diff-scoped mutation testing for TypeScript, Python, and Rust.">\n'
        '<meta name="theme-color" content="#047857">\n'
        f'<link rel="icon" href="{FAVICON}">\n'
        '<link rel="stylesheet" href="assets/style.css">\n'
        "</head>\n"
        f"<body{body_class}>\n"
        '<a class="skip" href="#content">Skip to content</a>\n'
        '<div class="scrim" data-close-nav></div>\n'
        '<div class="layout">\n'
        f"{sidebar}\n"
        '<div class="content">\n'
        f"{topbar}\n"
        f'<main id="content">\n{body_html}\n{footer}\n</main>\n'
        "</div>\n</div>\n"
        f"{SCRIPT}\n"
        "</body>\n</html>\n"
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
