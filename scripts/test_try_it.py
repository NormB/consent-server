# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of try_it.py."""

import html
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import try_it  # noqa: E402


class Runs(unittest.TestCase):
    def problems(self, page):
        with tempfile.TemporaryDirectory() as programs:
            program = pathlib.Path(programs) / "greet"
            program.write_text('#!/bin/sh\necho "hello $1"\n')
            program.chmod(0o755)
            return list(try_it.problems(page, programs))


class TryIt(Runs):
    def test_the_output_shown_has_to_be_the_real_one(self):
        page = "```sh\ngreet you\n```\n\n```text\nhello you\n```\n"
        self.assertEqual(self.problems(page), [])
        self.assertEqual(len(self.problems(page.replace("hello", "goodbye"))), 1)

    def test_spaces_at_the_end_of_a_printed_line_do_not_count(self):
        page = "```sh\ngreet you \n```\n\n```text\nhello you\n```\n"
        self.assertEqual(self.problems(page), [])
        self.assertEqual(len(self.problems(page.replace("hello you", "hello  you"))), 1)

    def test_output_that_the_page_does_not_show_is_a_problem(self):
        self.assertEqual(len(self.problems("```sh\ngreet you\n```\n\nIt says:\n\n```text\nhello you\n```\n")), 1)

    def test_blocks_share_a_directory_and_other_blocks_are_not_run(self):
        page = "```rust\nno shell\n```\n\n```sh\necho x > file\n```\n\n```sh\ncat file\n```\n\n```text\nx\n```\n"
        self.assertEqual(self.problems(page), [])

    def test_a_failing_block_and_a_page_without_one_are_problems(self):
        self.assertEqual(len(self.problems("```sh\nfalse\ntrue\n```\n")), 1)
        self.assertEqual(len(self.problems("text\n")), 1)


class Marks(Runs):
    def test_words_in_angle_brackets_and_the_ellipsis_stand_for_what_differs(self):
        page = "```sh\ngreet 17\ngreet you\ngreet them\n```\n\n```text\nhello <number>\n…\n```\n"
        self.assertEqual(self.problems(page), [])
        self.assertEqual(len(self.problems(page.replace("hello <", "bye <"))), 1)
        self.assertEqual(len(self.problems(page.replace("…\n", ""))), 1)

    def test_a_status_and_standard_error_are_what_the_page_says(self):
        page = "<!-- docs-test: stderr; exit 4 -->\n```sh\ngreet you >&2\nexit 4\n```\n\n```text\nhello you\n```\n"
        self.assertEqual(self.problems(page), [])
        self.assertEqual(len(self.problems(page.replace("exit 4 -->", "exit 1 -->"))), 1)
        self.assertEqual(len(self.problems(page.replace("stderr; ", ""))), 1)

    def test_what_runs_in_the_background_is_there_for_the_next_blocks_and_ends(self):
        page = (
            "<!-- docs-test: background ready -->\n```sh\necho $$ > pid\ngreet first\necho more\necho ready\nexec sleep 60\n```\n\n"
            "```text\nhello first\nready\n```\n\n```sh\nkill -0 $(cat pid)\ncp pid PLACE\n```\n"
        )
        with tempfile.TemporaryDirectory() as directory:
            pid = pathlib.Path(directory, "pid")
            self.assertEqual(self.problems(page.replace("PLACE", str(pid))), [])
            with self.assertRaises(ProcessLookupError):
                os.kill(int(pid.read_text()), 0)
        self.assertEqual(len(self.problems("<!-- docs-test: background ready -->\n```sh\ngreet you\n```\n")), 1)

    def test_a_download_is_the_file_of_the_tree_and_the_last_cd_holds(self):
        page = (
            "<!-- docs-test: copy scripts/try_it.py -->\n```sh\nfalse\n```\n\n```sh\nmkdir new\ncd new\n```\n\n"
            "```sh\nls ..\n```\n\n```text\nnew\ntry_it.py\n```\n"
        )
        self.assertEqual(self.problems(page), [])

    def test_a_block_is_left_out_only_with_a_reason_and_no_other_mark_is_taken(self):
        self.assertEqual(self.problems("<!-- docs-test: skip it needs a telephone -->\n```sh\nfalse\n```\n"), [])
        for mark in ("skip", "exit", "background", "copy", "stderr too", "later"):
            with self.subTest(mark=mark), self.assertRaises(ValueError):
                self.problems(f"<!-- docs-test: {mark} -->\n```sh\ntrue\n```\n")


