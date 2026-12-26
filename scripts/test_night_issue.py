#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of night_issue.py, with a stand-in for `gh`: python3 -I scripts/test_night_issue.py"""

import importlib.util
import json
import pathlib
import sys
import unittest

sys.dont_write_bytecode = True
PLACE = pathlib.Path(__file__).resolve().parent / "night_issue.py"
SPEC = importlib.util.spec_from_file_location("night_issue", PLACE)
night_issue = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(night_issue)

ENV = {
    "GITHUB_REPOSITORY": "o/r",
    "GITHUB_SHA": "abc",
    "GITHUB_SERVER_URL": "https://github.com",
    "GITHUB_RUN_ID": "5",
}


def issue(number, title="Nightly Fuzz failed", login=night_issue.AUTHOR, **more):
    return {"number": number, "title": title, "user": {"login": login}, **more}


def report(result, *issues):
    """What was written to GitHub."""
    written = []

    def run(*arguments):
        if arguments[0] == "api":
            return json.dumps([[], list(issues)])
        written.append(arguments)
        return "https://github.com/o/r/issues/9\n"

    night_issue.report("Fuzz", result, ENV, run)
    return written


class Report(unittest.TestCase):
    def test_a_red_night_opens_an_issue_that_names_the_run(self):
        for result in ["failure", "cancelled", "skipped"]:
            (written,) = report(result, issue(3, "Nightly Other failed"))
            self.assertEqual(written[:2], ("issue", "create"))
            self.assertIn("Nightly Fuzz failed", written)
            self.assertIn("https://github.com/o/r/actions/runs/5", written[-1])

    def test_the_next_one_comments_on_it_and_a_green_one_closes_it(self):
        self.assertEqual([one[:3] for one in report("failure", issue(4))], [("issue", "comment", "4")])
        self.assertEqual([one[:3] for one in report("success", issue(4))], [("issue", "close", "4")])
        self.assertEqual(report("success"), [])

    def test_what_somebody_else_opened_is_left_alone(self):
        self.assertEqual(report("success", issue(4, login="someone"), issue(5, pull_request={})), [])


if __name__ == "__main__":
    unittest.main()
