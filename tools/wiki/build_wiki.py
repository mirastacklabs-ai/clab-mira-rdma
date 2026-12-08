#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Generate GitHub wiki pages from docs/ (plan D84).

Input: the public nav of mkdocs.yml plus docs/ (pages outside the nav are not published).
Output: a flat directory of wiki pages, _Sidebar.md, _Footer.md and images/.
Python 3 standard library only. Any unresolved include, broken internal link or anchor, or missing image fails
the run (exit 1): this is the wiki's own check, next to `mkdocs build --strict`.

Usage: build_wiki.py [--root .] [--out wiki] [--ref REF] [--commit SHA]
"""
import argparse
import os
import posixpath
import re
import shutil
import sys

REPO = "mirastacklabs-ai/clab-mira-rdma"
BLOB = "https://github.com/%s/blob/main/" % REPO
TREE = "https://github.com/%s/tree/main/" % REPO
# Images live in the wiki repo under images/. Absolute URLs: the wiki rewrites a relative <img src> but not a
# <source srcset> (the dark-mode diagram 404ed).
WIKI_RAW = "https://raw.githubusercontent.com/wiki/%s/" % REPO
IMAGE_EXT = (".svg", ".png", ".jpg", ".jpeg", ".gif", ".webp")

# Top-level nav section title -> prefix of its children's wiki page names.
SECTION_PREFIX = {"Install": "Install-", "Labs": "Lab-", "GUI": "GUI-", "Reference": "Ref-"}

ALERTS = {
    "note": "NOTE", "info": "NOTE", "abstract": "NOTE", "example": "NOTE", "quote": "NOTE", "question": "NOTE",
    "todo": "NOTE", "tip": "TIP", "hint": "TIP", "success": "TIP", "important": "IMPORTANT",
    "warning": "WARNING", "caution": "CAUTION", "danger": "CAUTION", "failure": "CAUTION", "bug": "CAUTION",
}


class BuildError(Exception):
    pass


# ---------------------------------------------------------------- nav

def _unquote(s):
    s = s.strip()
    if len(s) >= 2 and s[0] == s[-1] and s[0] in "\"'":
        return s[1:-1]
    return s


def parse_nav(text):
    """Parse the `nav:` block of mkdocs.yml into [(title|None, path|[children])]."""
    lines = text.splitlines()
    try:
        start = next(i for i, l in enumerate(lines) if l.rstrip() == "nav:")
    except StopIteration:
        raise BuildError("mkdocs.yml has no nav:")
    block = []
    for l in lines[start + 1:]:
        if l.strip() == "" or l.lstrip().startswith("#"):
            continue
        if not l.startswith(" "):
            break
        block.append(l)
    if not block:
        raise BuildError("mkdocs.yml nav is empty")

    def parse(idx, indent):
        items = []
        while idx < len(block):
            l = block[idx]
            ind = len(l) - len(l.lstrip())
            if ind < indent:
                break
            if ind > indent or not l.lstrip().startswith("- "):
                raise BuildError("unsupported nav line: %r" % l)
            body = l.lstrip()[2:].rstrip()
            idx += 1
            m = re.match(r'^("[^"]*"|\'[^\']*\'|[^:]+?):\s*(.*)$', body)
            if m:
                title, rest = _unquote(m.group(1)), m.group(2).strip()
                if rest:
                    items.append((title, _unquote(rest)))
                else:
                    child_indent = len(block[idx]) - len(block[idx].lstrip())
                    children, idx = parse(idx, child_indent)
                    items.append((title, children))
            else:
                items.append((None, _unquote(body)))
        return items, idx

    items, _ = parse(0, len(block[0]) - len(block[0].lstrip()))
    return items


def strip_front_matter(md):
    return re.sub(r"\A---\n.*?\n---\n", "", md, count=1, flags=re.S)


def page_title(md):
    """Front matter `title`, else the first H1 (what mkdocs uses for an untitled nav entry)."""
    m = re.match(r"^---\n(.*?)\n---\n", md, re.S)
    if m:
        t = re.search(r"^title:\s*(.+)$", m.group(1), re.M)
        if t:
            return _unquote(t.group(1))
    for line in strip_front_matter(md).splitlines():
        if line.startswith("# "):
            return line[2:].strip()
    return None


def wiki_name(title, prefix=""):
    return prefix + re.sub(r"[^A-Za-z0-9]+", "-", title).strip("-")


def build_pages(nav, read_title):
    """Flatten the nav. Returns (pages, tree): pages = [(docpath, name, title)], tree = sidebar structure
    [(title, name, children|None)]."""
    pages = []
    names = {}

    def add(path, name, title):
        if path.startswith("/") or ".." in path.split("/"):
            raise BuildError("bad nav path %s" % path)
        low = name.lower()
        if low in names:
            raise BuildError("wiki page name collision: %s (%s and %s)" % (name, names[low], path))
        names[low] = path
        pages.append((path, name, title))

    def walk(items, section, prefix):
        out = []
        for title, val in items:
            if isinstance(val, list):
                if section is None:
                    sub_prefix = SECTION_PREFIX.get(title, wiki_name(title) + "-")
                    out.append((title, None, walk(val, title, sub_prefix)))
                else:
                    out.append((title, None, walk(val, section, prefix)))
            elif val == "index.md" and section is None:
                add(val, "Home", title or "Home")
                out.append((title or "Home", "Home", None))
            elif title is None and section is not None and val.endswith("/index.md"):
                # A section's index page is named after the section itself.
                add(val, wiki_name(section), section)
                out.append((section, wiki_name(section), None))
            else:
                t = title or read_title(val) or val
                name = wiki_name(t, prefix)
                add(val, name, t)
                out.append((t, name, None))
        return out

    tree = walk(nav, None, "")
    return pages, tree


# ---------------------------------------------------------------- text conversion

FENCE = re.compile(r"^\s*(```+|~~~+)")


def lines_with_code_flag(lines):
    """Yield (index, line, in_fenced_code)."""
    fence = None
    for i, l in enumerate(lines):
        m = FENCE.match(l)
        if fence:
            yield i, l, True
            if m and m.group(1)[0] == fence[0] and len(m.group(1)) >= len(fence) and l.strip() == m.group(1):
                fence = None
        elif m:
            fence = m.group(1)
            yield i, l, True
        else:
            yield i, l, False


SNIPPET = re.compile(r'^(\s*)-{2,}8<-{2,}\s+"([^"]+)"\s*$')


def resolve_snippets(md, root, depth=0):
    """pymdownx.snippets, base_path `.`: a line `--8<-- "path"` is replaced by the file's content."""
    if depth > 5:
        raise BuildError("snippet includes nested too deep")
    root = os.path.abspath(root)
    out = []
    for _, l, code in lines_with_code_flag(md.splitlines()):
        m = None if code else SNIPPET.match(l)
        if not code and "8<--" in l and not m:
            raise BuildError("unsupported snippet syntax: %r" % l)
        if not m:
            out.append(l)
            continue
        path = os.path.abspath(os.path.join(root, m.group(2)))
        if not path.startswith(root + os.sep):
            raise BuildError("include escapes the repo: %s" % m.group(2))
        if not os.path.isfile(path):
            raise BuildError("unresolved include: %s" % m.group(2))
        with open(path, encoding="utf-8") as f:
            inc = resolve_snippets(f.read(), root, depth + 1).rstrip("\n")
        out.extend((m.group(1) + x) if x else x for x in inc.splitlines())
    return "\n".join(out) + "\n"