class CheckDocs(unittest.TestCase):
    """Which programs scripts/check-docs.sh takes. A try_it.py of the test says it and ends the script."""

    def takes(self, tree, *arguments, **more):
        environment = {name: value for name, value in os.environ.items() if name != "CARGO_TARGET_DIR"} | more
        command = ["bash", str(tree / "scripts/check-docs.sh"), *arguments]
        done = subprocess.run(command, env=environment, capture_output=True, text=True, check=False, timeout=30)
        return done.returncode, done.stdout.strip(), done.stderr

    def test_it_takes_the_programs_that_cargo_has_built(self):
        with tempfile.TemporaryDirectory() as place:
            tree, elsewhere = pathlib.Path(place).resolve() / "tree", pathlib.Path(place).resolve() / "elsewhere"
            (tree / "scripts").mkdir(parents=True)
            shutil.copy(pathlib.Path(__file__).with_name("check-docs.sh"), tree / "scripts")
            (tree / "scripts/try_it.py").write_text("import sys\nprint(sys.argv[1])\nsys.exit(7)\n", encoding="utf-8")
            for programs in (tree / "target/debug", elsewhere / "debug"):
                # Without them it says so at once, whatever the other directory has.
                status, said, error = self.takes(tree, CARGO_TARGET_DIR=str(programs.parent))
                self.assertEqual((status, said), (2, ""))
                self.assertIn(f"{programs}/consent-server is not there", error)
                programs.mkdir(parents=True)
                for name in ("consent-server", "consent-client"):
                    (programs / name).touch(mode=0o755)
            self.assertEqual(self.takes(tree)[:2], (7, str(tree / "target/debug")))
            self.assertEqual(self.takes(tree, CARGO_TARGET_DIR=str(elsewhere))[:2], (7, str(elsewhere / "debug")))
            self.assertEqual(self.takes(tree, str(elsewhere / "debug"))[:2], (7, str(elsewhere / "debug")))


class FrontPage(unittest.TestCase):
    def test_it_shows_steps_of_get_started(self):
        site = pathlib.Path(__file__).resolve().parent.parent / "website"
        front = (site / "templates/index.html").read_text(encoding="utf-8")
        steps = [command + expected for command, expected, _ in try_it.commands((site / "content/docs/getting-started.md").read_text(encoding="utf-8"))]
        shown = re.findall(r"<pre[^>]*><code>(.*?)</code></pre>", front, re.S)
        self.assertTrue(shown)
        for command, output in zip(shown[::2], shown[1::2], strict=True):
            self.assertIn(html.unescape(f"{command}\n{output}\n"), steps)


class Script(unittest.TestCase):
    def test_what_try_sh_does_is_what_the_page_about_it_says(self):
        site = pathlib.Path(__file__).resolve().parent.parent / "website"
        script = (site / "static/try.sh").read_text(encoding="utf-8")
        steps = "".join(command for command, _, _ in try_it.commands((site / "content/docs/by-hand.md").read_text(encoding="utf-8")))
        file = re.compile(r"^cat > \S+ <<'END'\n.*?^END$", re.M | re.S)
        self.assertEqual(sorted(file.findall(script)), sorted(file.findall(steps)))
        made = script.partition("ready=yes")[0]
        ran = [command.replace("'\\''", "'") for command in re.findall(r"^(?:run |serve=)'((?:[^']|'\\'')*)'$", made, re.M)]
        self.assertGreater(len(ran), 10)
        for command in ran:
            if not command.startswith("chmod"):
                self.assertIn(command + "\n", steps)


if __name__ == "__main__":
    unittest.main()
