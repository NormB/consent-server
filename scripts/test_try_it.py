# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of try_it.py."""

import pathlib
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import try_it  # noqa: E402


class TryIt(unittest.TestCase):
    def problems(self, page):
        with tempfile.TemporaryDirectory() as programs:
            program = pathlib.Path(programs) / "greet"
            program.write_text('#!/bin/sh\necho "hello $1"\n')
            program.chmod(0o755)
            return list(try_it.problems(page, programs))

    def test_the_output_shown_has_to_be_the_real_one(self):
        page = "```sh\ngreet you\n```\n\n```text\nhello you\n```\n"
        self.assertEqual(self.problems(page), [])
        self.assertEqual(len(self.problems(page.replace("hello", "goodbye"))), 1)

    def test_output_that_the_page_does_not_show_is_a_problem(self):
        self.assertEqual(len(self.problems("```sh\ngreet you\n```\n\nIt says:\n\n```text\nhello you\n```\n")), 1)

    def test_blocks_share_a_directory_and_other_blocks_are_not_run(self):
        page = "```rust\nno shell\n```\n\n```sh\necho x > file\n```\n\n```sh\ncat file\n```\n\n```text\nx\n```\n"
        self.assertEqual(self.problems(page), [])

    def test_a_failing_block_and_a_page_without_one_are_problems(self):
        self.assertEqual(len(self.problems("```sh\nfalse\ntrue\n```\n")), 1)
        self.assertEqual(len(self.problems("text\n")), 1)


if __name__ == "__main__":
    unittest.main()
