#!/usr/bin/env python3
"""Build the static documentation site from the repository's Markdown files.

Requires the `markdown` package (`pip install markdown`). Output goes to
`docs/site/`: HTML pages, one stylesheet, and inline SVG branding. The script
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
from urllib.parse import quote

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

# Final mark: feather, spine cutout, red eye. Geometry is verbatim from the
# supplied 512x512 logo, cropped to the feather for the small brand tile.
LOGO_PATH = (
    "M 171 329 L 192 287 C 191 268, 195 246, 203 227 L 202 251 "
    "C 211 215, 229 193, 257 177 L 251 200 "
    "C 268 171, 297 161, 322 146 C 337 137, 347 125, 353 114 "
    "C 356 146, 344 176, 326 189 C 312 198, 299 202, 292 203 "
    "C 305 204, 319 200, 331 193 C 318 231, 286 258, 240 264 "
    "L 257 264 C 242 276, 224 282, 204 285 "
    "C 194 289, 187 302, 181 317 Z"
)
LOGO_SPINE = "M 197 289 C 228 238, 272 194, 324 159"
MARK_SVG = (
    '<svg class="mark" viewBox="145 101 240 240" aria-hidden="true">'
    '<rect class="m-bg" x="145" y="101" width="240" height="240"/>'
    '<g transform="translate(2,0)">'
    f'<path class="m-ink" d="{LOGO_PATH}"/>'
    f'<path class="m-stroke" d="{LOGO_SPINE}" stroke-width="4.5" stroke-linecap="round"/>'
    '<circle class="m-bg" cx="229" cy="245" r="16"/>'
    '<circle class="m-red" cx="229" cy="245" r="11"/>'
    "</g></svg>"
)
FAVICON_SVG = (
    '<svg xmlns="http://www.w3.org/2000/svg" viewBox="145 101 240 240">'
    '<rect x="145" y="101" width="240" height="240" fill="#F5F4F0"/>'
    '<g transform="translate(2,0)">'
    f'<path fill="#1E1E1E" d="{LOGO_PATH}"/>'
    f'<path d="{LOGO_SPINE}" fill="none" stroke="#F5F4F0" stroke-width="4.5" stroke-linecap="round"/>'
    '<circle cx="229" cy="245" r="16" fill="#F5F4F0"/>'
    '<circle cx="229" cy="245" r="11" fill="#E63928"/>'
    "</g></svg>"
)
FAVICON = "data:image/svg+xml," + quote(FAVICON_SVG, safe="")

THEME_BUTTON = (
    '<button class="theme-btn" type="button" data-theme-toggle aria-label="Switch theme" title="Switch theme">'
    '<svg class="icon-moon" viewBox="0 0 16 16" aria-hidden="true">'
    '<path d="M12.8 9.7A5.4 5.4 0 0 1 6.3 3.2a5.4 5.4 0 1 0 6.5 6.5Z" fill="currentColor"/>'
    "</svg>"
    '<svg class="icon-sun" viewBox="0 0 16 16" aria-hidden="true">'
    '<circle cx="8" cy="8" r="3.1" fill="none" stroke="currentColor" stroke-width="1.4"/>'
    '<path d="M8 1.6v1.6M8 12.8v1.6M1.6 8h1.6M12.8 8h1.6'
    'M3.5 3.5l1.1 1.1M11.4 11.4l1.1 1.1M12.5 3.5l-1.1 1.1M4.6 11.4l-1.1 1.1" '
    'stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/>'
    "</svg>"
    "</button>"
)

HEAD_THEME_SCRIPT = (
    "<script>(function(){var t=null;try{t=localStorage.getItem('parrot-theme');}"
    "catch(e){}if(t!=='light'&&t!=='dark'){"
    "t=window.matchMedia&&window.matchMedia('(prefers-color-scheme: dark)').matches?'dark':'light';}"
    "document.documentElement.setAttribute('data-theme',t);})();</script>"
)

CSS = """:root {
  color-scheme: light;
  --paper: #F5F4F0;
  --panel: #FCFBF8;
  --panel-2: #ECE8DF;
  --row-alt: #F3F0E9;
  --fg: #1E1E1E;
  --fg-soft: #45433F;
  --muted: #67645D;
  --line: #D6D2C8;
  --line-strong: #BDB8AC;
  --red: #E63928;
  --red-text: #B92F22;
  --red-soft: #FCEBE7;
  --red-soft-fg: #5A231B;
  --cta-bg: #B92F22;
  --cta-fg: #FFFFFF;
  --shadow-block: #1E1E1E;
  --code-bg: #151514;
  --code-border: #2B2A27;
  --code-fg: #E8E4DA;
  --code-inline-bg: #EAE7DF;
  --code-inline-border: #D9D4C9;
  --sidebar-bg: #1E1E1E;
  --sidebar-fg: #F5F4F0;
  --sidebar-link: #C9C6BE;
  --sidebar-muted: #9A968D;
  --sidebar-rule: #34332F;
  --topbar-bg: rgba(245, 244, 240, 0.94);
  --logo-bg: #F5F4F0;
  --logo-ink: #1E1E1E;
  --sans: "Inter", "Helvetica Neue", Arial, sans-serif;
  --mono: "IBM Plex Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
}
[data-theme="dark"] {
  color-scheme: dark;
  --paper: #141311;
  --panel: #1B1916;
  --panel-2: #211E19;
  --row-alt: #181613;
  --fg: #F5F4F0;
  --fg-soft: #CFCBC0;
  --muted: #A29E94;
  --line: #2C2A26;
  --line-strong: #47433B;
  --red: #FF6B5B;
  --red-text: #FF8C7E;
  --red-soft: #241714;
  --red-soft-fg: #F0CFC5;
  --cta-bg: #FF6B5B;
  --cta-fg: #141311;
  --shadow-block: #000000;
  --code-bg: #0A0A09;
  --code-border: #2E2B26;
  --code-fg: #E8E4DA;
  --code-inline-bg: #24221E;
  --code-inline-border: #35322D;
  --sidebar-bg: #0B0B0B;
  --topbar-bg: rgba(20, 19, 17, 0.94);
  --logo-bg: #0B0B0B;
  --logo-ink: #F5F4F0;
}
* { box-sizing: border-box; }
html { scroll-behavior: smooth; -webkit-text-size-adjust: 100%; }
body {
  margin: 0;
  background: var(--paper);
  color: var(--fg);
  font: 15.5px/1.65 var(--sans);
  -webkit-font-smoothing: antialiased;
  text-rendering: optimizeLegibility;
}
::selection { background: var(--cta-bg); color: var(--cta-fg); }
a { color: var(--red-text); text-decoration: none; }
a:hover { text-decoration: underline; text-underline-offset: 3px; }
a:focus-visible, button:focus-visible { outline: 2px solid var(--red); outline-offset: 2px; }
.skip {
  position: absolute; left: -9999px; top: 8px; z-index: 100;
  background: var(--fg); color: var(--paper); padding: 8px 14px; border-radius: 2px;
}
.skip:focus { left: 8px; }

