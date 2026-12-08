# SPDX-License-Identifier: Apache-2.0
"""Pure unit tests for tools/wiki/build_wiki.py (stdlib unittest, no network)."""
import os
import tempfile
import unittest

import build_wiki as bw

NAV = """site_name: x
nav:
  - Home: index.md
  - Getting started: getting-started.md
  - Install:
      - install/index.md
      - macOS (Colima VMs): install/macos.md
  - Labs:
      - labs/index.md
      - "M0: RDMA fundamentals": labs/m0.md
  - Release: release.md

not_in_nav: |
  /plan.md
"""


class NavTests(unittest.TestCase):
    def test_parse_nav(self):
        nav = bw.parse_nav(NAV)
        self.assertEqual(nav[0], ("Home", "index.md"))
        self.assertEqual(nav[2][0], "Install")
        self.assertEqual(nav[2][1][0], (None, "install/index.md"))
        self.assertEqual(nav[3][1][1], ("M0: RDMA fundamentals", "labs/m0.md"))
        self.assertEqual(len(nav), 5)

    def test_names(self):
        pages, tree = bw.build_pages(bw.parse_nav(NAV), lambda p: None)
        names = {p: n for p, n, _ in pages}
        self.assertEqual(names["index.md"], "Home")
        self.assertEqual(names["getting-started.md"], "Getting-started")
        self.assertEqual(names["install/index.md"], "Install")
        self.assertEqual(names["install/macos.md"], "Install-macOS-Colima-VMs")
        self.assertEqual(names["labs/index.md"], "Labs")
        self.assertEqual(names["labs/m0.md"], "Lab-M0-RDMA-fundamentals")
        self.assertEqual(tree[2][0], "Install")
        self.assertEqual(tree[2][2][1], ("macOS (Colima VMs)", "Install-macOS-Colima-VMs", None))

    def test_collision(self):
        nav = [("A b", "a.md"), ("A-b", "b.md")]
        with self.assertRaises(bw.BuildError):
            bw.build_pages(nav, lambda p: None)

    def test_page_title(self):
        self.assertEqual(bw.page_title('---\ntitle: "M0: x"\n---\n\nbody\n'), "M0: x")
        self.assertEqual(bw.page_title("intro\n\n# Heading\n"), "Heading")


class AdmonitionTests(unittest.TestCase):
    def test_note_with_title(self):
        src = '!!! note "Heads up"\n    Body line.\n\n    Second para.\n\nAfter.\n'
        self.assertEqual(bw.convert_admonitions(src),
                         "> [!NOTE]\n> **Heads up**\n>\n> Body line.\n>\n> Second para.\n\nAfter.\n")

    def test_warning_plain_and_collapsible(self):
        self.assertEqual(bw.convert_admonitions("!!! warning\n    Careful.\n"), "> [!WARNING]\n> Careful.\n")
        self.assertEqual(bw.convert_admonitions('??? tip "Hint"\n    Try it.\n'),
                         "> [!TIP]\n> **Hint**\n>\n> Try it.\n")

    def test_type_without_alert_keeps_label(self):
        self.assertEqual(bw.convert_admonitions("!!! example\n    X\n"), "> [!NOTE]\n> **Example**\n>\n> X\n")

    def test_code_fence_untouched(self):
        src = "```\n!!! note\n    x\n```\n"
        self.assertEqual(bw.convert_admonitions(src), src)

    def test_unknown_type_fails(self):
        with self.assertRaises(bw.BuildError):
            bw.convert_admonitions("!!! nonsense\n    x\n")

    def test_unsupported_syntax(self):
        with self.assertRaises(bw.BuildError):
            bw.check_unsupported('=== "Tab"\n    x\n', "p")
        bw.check_unsupported("```\n=== \"Tab\"\n```\n", "p")


class SlugTests(unittest.TestCase):
    def test_slug(self):
        self.assertEqual(bw.github_slug("What's real vs modelled"), "whats-real-vs-modelled")
        self.assertEqual(bw.github_slug("4. Run a lab"), "4-run-a-lab")
        self.assertEqual(bw.github_slug("`mira` CLI [x](y)"), "mira-cli-x")

    def test_duplicates(self):
        self.assertEqual(bw.anchors_of("# A\n## A\n## A\n"), {"a", "a-1", "a-2"})


class TreeTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = self.tmp.name
        self.addCleanup(self.tmp.cleanup)

    def w(self, rel, text):
        p = os.path.join(self.root, rel)
        os.makedirs(os.path.dirname(p), exist_ok=True)
        with open(p, "w", encoding="utf-8") as f:
            f.write(text)

    def project(self, home, extra=None):
        self.w("mkdocs.yml", "nav:\n  - Home: index.md\n  - Labs:\n      - labs/index.md\n"
                             "      - \"M0: Basics\": labs/m0.md\n")
        self.w("docs/index.md", home)
        self.w("docs/labs/index.md", "# Labs\n\n## Intro\n")
        self.w("docs/labs/m0.md", "---\ntitle: x\n---\n\n--8<-- \"labs/m0/README.md\"\n")
        self.w("labs/m0/README.md", "# M0\n\n## What's real vs modelled\n\n!!! note\n    hi\n")
        self.w("docs/diagrams/a.svg", "<svg/>")
        self.w("docs/plan.md", "# Plan\n")
        for p, t in (extra or {}).items():
            self.w(p, t)

    def run_build(self):
        out = os.path.join(self.root, "wiki")
        pages = bw.build(self.root, out, "v1", "abc")
        return out, pages

    def test_full_build(self):
        self.project("# Home\n\n[Basics](labs/m0.md#whats-real-vs-modelled) [Plan](plan.md) [L](labs/index.md)\n"
                     "[R](../README.md) `[code](x.md)` [`c` d](plan.md)\n"
                     '<picture><source srcset="diagrams/a.svg"><img src="diagrams/a.svg"></picture>\n')
        self.w("README.md", "r")
        out, pages = self.run_build()
        self.assertEqual(len(pages), 3)
        home = bw.read(os.path.join(out, "Home.md"))
        self.assertIn("(Lab-M0-Basics#whats-real-vs-modelled)", home)
        self.assertIn("(https://github.com/mirastacklabs-ai/clab-mira-rdma/blob/main/docs/plan.md)", home)
        self.assertIn("(Labs)", home)
        self.assertIn("(https://github.com/mirastacklabs-ai/clab-mira-rdma/blob/main/README.md)", home)
        self.assertIn("`[code](x.md)`", home)
        self.assertIn("[`c` d](https://github.com/mirastacklabs-ai/clab-mira-rdma/blob/main/docs/plan.md)", home)
        # Absolute: the wiki rewrites a relative <img src> but not a <source srcset>.
        self.assertEqual(home.count(bw.WIKI_RAW + 'images/a.svg'), 2)
        self.assertTrue(os.path.isfile(os.path.join(out, "images", "a.svg")))
        lab = bw.read(os.path.join(out, "Lab-M0-Basics.md"))
        self.assertIn("> [!NOTE]", lab)
        self.assertNotIn("8<--", lab)
        side = bw.read(os.path.join(out, "_Sidebar.md"))
        self.assertIn("- [Home](Home)", side)
        self.assertIn("  - [M0: Basics](Lab-M0-Basics)", side)
        self.assertIn("`v1`", bw.read(os.path.join(out, "_Footer.md")))

    def test_missing_include_fails(self):
        self.project("# Home\n")
        self.w("docs/labs/m0.md", '--8<-- "labs/nope/README.md"\n')
        with self.assertRaisesRegex(bw.BuildError, "unresolved include"):
            self.run_build()

    def test_broken_link_anchor_image_fail(self):
        for bad, pat in (("[x](labs/m0.md#nope)", "broken anchor"), ("[x](#nope)", "broken anchor"),
                         ("[x](gone.md)", "broken link"), ("![x](diagrams/missing.svg)", "missing image")):
            self.project("# Home\n\n%s\n" % bad)
            with self.assertRaisesRegex(bw.BuildError, pat):
                self.run_build()

    def test_main_exit_codes(self):
        self.project("# Home\n\n[x](gone.md)\n")
        self.assertEqual(bw.main(["--root", self.root, "--out", os.path.join(self.root, "wiki")]), 1)
        self.project("# Home\n")
        self.assertEqual(bw.main(["--root", self.root, "--out", os.path.join(self.root, "wiki")]), 0)


if __name__ == "__main__":
    unittest.main()
