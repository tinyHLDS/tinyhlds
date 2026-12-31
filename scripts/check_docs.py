#!/usr/bin/env python3
"""Checks the documentation: each link to a page, a heading or a file of the repository leads
somewhere, and each page is in SUMMARY.md.

Usage: scripts/check_docs.py
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
SRC = ROOT / "docs" / "src"
SITE = "https://tinyhlds.github.io/tinyhlds/"
FENCE = re.compile(r"^\s*(```|~~~)")
LINK = re.compile(r"\]\(<?([^)>\s]+)>?\)")


def prose(path):
    """The lines outside of code blocks."""
    fence = None
    for number, line in enumerate(path.read_text().split("\n"), 1):
        mark = FENCE.match(line)
        if mark and fence in (None, mark.group(1)):
            fence = None if fence else mark.group(1)
        elif not fence:
            yield number, line


def anchors(path):
    """The ids that the site and GitHub give to the headings, and those written by hand."""
    found = set()
    for _, line in prose(path):
        found.update(re.findall(r'id="([^"]+)"', line))
        heading = re.match(r"^#+ (.*?)(?: \{#([\w-]+)\})?$", line)
        if heading:
            text = re.sub(r"\[([^]]*)\]\([^)]*\)", r"\1", heading.group(1)).lower()
            slug = re.sub(r"[^\w\- ]", "", text.replace("`", "")).strip().replace(" ", "-")
            name, n = slug, 1
            while name in found:
                name, n = f"{slug}-{n}", n + 1
            found.add(heading.group(2) or name)
    return found


def main():
    problems, linked = [], set()
    pages = sorted(SRC.rglob("*.md"))
    known = {}
    for page in [*pages, *ROOT.glob("*.md")]:
        for number, line in prose(page):
            for link in LINK.findall(re.sub(r"`[^`]*`", "", line)):
                target, _, anchor = link.partition("#")
                if target.startswith(SITE):
                    name = target[len(SITE) :].strip("/")
                    file = SRC / f"{name or 'index'}.md"
                    if not file.exists():
                        file = SRC / name / "index.md"
                elif re.match(r"[a-z]+:", target):
                    continue
                else:
                    file = (page.parent / target).resolve() if target else page
                where = f"{page.relative_to(ROOT)}:{number}: {link}"
                if not file.exists():
                    problems.append(f"{where}: no such page")
                    continue
                if page.name == "SUMMARY.md":
                    linked.add(file)
                elif SRC in page.parents and SRC not in file.parents:
                    problems.append(f"{where}: not on the site")
                if anchor and file.suffix == ".md":
                    if anchor not in known.setdefault(file, anchors(file)):
                        problems.append(f"{where}: no such heading")
    for page in pages:
        if page not in linked and page.name != "SUMMARY.md":
            problems.append(f"{page.relative_to(ROOT)}: not in SUMMARY.md")
    print("\n".join(problems) or f"check_docs: {len(pages)} pages ok")
    return bool(problems)


if __name__ == "__main__":
    sys.exit(main())
