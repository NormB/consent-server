# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of check_changelog.py."""

import pathlib
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import check_changelog  # noqa: E402

END = "\n[Unreleased]: https://example.com/\n"
GOOD = """### Added

- **`consent`: a thing that is
  new.**
  - Effect: You can use it,
    on two lines.
  - Docs: [a page](https://example.com/a/very/long/address)
"""


class Changelog(unittest.TestCase):
    def problems(self, section):
        return list(check_changelog.problems(f"# Changelog\n\n## [Unreleased]\n\n{section}{END}"))

    def test_good_sections(self):
        for section in [GOOD, "Nothing yet.\n", "", f"{check_changelog.NOTICE}\n\n{GOOD}"]:
            with self.subTest(section=section):
                self.assertEqual(self.problems(section), [])

    def test_each_problem_is_found(self):
        for old, new, expected in [
            ("### Added", "### New", "is not one of"),
            ("### Added", "Text.\n\n### Added", "is not part of an entry"),
            ("### Added", "", "is not part of an entry"),
            ("### Added", f"### Added\n\n{check_changelog.NOTICE}", "is not part of an entry"),
            ("**`consent`", "`consent`", "bold sentence"),
            ("new.**", "new.** More.", "bold sentence"),
            ("new.**", "word " * 15 + "**", "at most 15"),
            ("on two lines", "word " * 25, "at most 25"),
            ("Effect:", "Was:", "does not start with one of"),
            ("Effect:", "Result:", "does not start with one of"),
            ("Effect:", "Do:", "no Effect:"),
            ("Docs:", "Effect:", "is there twice"),
            ("  - Docs:", "    - Docs:", "is not part of an entry"),
        ]:
            with self.subTest(new=new):
                problems = self.problems(GOOD.replace(old, new, 1))
                self.assertTrue(any(expected in p for p in problems), problems)

    def test_the_last_entry_is_judged_too(self):
        self.assertEqual(len(self.problems("### Fixed\n\n- **`consent`: a thing.**\n")), 1)

    def test_released_sections_are_judged_too(self):
        text = f"# Changelog\n\n## [Unreleased]\n\nNothing yet.\n\n## [consent 0.1.0] - 2027-01-31\n\nText.\n{END}"
        self.assertEqual(len(list(check_changelog.problems(text))), 1)

    def test_a_changelog_without_a_section_is_refused(self):
        with self.assertRaises(ValueError):
            check_changelog.sections("# Changelog\n")


if __name__ == "__main__":
    unittest.main()