ADMON = re.compile(r"^(\s*)(?:!!!|\?\?\?\+?)\s+([\w-]+)(?:\s+\"([^\"]*)\")?\s*$")


def convert_admonitions(md):
    """`!!! type "Title"` (or `???`) with an indented body -> GitHub alert blockquote."""
    lines = md.splitlines()
    flags = {i: c for i, _, c in lines_with_code_flag(lines)}
    out = []
    i = 0
    while i < len(lines):
        m = None if flags[i] else ADMON.match(lines[i])
        if not m:
            out.append(lines[i])
            i += 1
            continue
        indent, kind, title = m.group(1), m.group(2).lower(), m.group(3)
        alert = ALERTS.get(kind)
        if alert is None:
            raise BuildError("unknown admonition type %r" % kind)
        i += 1
        body = []
        while i < len(lines):
            if lines[i].strip() == "":
                body.append("")
            elif lines[i].startswith(indent + "    "):
                body.append(lines[i][len(indent) + 4:])
            else:
                break
            i += 1
        while body and body[-1] == "":
            body.pop()
        out.append(indent + "> [!%s]" % alert)
        # A custom title (or a type that has no alert of its own, e.g. `example`) becomes a bold first line.
        label = title.strip() if title is not None else (kind.capitalize() if alert.lower() != kind else "")
        if label and label.lower() != alert.lower():
            out.append(indent + "> **%s**" % label)
            out.append(indent + ">")
        for b in body:
            out.append(indent + "> " + b if b else indent + ">")
        if i < len(lines) and lines[i].strip() != "":
            out.append("")
    return "\n".join(out) + "\n"


