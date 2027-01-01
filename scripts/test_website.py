# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of website.py: how a document becomes a page, and that the check of
a built site finds each thing it is there to find."""

import datetime
import json
import pathlib
import re
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import website  # noqa: E402

TODAY = datetime.date(2027, 1, 1)


class Pages(unittest.TestCase):
    def test_links(self):
        for directory, target, expected in [
            ("docs", "spec.md", "@/docs/spec.md"),
            ("docs", "design.md#2-model", "@/docs/design.md#2-model"),
            ("docs", "#sources", "#sources"),
            ("docs", "https://example.com/a.md", "https://example.com/a.md"),
            ("docs", "../crates/", website.REPO + "/tree/main/crates"),
            ("docs", "../SECURITY.md#what-counts", website.REPO + "/blob/main/SECURITY.md#what-counts"),
            ("", "docs/spec.md", "@/docs/spec.md"),
            ("", "crates/consent/README.md", website.REPO + "/blob/main/crates/consent/README.md"),
        ]:
            with self.subTest(target=target):
                self.assertEqual(website.page_link(target, directory), expected)

    def test_page_drops_the_title_and_leaves_code_alone(self):
        text = "# Title\n\nSee [d](design.md) and [r][r].\n\n```text\n[d](design.md)\n```\n\n[r]: spec.md\n"
        body = website.page("docs/design.md", text).partition("\n+++\n")[2]
        self.assertEqual(body, f"\n{website.FOR_WHOM['docs/design.md']}\n\nSee [d](@/docs/design.md) and [r][r].\n\n```text\n[d](design.md)\n```\n\n[r]: @/docs/spec.md\n")


class Reference(unittest.TestCase):
    """The pages for looking things up have all that the server has, and nothing else."""

    root = pathlib.Path(website.__file__).resolve().parent.parent

    def read(self, name):
        return (self.root / name).read_text(encoding="utf-8")

    def test_every_code_is_explained(self):
        source = self.root / "crates/consent-server/src"
        # The witness is there in tests only.
        files = [path for path in source.rglob("*.rs") if path.name != "witness.rs"]
        codes = {code for path in files for code in re.findall(r'\(\s*[45]\d\d,\s*"([a-z-]+)"', path.read_text(encoding="utf-8"))}
        self.assertGreater(len(codes), 50)
        self.assertEqual(set(re.findall(r'<code id="([a-z-]+)">', self.read("website/content/docs/codes.md"))), codes)
        contract = json.loads(self.read("contract/openapi.json"))
        self.assertEqual(set(contract["components"]["schemas"]["Problem"]["properties"]["code"]["enum"]), codes)

    def test_every_request_is_listed(self):
        found = re.findall(r'^ +\[("[^\]]*)\] if (get|post|self\.method == Method::(?:PUT|DELETE)) =>', self.read("crates/consent-server/src/http.rs"), re.M)
        self.assertGreater(len(found), 30)
        requests = {
            (method.rpartition(":")[2].upper(), "/" + "/".join(part[1:-1] if part.startswith('"') else "*" for part in path.split(", ")))
            for path, method in found
        }
        listed = re.findall(r"^\| \[`([A-Z]+) ([^`?]+)[^`]*`\]", self.read("website/content/docs/requests.md"), re.M)
        self.assertEqual({(method, re.sub(r"/(?:ID|LINE)(?=/|$)", "/*", path)) for method, path in listed}, requests)
        paths = json.loads(self.read("contract/openapi.json"))["paths"]
        self.assertEqual({(method.upper(), re.sub(r"\{\w+\}", "*", path)) for path, item in paths.items() for method in item}, requests)

    def test_a_guide_shows_what_its_file_has(self):
        for name, count in (("kamailio", 5), ("opensips", 4)):
            whole = self.read(f"website/static/{name}.cfg")
            blocks = re.findall(r"^```(?:ini|text)\n(.*?)^```$", self.read(f"website/content/docs/{name}.md"), re.M | re.S)
            shown = [block for block in blocks if re.search(r"modparam|loadmodule|is_method|route\[|dlg_manage|create_dialog", block)]
            self.assertEqual(len(shown), count, name)
            for block in shown:
                with self.subTest(block=block[:60]):
                    self.assertIn(block, whole)


class Tree(unittest.TestCase):
    """A repository with the documents and one page of its own."""

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = pathlib.Path(directory.name)
        self.content = self.root / "website/content/docs"
        self.content.mkdir(parents=True)
        (self.root / "docs").mkdir()
        for name in website.PAGES:
            (self.root / name).write_text("# Title\n")
        self.add_page("one", 1, "start")
        self.write("website/config.toml", 'description = "d"\n[extra]\ndocs_groups = [["start", "S"], ["reference", "R"], ["project", "P"]]\n')
        self.write("website/data/standards.toml", 'checked = 2026-12-23\ngroup = []\nentry = []\n')
        self.write("website/data/crates.toml", '[[crates]]\nname = "consent"\nversion = "1.0.0"\ntext = "t"\n')

    def write(self, name, text):
        (self.root / name).parent.mkdir(exist_ok=True)
        (self.root / name).write_text(text)

    def add_page(self, name, weight, group):
        self.write(f"website/content/docs/{name}.md", f'+++\ntitle = "T {name}"\ndescription = "D"\nweight = {weight}\n[extra]\ngroup = "{group}"\n+++\n')

    def test_the_documents_stand_beside_the_other_pages(self):
        website.write_pages(self.root)
        self.assertEqual({p.name for p in self.content.iterdir()}, {"one.md", "spec.md", "design.md", "changelog.md", "standards.md"})

    def test_a_document_too_many_or_too_few_stops_the_build(self):
        (self.root / "docs/other.md").write_text("# Title\n")
        with self.assertRaisesRegex(ValueError, "other.md"):
            website.write_pages(self.root)
        (self.root / "docs/other.md").unlink()
        (self.root / "docs/spec.md").unlink()
        with self.assertRaisesRegex(ValueError, "spec.md"):
            website.write_pages(self.root)

    def test_llms_txt_lists_every_page_in_its_group(self):
        website.write_pages(self.root)
        text = website.llms_txt(self.root)
        places = [text.index(part) for part in ["consent 1.0.0", "## S", "/docs/one/)", "## R", f"({website.SITE}/specification/)", "## P", "/docs/changelog/)"]]
        self.assertEqual(places, sorted(places))

    def test_a_page_that_the_sidebar_would_lose_is_refused(self):
        for weight, group, expected in [(2, "nowhere", "no group"), (1, "start", "same weight"), (99, "start", "mix the groups")]:
            with self.subTest(expected=expected):
                website.write_pages(self.root)
                self.add_page("two", weight, group)
                with self.assertRaisesRegex(ValueError, expected):
                    website.documentation(self.root)


class Fonts(unittest.TestCase):
    """A web font that misses the first paint must not change the page later."""

    # nav.js in a page with both families, where the first paint finds the
    # status of each as given; prints the classes of <html> after it.
    PAGE = """
        const [script, ...status] = process.argv.slice(1);
        const classes = new Set();
        const classList = { add: (c) => classes.add(c), toggle: (c, on) => on ? classes.add(c) : classes.delete(c) };
        const fonts = ['Inter', '"JetBrains Mono"'].map((family, i) => ({ family, status: status[i] }));
        const document = { documentElement: { classList }, fonts, readyState: 'loading', addEventListener() {} };
        let painted;
        class PerformanceObserver { constructor(f) { painted = f; } observe() {} disconnect() {} }
        const window = { matchMedia: () => ({}) };
        new Function('document', 'window', 'PerformanceObserver', script)(document, window, PerformanceObserver);
        const paint = (name) => painted({ getEntriesByName: (n) => n === name ? [{}] : [] }, new PerformanceObserver(painted));
        paint('first-paint');
        const early = classes.size;
        paint('first-contentful-paint');
        console.log(early, [...classes].sort().join(' '));
    """

    def test_only_a_family_that_missed_the_first_paint_leaves_its_stack(self):
        script = (website.ROOT / "website/static/js/nav.js").read_text()
        for status, expected in [
            (("loaded", "loaded"), "1 js"),
            (("loading", "loaded"), "1 js system-sans"),
            (("loaded", "unloaded"), "1 js system-mono"),
            (("loading", "loading"), "1 js system-mono system-sans"),
        ]:
            with self.subTest(status=status):
                done = subprocess.run(["node", "-e", self.PAGE, script, *status], capture_output=True, text=True, check=True)
                self.assertEqual(done.stdout.strip(), expected)

    def test_each_stack_starts_at_the_variable_that_nav_js_changes(self):
        style = (website.ROOT / "website/sass/style.scss").read_text()
        for name, web, after in [("sans", "Inter", "system-ui"), ("mono", "JetBrains Mono", "ui-monospace")]:
            with self.subTest(name=name):
                self.assertIn(f"--{name}: var(--web-{name}), {after},", style)
                self.assertIn(f".system-{name} {{ --web-{name}: {after}; }}", style)
                self.assertEqual(style.count(f'"{web}"'), 2, "its @font-face and its variable")


class Crates(unittest.TestCase):
    def problems(self, **crate):
        return list(website.unpublished([{"name": "consent"} | crate], lambda name, version: (name, version) == ("consent", "0.1.0")))

    def test_only_a_published_version_may_be_named(self):
        self.assertEqual(self.problems(state="released", version="0.1.0"), [])
        self.assertEqual(self.problems(state="released", version="0.2.0"), ["consent 0.2.0 is not on crates.io"])

    def test_a_version_goes_with_the_state(self):
        self.assertEqual(self.problems(state="building"), [])
        self.assertEqual(len(self.problems(state="building", version="0.1.0")), 1)
        self.assertEqual(len(self.problems(state="released")), 1)


class Check(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.out = pathlib.Path(directory.name)
        for name in website.REQUIRED:
            path = self.out / name
            path.parent.mkdir(exist_ok=True)
            path.write_text("x")
        self.write("docs/index.html", "")
        self.write("index.html", '<a href="/404.html#here">x</a>')
        self.write("404.html", '<p id="here">x</p>')
        (self.out / ".well-known/security.txt").write_text("Expires: 2027-12-01T00:00:00Z\n")

    def write(self, name, body, head=""):
        page = f'<title>t</title><meta name="description" content="d">{head}<h1>h</h1>{body}'
        (self.out / name).write_text(page)

    def problems(self, today=TODAY):
        return list(website.check(self.out, today, {"consent-client": "0.1.0-alpha.1"}))

    def test_a_good_site_has_no_problem(self):
        self.assertEqual(self.problems(), [])

    def test_each_problem_is_found(self):
        for body, expected in [
            ("<script>x()</script>", "a script in the page"),
            ("<script src='https://example.com/a.js'></script>", "another site"),
            ("<script src='/nowhere.js'></script>", "leads nowhere"),
            ("<style>p{}</style>", "style"),
            ('<p style="color:red">x</p>', "attribute style"),
            ('<p onclick="x()">x</p>', "attribute onclick"),
            ('<img src="https://example.com/a.png">', "another site"),
            ('<a href="/nowhere/">x</a>', "leads nowhere"),
            ('<a href="404.html#gone">x</a>', "names no heading"),
            ("<h1>second</h1>", "one h1"),
            ("<p>A tamper-proof log</p>", "tamper-proof"),
            ("<p>It is <b>Secure</b>.</p>", "Secure"),
        ]:
            with self.subTest(body=body):
                self.write("index.html", body)
                problems = self.problems()
                self.assertTrue(any(expected in p for p in problems), problems)

    def test_what_the_network_would_take_for_an_address_is_marked(self):
        self.write("index.html", "<code>cargo install consent-client" + "@0.1.0-alpha.1</code>")
        self.assertTrue(any("email_off" in p for p in self.problems()))
        self.write("index.html", "<!--email_off--><code>consent-client" + "@0.1.0-alpha.1</code><!--/email_off-->")
        self.assertEqual(self.problems(), [])

    def test_a_script_of_the_site_is_fine(self):
        self.write("index.html", '<script src="/elasticlunr.min.js"></script>')
        self.assertEqual(self.problems(), [])

    def test_only_the_published_version_is_named(self):
        for text in ["consent-client {}", "consent-client-v{}", "crates/consent-client/{}", "consent-client = &quot;={}&quot;", 'consent-client = {{ version = "={}"']:
            with self.subTest(text=text):
                self.write("docs/index.html", text.format("0.1.0-alpha.1"))
                self.assertEqual(self.problems(), [])
                self.write("docs/index.html", text.format("0.1.0-alpha.2"))
                self.assertEqual(len(self.problems()), 1)

    def test_style_sheet_from_another_site(self):
        self.write("index.html", "", '<link rel="stylesheet" href="https://example.com/a.css">')
        self.assertTrue(any("another site" in p for p in self.problems()))

    def test_the_title_of_a_drawing_is_not_the_title_of_the_page(self):
        self.write("index.html", "<svg><title>a drawing</title></svg>")
        self.assertEqual(self.problems(), [])

    def test_links_to_other_sites_and_the_security_page_are_fine(self):
        self.write("index.html", '<a href="https://example.com/x">the security page</a>')
        self.assertEqual(self.problems(), [])

    def test_missing_and_hidden_files(self):
        (self.out / "robots.txt").unlink()
        (self.out / ".env").write_text("x")
        self.assertEqual(self.problems(), ["robots.txt is missing", ".env is a hidden file"])

    def test_an_old_version_is_found_in_the_name_of_a_file_and_of_an_image(self):
        for text in ("./consent-server_0.4.1-1_$arch.deb", "ghcr.io/normb/consent-server:0.4.1"):
            self.assertEqual(list(website.other_versions(text, {"consent-server": "0.4.2"})), ["consent-server 0.4.1"])
            self.assertEqual(list(website.other_versions(text, {"consent-server": "0.4.1"})), [])

    def test_security_txt_is_renewed_in_time(self):
        self.assertEqual(self.problems(datetime.date(2027, 11, 1)), [])
        self.assertEqual(len(self.problems(datetime.date(2027, 11, 2))), 1)


if __name__ == "__main__":
    unittest.main()