/* Brand */
.mark { display: block; flex: none; }
.mark .m-bg { fill: var(--logo-bg); }
.mark .m-ink { fill: var(--logo-ink); }
.mark .m-stroke { fill: none; stroke: var(--logo-bg); }
.mark .m-red { fill: #E63928; }
.brand { display: inline-flex; align-items: center; gap: 9px; color: var(--fg); text-decoration: none; }
.brand:hover { color: var(--fg); text-decoration: none; }
.brand .mark { width: 30px; height: 30px; }
.brand-word {
  display: inline-flex; align-items: flex-end; gap: 3px;
  font: 900 17px/1 var(--sans); letter-spacing: 0.065em;
}
.brand-sq { width: 4.5px; height: 4.5px; background: #E63928; margin-bottom: 1px; flex: none; }

/* Layout + sidebar */
.layout { display: flex; min-height: 100vh; }
.sidebar {
  --logo-bg: #0B0B0B;
  --logo-ink: #F5F4F0;
  width: 236px; flex: 0 0 236px;
  border-right: 1px solid var(--sidebar-rule);
  background: var(--sidebar-bg);
  color: var(--sidebar-fg);
  padding: 22px 14px 18px;
  position: sticky; top: 0; align-self: flex-start;
  min-height: 100vh; max-height: 100vh; overflow-y: auto;
  display: flex; flex-direction: column; gap: 20px;
}
.sidebar-head { padding: 0 8px; }
.sidebar .brand { color: var(--sidebar-fg); }
.sidebar .brand:hover { color: var(--sidebar-fg); }
.tagline { color: var(--sidebar-muted); font: 400 10.5px/1.55 var(--mono); margin: 10px 0 0; }
.nav { display: flex; flex-direction: column; gap: 17px; }
.nav-group h2 {
  font: 500 9.5px/1.2 var(--mono);
  letter-spacing: 0.12em; text-transform: uppercase;
  color: var(--sidebar-muted); margin: 0 0 6px; padding: 0 8px;
}
.nav-group a {
  display: block; padding: 5px 8px; border-left: 2px solid transparent;
  color: var(--sidebar-link); font-size: 13.5px; line-height: 1.4;
}
.nav-group a:hover { color: var(--sidebar-fg); background: rgba(255, 255, 255, 0.05); text-decoration: none; }
.nav-group a.active {
  background: rgba(255, 255, 255, 0.07); border-left-color: var(--red);
  color: #FCFBF8; font-weight: 600;
}
.sidebar-foot {
  margin-top: auto; padding: 14px 8px 0; border-top: 1px solid var(--sidebar-rule);
  display: flex; flex-wrap: wrap; gap: 6px 12px;
  font: 500 10.5px/1.4 var(--mono);
}
.sidebar-foot a { color: var(--sidebar-muted); }
.sidebar-foot a:hover { color: var(--sidebar-fg); text-decoration: none; }
.scrim { display: none; }
.content { flex: 1; min-width: 0; display: flex; flex-direction: column; }
.topbar {
  position: sticky; top: 0; z-index: 20;
  display: flex; align-items: center; gap: 12px;
  height: 50px; padding: 0 22px;
  background: var(--topbar-bg);
  backdrop-filter: saturate(160%) blur(8px);
  border-bottom: 1px solid var(--line);
}
.crumbs {
  display: flex; align-items: center; gap: 7px; min-width: 0;
  font: 500 11px/1.4 var(--mono); color: var(--muted);
}
.crumbs a { color: var(--muted); }
.crumbs a:hover { color: var(--red-text); text-decoration: none; }
.crumbs .sep { color: var(--line-strong); }
.crumbs .current { color: var(--fg); font-weight: 500; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.topbar-right { margin-left: auto; display: flex; align-items: center; gap: 10px; font: 500 11px/1 var(--mono); }
.repo-link { color: var(--fg-soft); white-space: nowrap; }
.repo-link:hover { color: var(--red-text); text-decoration: none; }
.version {
  border: 1px solid var(--line-strong); background: var(--panel); color: var(--muted);
  padding: 4px 7px; border-radius: 99px; font: 500 10.5px/1 var(--mono); white-space: nowrap;
}
.theme-btn {
  display: inline-flex; align-items: center; justify-content: center;
  width: 28px; height: 28px; padding: 0; flex: none;
  border: 1px solid var(--line-strong); border-radius: 3px;
  background: var(--panel); color: var(--fg-soft); cursor: pointer;
}
.theme-btn:hover { color: var(--fg); border-color: var(--fg-soft); }
.theme-btn svg { width: 15px; height: 15px; display: block; }
.theme-btn .icon-sun { display: none; }
[data-theme="dark"] .theme-btn .icon-sun { display: block; }
[data-theme="dark"] .theme-btn .icon-moon { display: none; }
.menu-btn {
  display: none; align-items: center; gap: 6px;
  border: 1px solid var(--line-strong); background: var(--panel); color: var(--fg);
  font: 500 11.5px var(--mono); padding: 6px 9px; border-radius: 3px; cursor: pointer;
}
.menu-btn:hover { border-color: var(--fg-soft); }

/* Docs content */
.docs-grid { display: grid; grid-template-columns: minmax(0, 860px) 196px; flex: 1; align-items: stretch; }
.docs-grid.no-toc { grid-template-columns: minmax(0, 860px); }
main {
  width: 100%; min-width: 0;
  padding: 36px 40px 72px 44px;
  counter-reset: sec;
  overflow-wrap: break-word;
}
main h1 {
  font-weight: 900; font-size: clamp(30px, 3.4vw, 40px); line-height: 1.04;
  letter-spacing: -0.035em; margin: 0 0 16px; color: var(--fg); text-wrap: balance;
}
main h2 {
  counter-increment: sec;
  font-weight: 700; font-size: 21px; line-height: 1.25; letter-spacing: -0.02em;
  margin: 34px 0 12px; padding-top: 11px;
  border-top: 1.5px solid var(--fg); color: var(--fg);
}
main h2::before {
  content: counter(sec, decimal-leading-zero);
  display: inline-block; margin-right: 9px; vertical-align: 0.16em;
  font: 500 11px/1 var(--mono); letter-spacing: 0.05em; color: var(--red-text);
}
main h3 {
  font-weight: 700; font-size: 17px; line-height: 1.35; letter-spacing: -0.01em;
  margin: 26px 0 8px; color: var(--fg);
}
main h1:first-child { margin-top: 0; }
main h2, main h3 { scroll-margin-top: 68px; }
main h1 + p { font-size: 17px; line-height: 1.6; max-width: 68ch; margin-bottom: 24px; }
main p, main li { max-width: 72ch; color: var(--fg-soft); }
main p { margin: 0 0 14px; }
main ul, main ol { margin: 0 0 16px; padding-left: 22px; }
main li { margin: 4px 0; }
main li::marker { color: var(--red-text); }
main ol li::marker { font-family: var(--mono); font-size: 0.88em; }
main strong { color: var(--fg); font-weight: 600; }
main a {
  color: var(--red-text); text-decoration: underline;
  text-decoration-thickness: 1px; text-decoration-color: var(--line-strong);
  text-underline-offset: 3px;
}
main a:hover { text-decoration-color: currentColor; }
main blockquote {
  margin: 0 0 22px; padding: 14px 18px;
  border-left: 3px solid var(--red); border-radius: 0 3px 3px 0;
  background: var(--red-soft); color: var(--red-soft-fg);
}
main blockquote p { margin: 6px 0; color: inherit; max-width: none; }
main blockquote strong { color: inherit; }
main code {
  font: 0.86em/1.5 var(--mono);
  background: var(--code-inline-bg); border: 1px solid var(--code-inline-border);
  color: var(--fg); padding: 1px 5px; border-radius: 3px;
}
main pre {
  position: relative; margin: 14px 0 22px; padding: 15px 17px;
  background: var(--code-bg); color: var(--code-fg);
  border: 1px solid var(--code-border); border-radius: 3px;
  overflow-x: auto; font-size: 13px; line-height: 1.62;
}
main pre code {
  background: none; border: 0; padding: 0; color: inherit;
  font-size: inherit; font-family: inherit;
}
.copy-btn {
  position: absolute; top: 8px; right: 8px;
  border: 1px solid #4A4843; background: #22211F; color: #C8C4BB;
  font: 500 10px/1 var(--mono); padding: 4px 7px; border-radius: 2px;
  cursor: pointer; opacity: 0; transition: opacity 0.12s ease;
}
main pre:hover .copy-btn, main pre:focus-within .copy-btn, .copy-btn:focus-visible { opacity: 1; }
.copy-btn:hover { color: #FFFFFF; border-color: #6A6760; }
@media (hover: none) { .copy-btn { opacity: 1; } }
.table-wrap {
  overflow-x: auto; margin: 14px 0 24px;
  border: 1px solid var(--line-strong); border-radius: 2px; background: var(--panel);
}
main table { border-collapse: collapse; width: 100%; font-size: 13px; line-height: 1.5; }
main th, main td { padding: 8px 12px; text-align: left; vertical-align: top; border-bottom: 1px solid var(--line); }
main th {
  font: 600 10px/1.4 var(--mono); letter-spacing: 0.06em; text-transform: uppercase;
  background: var(--panel-2); color: var(--fg-soft); white-space: nowrap;
  border-bottom-color: var(--line-strong);
}
main td { color: var(--fg-soft); }
main td:first-child { font-family: var(--mono); font-size: 12px; font-weight: 600; color: var(--red-text); }
main tbody tr:nth-child(even) td { background: var(--row-alt); }
main tbody tr:last-child td { border-bottom: 0; }
main img { max-width: 100%; height: auto; }
main hr { border: 0; border-top: 1px solid var(--line); margin: 32px 0; }
.site-footer {
  margin-top: 52px; padding-top: 16px; border-top: 1px solid var(--line);
  display: flex; flex-wrap: wrap; justify-content: space-between; gap: 8px 18px;
  font: 500 11px/1.5 var(--mono); color: var(--muted);
}
.site-footer a { color: var(--muted); text-decoration: none; }
.site-footer a:hover { color: var(--red-text); text-decoration: underline; text-underline-offset: 3px; }

/* On this page */
.toc { padding: 40px 22px 20px 0; min-width: 0; }
.toc-inner {
  position: sticky; top: 70px; max-height: calc(100vh - 94px); overflow-y: auto;
  border-left: 1px solid var(--line); padding-left: 12px;
}
.toc-title {
  font: 500 9.5px/1.2 var(--mono); letter-spacing: 0.12em; text-transform: uppercase;
  color: var(--muted); margin-bottom: 10px;
}
.toc a {
  display: block; padding: 5px 0 5px 12px; margin-left: -13px;
  border-left: 2px solid transparent; font-size: 12px; line-height: 1.4;
  color: var(--muted);
}
.toc a:hover { color: var(--fg); text-decoration: none; }
.toc a.active { color: var(--fg); border-left-color: var(--red); font-weight: 600; }
.toc a.sub { padding-left: 22px; font-size: 11.5px; }

/* Landing */
.landing-nav {
  position: sticky; top: 0; z-index: 20;
  background: var(--topbar-bg); backdrop-filter: saturate(160%) blur(8px);
  border-bottom: 1px solid var(--line);
}
.nav-wrap {
  max-width: 1120px; margin: 0 auto; padding: 0 clamp(18px, 4vw, 36px);
  height: 58px; display: flex; align-items: center; gap: 26px;
}
.landing-links { display: flex; align-items: center; gap: 20px; margin-left: 6px; font: 500 11px/1 var(--mono); }
.landing-links a { color: var(--muted); }
.landing-links a:hover { color: var(--fg); text-decoration: none; }
.landing-links a:first-child { color: var(--fg); text-decoration: underline; text-underline-offset: 3px; }
.landing-right { margin-left: auto; display: flex; align-items: center; gap: 10px; }
.btn-nav {
  display: inline-flex; align-items: center; white-space: nowrap;
  background: var(--fg); color: var(--paper); padding: 9px 12px;
  font: 600 10.5px/1 var(--mono); letter-spacing: 0.02em; border-radius: 2px;
}
.btn-nav:hover { color: var(--paper); text-decoration: underline; text-underline-offset: 2px; }
.landing-main { max-width: none; padding: 0; background: var(--paper); }
.landing-wrap { max-width: 1120px; margin: 0 auto; padding: 0 clamp(18px, 4vw, 36px); }
.hero {
  display: grid; grid-template-columns: minmax(0, 1.18fr) minmax(0, 0.82fr);
  gap: clamp(28px, 4vw, 52px); align-items: start;
  padding: clamp(28px, 4vw, 44px) 0 clamp(30px, 4vw, 42px);
}
.case-line {
  display: flex; justify-content: space-between; gap: 12px;
  border-bottom: 1.5px solid var(--fg); padding-bottom: 8px; margin-bottom: 22px;
  font: 500 10.5px/1.3 var(--mono); letter-spacing: 0.1em;
  text-transform: uppercase; color: var(--muted);
}
.hero h1 {
  font-weight: 900; font-size: clamp(34px, 4.4vw, 56px); line-height: 0.98;
  letter-spacing: -0.04em; margin: 0 0 18px; color: var(--fg); text-wrap: balance;
}
.hero h1 .strike { position: relative; color: var(--muted); white-space: nowrap; }
.hero h1 .strike::after {
  content: ""; position: absolute; left: -3%; right: -3%; top: 53%;
  height: 0.11em; background: var(--red); transform: rotate(-2.4deg);
}
.hero .lead { font-size: 15.5px; line-height: 1.62; max-width: 46ch; margin: 0 0 22px; }
.hero-actions { display: flex; flex-wrap: wrap; align-items: center; gap: 16px; margin-bottom: 18px; }
.btn-primary {
  display: inline-flex; align-items: center;
  background: var(--cta-bg); color: var(--cta-fg); padding: 11px 16px;
  font: 600 12px/1 var(--mono); border-radius: 2px;
  box-shadow: 3px 3px 0 var(--shadow-block); text-decoration: none;
}
.btn-primary:hover { color: var(--cta-fg); text-decoration: none; }
.hero-actions .text-link {
  font: 500 12px/1 var(--mono); color: var(--fg);
  text-decoration: underline; text-decoration-thickness: 1px; text-underline-offset: 4px;
}
.hero-actions .text-link:hover { color: var(--red-text); }
.cmd {
  display: inline-block; padding: 9px 11px; border-radius: 2px;
  background: var(--panel-2); border: 1px solid var(--line); color: var(--fg-soft);
  font: 500 11.5px/1.5 var(--mono);
}
.cmd .prompt { color: var(--red-text); margin-right: 5px; }
.hero-side { display: flex; flex-direction: column; gap: 14px; min-width: 0; }
.exhibit {
  position: relative; background: var(--panel); border: 1.5px solid var(--fg);
  padding: 14px 14px 18px; margin-right: 7px;
  box-shadow: 7px 7px 0 var(--shadow-block);
}
.exhibit-top {
  display: flex; justify-content: space-between; gap: 8px;
  padding-bottom: 8px; border-bottom: 1px solid var(--fg);
  font: 600 10px/1.3 var(--mono); letter-spacing: 0.07em; text-transform: uppercase;
}
.exhibit-top span:last-child { color: var(--red-text); }
.mutant { margin: 16px 0 11px; font: 600 13px/1.55 var(--mono); color: var(--fg); }
.mutant .old { display: block; color: var(--red-text); text-decoration: line-through; }
.mutant .new {
  display: block; width: max-content; max-width: 100%;
  margin-left: -6px; padding: 2px 6px; background: var(--red-soft);
}
.exhibit-meta { margin: 0; font: 400 10.5px/1.65 var(--mono); color: var(--muted); }
.verdict {
  margin-top: 14px; padding-top: 9px; border-top: 1px dashed var(--line-strong);
  font: 600 10px/1.3 var(--mono); letter-spacing: 0.05em; text-transform: uppercase;
  color: var(--red-text);
}
.stamp {
  position: absolute; right: -10px; bottom: -14px; padding: 5px 8px;
  border: 2px solid var(--red); background: var(--panel); color: var(--red-text);
  font: 600 10px/1 var(--mono); letter-spacing: 0.09em; text-transform: uppercase;
  transform: rotate(-8deg);
}
.hero-meta { font: 500 10.5px/1.4 var(--mono); color: var(--muted); letter-spacing: 0.03em; padding-left: 2px; }
.ticker {
  border-top: 1.5px solid var(--fg); border-bottom: 1px solid var(--line);
  background: var(--panel-2); color: var(--fg);
  font: 500 10px/1.3 var(--mono); letter-spacing: 0.11em; text-transform: uppercase;
}
.ticker-inner {
  max-width: 1120px; margin: 0 auto; padding: 10px clamp(18px, 4vw, 36px);
  display: flex; justify-content: space-between; flex-wrap: wrap; gap: 8px 18px;
}
.prose { max-width: 780px; padding: 34px 0 8px; }
.prose > :first-child { margin-top: 0; }

@media (max-width: 1180px) {
  .docs-grid { grid-template-columns: minmax(0, 1fr); }
  .toc { display: none; }
}
@media (max-width: 960px) {
  .sidebar {
    position: fixed; inset: 0 auto 0 0; z-index: 40;
    width: 280px; flex-basis: 280px; max-height: none;
    transform: translateX(-102%); transition: transform 0.18s ease;
    box-shadow: 12px 0 32px rgba(0, 0, 0, 0.3);
  }
  body.nav-open .sidebar { transform: none; }
  body.nav-open .scrim { display: block; position: fixed; inset: 0; z-index: 30; background: rgba(0, 0, 0, 0.45); }
  .menu-btn { display: inline-flex; }
  .topbar { padding: 0 14px; }
  main { padding: 28px 20px 56px; }
  .nav-wrap { height: 54px; gap: 14px; }
  .landing-links { display: none; }
  .hero { grid-template-columns: minmax(0, 1fr); }
  .hero-side { max-width: 540px; }
  .hero h1 { font-size: clamp(32px, 7vw, 46px); }
  .prose { padding-top: 28px; }
}
@media (max-width: 620px) {
  .topbar .repo-link { display: none; }
  .topbar { gap: 8px; }
  .crumbs { font-size: 10.5px; }
  .hero-side { max-width: none; }
  .case-line { font-size: 9.5px; letter-spacing: 0.08em; }
  .ticker { font-size: 9px; letter-spacing: 0.08em; }
  .ticker-inner { gap: 6px 12px; }
  main h2 { font-size: 19px; }
  .nav-wrap .brand-word { font-size: 15px; }
}
@media print {
  .sidebar, .topbar, .landing-nav, .toc, .copy-btn, .site-footer, .ticker { display: none; }
  body { background: #FFFFFF; color: #000000; }
  .layout, .docs-grid { display: block; }
  .hero { grid-template-columns: 1fr; }
  main { padding: 0; max-width: none; }
  .landing-main { padding: 0; }
}
@media (prefers-reduced-motion: reduce) {
  html { scroll-behavior: auto; }
  *, *::before, *::after { transition-duration: 0.01ms !important; animation-duration: 0.01ms !important; }
}
"""

SCRIPT = """<script>
(function () {
  var root = document.documentElement;
  var body = document.body;
  var toggle = document.querySelector('[data-menu]');
  var scrim = document.querySelector('[data-close-nav]');
  function setNav(open) {
    body.classList.toggle('nav-open', open);
    if (toggle) toggle.setAttribute('aria-expanded', open ? 'true' : 'false');
  }
  if (toggle) toggle.addEventListener('click', function () { setNav(!body.classList.contains('nav-open')); });
  if (scrim) scrim.addEventListener('click', function () { setNav(false); });
  document.addEventListener('keydown', function (e) { if (e.key === 'Escape') setNav(false); });
  document.querySelectorAll('.sidebar a').forEach(function (a) {
    a.addEventListener('click', function () { setNav(false); });
  });

  var themeBtn = document.querySelector('[data-theme-toggle]');
  function labelTheme(theme) {
    if (!themeBtn) return;
    var dark = theme === 'dark';
    var label = dark ? 'Switch to light theme' : 'Switch to dark theme';
    themeBtn.setAttribute('aria-label', label);
    themeBtn.setAttribute('title', label);
  }
  if (themeBtn) {
    var theme = root.getAttribute('data-theme') || 'light';
    labelTheme(theme);
    themeBtn.addEventListener('click', function () {
      theme = root.getAttribute('data-theme') === 'dark' ? 'light' : 'dark';
      root.setAttribute('data-theme', theme);
      try { localStorage.setItem('parrot-theme', theme); } catch (e) {}
      labelTheme(theme);
    });
  }

  document.querySelectorAll('main pre').forEach(function (pre) {
    var btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'copy-btn';
    btn.textContent = 'Copy';
    btn.setAttribute('aria-label', 'Copy code');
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

  var tocLinks = document.querySelectorAll('.toc a');
  if (tocLinks.length) {
    var byId = {};
    var headings = [];
    tocLinks.forEach(function (a) {
      var id = a.getAttribute('href').slice(1);
      var el = document.getElementById(id);
      if (el) { byId[id] = a; headings.push(el); }
    });
    var currentLink = null;
    function updateToc() {
      var active = headings[0];
      if (window.scrollY > 0 && window.innerHeight + window.scrollY >= document.documentElement.scrollHeight - 2) {
        active = headings[headings.length - 1];
      } else {
        for (var i = 0; i < headings.length; i++) {
          if (headings[i].getBoundingClientRect().top <= 96) active = headings[i];
          else break;
        }
      }
      var link = active ? byId[active.id] : null;
      if (link === currentLink) return;
      if (currentLink) currentLink.classList.remove('active');
      if (link) {
        link.classList.add('active');
        var box = link.closest('.toc-inner');
        if (box) {
          var b = link.getBoundingClientRect();
          var c = box.getBoundingClientRect();
          if (b.top < c.top) box.scrollTop -= (c.top - b.top) + 8;
          else if (b.bottom > c.bottom) box.scrollTop += (b.bottom - c.bottom) + 8;
        }
      }
      currentLink = link;
    }
    if (headings.length) {
      window.addEventListener('scroll', updateToc, { passive: true });
      window.addEventListener('resize', updateToc);
      updateToc();
    }
  }
})();
</script>"""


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


def site_version() -> str:
    try:
        text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
        match = re.search(r'(?m)^version\s*=\s*"([^"]+)"', text)
        return match.group(1) if match else ""
    except OSError:
        return ""


def brand_html():
    return (
        f'<a class="brand" href="index.html">{MARK_SVG}'
        '<span class="brand-word">PARROT'
        '<span class="brand-sq" aria-hidden="true"></span></span></a>'
    )


def landing_header():
    return (
        '<header class="landing-nav"><div class="nav-wrap">'
        + brand_html()
        + '<nav class="landing-links" aria-label="Primary">'
        '<a href="#what-it-does">What it does</a>'
        '<a href="rules.html">Rules</a>'
        '<a href="evaluation.html">Evidence</a>'
        '<a href="cli.html">CLI</a>'
        "</nav>"
        '<div class="landing-right">'
        + THEME_BUTTON
        + '<a class="btn-nav" href="#install">Install</a>'
        "</div></div></header>"
    )


def home_hero():
    return (
        '<div class="landing-wrap"><section class="hero">'
        '<div class="hero-main">'
        '<div class="case-line"><span>Case file / diff audit</span>'
        f"<span>No. {html.escape(site_version())}</span></div>"
        '<h1>Your tests <span class="strike">passed</span>. Did they actually test anything?</h1>'
        '<p class="lead">Parrot audits the tests in your Git diff and mutation-tests '
        "the changed code to show what your suite does not protect.</p>"
        '<div class="hero-actions">'
        '<a class="btn-primary" href="#install">Install the CLI</a>'
        '<a class="text-link" href="evaluation.html">Read the evidence</a>'
        "</div>"
        '<code class="cmd"><span class="prompt">$</span> cargo install --locked parrot-audit</code>'
        "</div>"
        '<div class="hero-side">'
        '<div class="exhibit">'
        '<div class="exhibit-top"><span>Exhibit 01</span><span>Surviving mutant</span></div>'
        '<div class="mutant"><span class="old">return price * discount;</span>'
        '<span class="new">return price / discount;</span></div>'
        '<p class="exhibit-meta">src/pricing.ts:22 &middot; applyDiscount()<br>'
        "tests/pricing.test.ts &middot; keeps the discount bounded</p>"
        '<div class="verdict">Suite still passed</div>'
        '<div class="stamp">Survived</div>'
        "</div>"
        '<div class="hero-meta">3 languages / 0 config / local-first</div>'
        "</div>"
        "</section></div>"
        '<div class="ticker"><div class="ticker-inner"><span>Audit the diff</span>'
        "<span>Break the change</span><span>Show the evidence</span></div></div>"
    )


def build_toc(tokens):
    links = []

    def walk(nodes):
        for node in nodes:
            level = node.get("level", 0)
            if level in (2, 3):
                name = html.escape(html.unescape(re.sub(r"<[^>]+>", "", node["name"])))
                cls = ' class="sub"' if level == 3 else ""
                links.append(f'<a href="#{node["id"]}"{cls}>{name}</a>')
            if level < 3:
                walk(node.get("children", []))

    walk(tokens or [])
    if not links:
        return ""
    return (
        '<aside class="toc" aria-label="On this page"><div class="toc-inner">'
        '<div class="toc-title">On this page</div>'
        + "".join(links)
        + "</div></aside>"
    )


def render_page(source_rel, out_rel, body_html, toc_tokens=None, is_home=False):
    version = site_version()
    title = ""
    if is_home:
        page_title = "Parrot — test audit and mutation testing"
    else:
        title_match = re.search(r"<h1[^>]*>(.*?)</h1>", body_html, re.S)
        title = re.sub(r"<[^>]+>", "", title_match.group(1)).strip() if title_match else SITE_NAME
        title = html.unescape(title)
        page_title = f"{title} - {SITE_NAME}"
    body_html = body_html.replace("<table>", '<div class="table-wrap"><table>')
    body_html = body_html.replace("</table>", "</table></div>")

    footer = (
        '<footer class="site-footer">'
        '<span>Parrot docs &middot; MIT License &middot; '
        f'<a href="{REPO_URL}">source</a></span>'
        f'<a href="{REPO_URL}/edit/main/{source_rel}">Edit this page on GitHub</a>'
        "</footer>"
    )
    head = (
        '<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        f"<title>{html.escape(page_title)}</title>\n"
        '<meta name="description" content="Parrot audits the tests in your Git diff and '
        'mutation-tests the changed code to show what your suite does not protect.">\n'
        '<meta name="theme-color" content="#F5F4F0" media="(prefers-color-scheme: light)">\n'
        '<meta name="theme-color" content="#0B0B0B" media="(prefers-color-scheme: dark)">\n'
        f'<link rel="icon" href="{FAVICON}">\n'
        f"{HEAD_THEME_SCRIPT}\n"
        '<link rel="preconnect" href="https://fonts.googleapis.com">\n'
        '<link rel="preconnect" href="https://fonts.gstatic.com" crossorigin>\n'
        '<link href="https://fonts.googleapis.com/css2?family=IBM+Plex+Mono:wght@400;500;600'
        '&amp;family=Inter:wght@400;500;600;700;900&amp;display=swap" rel="stylesheet">\n'
        '<link rel="stylesheet" href="assets/style.css">\n'
    )

    if is_home:
        body_tag = '<body class="page-home">\n'
        page_body = (
            '<a class="skip" href="#content">Skip to content</a>\n'
            + landing_header()
            + f'\n<main id="content" class="landing-main">\n{body_html}\n'
            + f'<div class="landing-wrap">{footer}</div>\n</main>\n'
        )
    else:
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
            nav_parts.append(f'<div class="nav-group"><h2>{group}</h2>{"".join(items)}</div>')
        sidebar = (
            '<aside class="sidebar" id="sidebar">'
            '<div class="sidebar-head">'
            + brand_html()
            + '<p class="tagline">Audit tests. Break the change.<br>Show the evidence.</p>'
            "</div>"
            f'<nav class="nav" aria-label="Documentation">{"".join(nav_parts)}</nav>'
            '<div class="sidebar-foot">'
            f'<a href="{REPO_URL}">GitHub</a>'
            '<a href="https://crates.io/crates/parrot-audit">crates.io</a>'
            '<a href="index.html#quick-start">Quick start</a>'
            "</div></aside>"
        )
        crumb_group = f"{active_group} / " if active_group else ""
        topbar = (
            '<header class="topbar">'
            '<button class="menu-btn" type="button" data-menu aria-label="Open navigation" aria-expanded="false">'
            '<svg width="15" height="15" viewBox="0 0 16 16" aria-hidden="true">'
            '<path d="M2 4h12M2 8h12M2 12h12" stroke="currentColor" stroke-width="1.6" stroke-linecap="round"/>'
            "</svg>Menu</button>"
            '<nav class="crumbs" aria-label="Breadcrumb">'
            '<a href="index.html">Docs</a><span class="sep">/</span>'
            f'<span class="current">{crumb_group}{html.escape(title)}</span>'
            "</nav>"
            '<div class="topbar-right">'
            f'<a class="repo-link" href="{REPO_URL}">ghassan-gaidi/parrot</a>'
            f'<span class="version">v{html.escape(version)}</span>'
            + THEME_BUTTON
            + "</div></header>"
        )
        toc = build_toc(toc_tokens)
        grid_class = "docs-grid" if toc else "docs-grid no-toc"
        body_tag = "<body>\n"
        page_body = (
            '<a class="skip" href="#content">Skip to content</a>\n'
            '<div class="scrim" data-close-nav></div>\n'
            '<div class="layout">\n'
            f"{sidebar}\n"
            '<div class="content">\n'
            f"{topbar}\n"
            f'<div class="{grid_class}">\n'
            f'<main id="content">\n{body_html}\n{footer}\n</main>\n'
            f"{toc}\n"
            "</div>\n</div>\n</div>\n"
        )

    return (
        "<!doctype html>\n"
        '<html lang="en">\n<head>\n'
        + head
        + "</head>\n"
        + body_tag
        + page_body
        + SCRIPT
        + "\n</body>\n</html>\n"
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
        if out == "index.html":
            marker = "\nParrot is a local-first"
            if marker in text:
                text = text[text.index(marker) + 1:]
            rewritten = rewrite_links(text, src, 0)
            md.reset()
            prose = md.convert(rewritten)
            body = (
                home_hero()
                + '\n<div class="landing-wrap"><div class="prose">\n'
                + prose
                + "\n</div></div>"
            )
            files[out] = render_page(src, out, body, [], is_home=True)
        else:
            rewritten = rewrite_links(text, src, 0)
            md.reset()
            body = md.convert(rewritten)
            files[out] = render_page(src, out, body, md.toc_tokens, is_home=False)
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