def check_unsupported(md, where):
    """Fail on mkdocs-only syntax this generator does not convert, rather than publish it as literal text."""
    for _, l, code in lines_with_code_flag(md.splitlines()):
        if code:
            continue
        if re.match(r'^\s*=== "', l):
            raise BuildError("%s: content tabs are not supported: %r" % (where, l))
        if re.match(r"^\s*(!!!|\?\?\?)", l):
            raise BuildError("%s: admonition left unconverted: %r" % (where, l))
        if re.search(r"\{:[^}]*\}\s*$|\{\s*[#.][\w-]+[^}]*\}\s*$", l) and not l.lstrip().startswith("|"):
            raise BuildError("%s: attr_list syntax is not supported: %r" % (where, l))


# ---------------------------------------------------------------- anchors

def github_slug(text):
    t = re.sub(r"!?\[([^\]]*)\]\([^)]*\)", r"\1", text)
    t = re.sub(r"<[^>]+>", "", t)
    t = t.replace("`", "").replace("*", "").strip().lower()
    t = re.sub(r"[^\w\- ]", "", t)
    return t.replace(" ", "-")


def anchors_of(md):
    """Heading anchors as GitHub renders them (duplicates get -1, -2), plus explicit <a id/name>."""
    seen = {}
    res = set()
    for _, l, code in lines_with_code_flag(md.splitlines()):
        if code:
            continue
        m = re.match(r"^#{1,6}\s+(.*?)\s*#*\s*$", l)
        if m:
            s = github_slug(m.group(1))
            n = seen.get(s, 0)
            seen[s] = n + 1
            res.add(s if n == 0 else "%s-%d" % (s, n))
        for a in re.finditer(r'<a\s+[^>]*?(?:id|name)="([^"]+)"', l):
            res.add(a.group(1))
    return res


# ---------------------------------------------------------------- links

LINK_MD = re.compile(r"(!?\[[^\]]*\]\()([^)\s]+)((?:\s+\"[^\"]*\")?\))")
LINK_HTML = re.compile(r'\b(href|src)="([^"]*)"')
SRCSET = re.compile(r'\bsrcset="([^"]*)"')


def read(path):
    with open(path, encoding="utf-8") as f:
        return f.read()


class Rewriter:
    def __init__(self, root, pages, anchors):
        self.root = os.path.abspath(root)
        self.docs = os.path.join(self.root, "docs")
        self.names = {p: n for p, n, _ in pages}
        self.anchors = anchors    # docpath -> set(anchors)
        self.image_src = {}       # output basename -> source path
        self.errors = []

    def err(self, page, msg):
        self.errors.append("docs/%s: %s" % (page, msg))

    def target(self, page, url):
        if re.match(r"^[a-zA-Z][a-zA-Z0-9+.-]*:", url) or url.startswith("//"):
            return url
        if url.startswith("#"):
            if url[1:] and url[1:] not in self.anchors[page]:
                self.err(page, "broken anchor %s" % url)
            return url
        path, _, frag = url.partition("#")
        rel = posixpath.normpath(posixpath.join(posixpath.dirname(page), path))
        full = os.path.normpath(os.path.join(self.docs, rel))
        if not full.startswith(self.root + os.sep):
            self.err(page, "link escapes the repo: %s" % url)
            return url
        if rel in self.names:
            if frag and frag not in self.anchors[rel]:
                self.err(page, "broken anchor %s" % url)
            return self.names[rel] + ("#" + frag if frag else "")
        if path.lower().endswith(IMAGE_EXT):
            if not os.path.isfile(full):
                self.err(page, "missing image %s" % url)
                return url
            b = os.path.basename(full)
            if self.image_src.get(b, full) != full:
                self.err(page, "two different images are both named %s" % b)
            self.image_src[b] = full
            return WIKI_RAW + "images/" + b
        if not os.path.exists(full):
            self.err(page, "broken link %s" % url)
            return url
        repo_rel = os.path.relpath(full, self.root).replace(os.sep, "/")
        if frag and full.endswith(".md") and frag not in anchors_of(read(full)):
            self.err(page, "broken anchor %s" % url)
        return (TREE if os.path.isdir(full) else BLOB) + repo_rel + ("#" + frag if frag else "")

    def rewrite_line(self, page, line):
        spans = []  # inline code spans are swapped out so they stay untouched (link text may contain them)

        def stash(m):
            spans.append(m.group(0))
            return "\x00%d\x00" % (len(spans) - 1)

        s = re.sub(r"`+[^`]*`+", stash, line)
        s = LINK_MD.sub(lambda m: m.group(1) + self.target(page, m.group(2)) + m.group(3), s)
        s = LINK_HTML.sub(lambda m: '%s="%s"' % (m.group(1), self.target(page, m.group(2))), s)
        s = SRCSET.sub(lambda m: 'srcset="%s"' % " ".join(
            self.target(page, t) if k == 0 else t for k, t in enumerate(m.group(1).split(" "))), s)
        return re.sub(r"\x00(\d+)\x00", lambda m: spans[int(m.group(1))], s)

    def rewrite(self, page, md):
        out = [l if code else self.rewrite_line(page, l) for _, l, code in lines_with_code_flag(md.splitlines())]
        return "\n".join(out) + "\n"


# ---------------------------------------------------------------- output

def sidebar(tree):
    lines = []

    def emit(items, depth):
        for title, name, children in items:
            pad = "  " * depth
            if children is None:
                lines.append("%s- [%s](%s)" % (pad, title, name))
            else:
                lines.append("%s- **%s**" % (pad, title))
                emit(children, depth + 1)

    emit(tree, 0)
    return "\n".join(lines) + "\n"


def footer(ref, commit):
    when = " at `%s`" % ref if ref else ""
    sha = " (commit `%s`)" % commit if commit else ""
    return ("Generated from [`docs/`](https://github.com/%s/tree/main/docs) in the repository%s%s. "
            "Do not edit here: the next release overwrites this wiki. Propose changes by pull request to `docs/`.\n"
            % (REPO, when, sha))


def convert_page(root, docpath):
    md = strip_front_matter(read(os.path.join(root, "docs", docpath)))
    md = convert_admonitions(resolve_snippets(md, root))
    check_unsupported(md, "docs/" + docpath)
    return md


def build(root, out, ref="", commit=""):
    root = os.path.abspath(root)
    nav = parse_nav(read(os.path.join(root, "mkdocs.yml")))

    def title_of(p):
        f = os.path.join(root, "docs", p)
        if not os.path.isfile(f):
            raise BuildError("nav page missing: docs/%s" % p)
        return page_title(resolve_snippets(read(f), root))

    pages, tree = build_pages(nav, title_of)
    texts = {p: convert_page(root, p) for p, _, _ in pages}
    rw = Rewriter(root, pages, {p: anchors_of(t) for p, t in texts.items()})
    final = {p: rw.rewrite(p, t) for p, t in texts.items()}
    if rw.errors:
        raise BuildError("\n".join(rw.errors))

    if os.path.isdir(out):
        shutil.rmtree(out)
    os.makedirs(out)
    for path, name, _ in pages:
        with open(os.path.join(out, name + ".md"), "w", encoding="utf-8") as f:
            f.write(final[path])
    if rw.image_src:
        os.makedirs(os.path.join(out, "images"))
        for b, src in rw.image_src.items():
            shutil.copyfile(src, os.path.join(out, "images", b))
    with open(os.path.join(out, "_Sidebar.md"), "w", encoding="utf-8") as f:
        f.write(sidebar(tree))
    with open(os.path.join(out, "_Footer.md"), "w", encoding="utf-8") as f:
        f.write(footer(ref, commit))
    return pages


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--root", default=".")
    ap.add_argument("--out", default="wiki")
    ap.add_argument("--ref", default=os.environ.get("WIKI_REF", ""))
    ap.add_argument("--commit", default=os.environ.get("WIKI_COMMIT", ""))
    a = ap.parse_args(argv)
    try:
        pages = build(a.root, a.out, a.ref, a.commit)
    except BuildError as e:
        print("FAIL: wiki build:\n%s" % e, file=sys.stderr)
        return 1
    print("wiki: %d pages written to %s" % (len(pages), a.out))
    return 0


if __name__ == "__main__":
    sys.exit(main())
