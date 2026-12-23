# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of release.py."""

import pathlib
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import release  # noqa: E402

CHANGELOG = """# Changelog

## [Unreleased]

- Later.

## [consent-server 0.1.0] - 2027-05-01

- The server.

## [consent 0.1.0] - 2027-02-01

### Added

- The library.

[Unreleased]: https://example.com/
"""


class Release(unittest.TestCase):
    def test_tag_names_crate_and_version(self):
        self.assertEqual(release.parse("consent-v0.1.0"), ("consent", "0.1.0"))
        self.assertEqual(release.parse("consent-server-v1.2.3-rc.1"), ("consent-server", "1.2.3-rc.1"))
        for tag in ["v0.1.0", "consent-0.1.0", "consent-v0.1", "consent-v0.1.0 x", "consent-v0.1.0\n", "../consent-v0.1.0"]:
            with self.subTest(tag=tag), self.assertRaises(release.Refused):
                release.parse(tag)

    def test_version_is_the_one_of_the_crate_named(self):
        packages = [
            {"name": "consent", "version": "0.1.0", "publish": None},
            {"name": "consent-server", "version": "0.2.0", "publish": []},
        ]
        release.check_version(packages, "consent", "0.1.0")
        for crate, version in [("consent", "0.2.0"), ("other", "0.1.0"), ("consent-server", "0.2.0")]:
            with self.subTest(crate=crate, version=version), self.assertRaises(release.Refused):
                release.check_version(packages, crate, version)

    def test_notes_are_the_section_of_that_crate_and_version(self):
        self.assertEqual(release.notes(CHANGELOG, "consent", "0.1.0"), "### Added\n\n- The library.")
        self.assertEqual(release.notes(CHANGELOG, "consent-server", "0.1.0"), "- The server.")

    def test_no_notes_no_release(self):
        empty = "## [consent 0.2.0] - 2027-03-01\n\n## [consent 0.1.0] - 2027-02-01\n\n- x\n"
        for text, version in [(CHANGELOG, "0.1.1"), (CHANGELOG, "0x1.0"), (empty, "0.2.0")]:
            with self.subTest(version=version), self.assertRaises(release.Refused):
                release.notes(text, "consent", version)

    def test_checksum_from_the_index(self):
        index = '{"vers":"0.1.0","cksum":"aa"}\n{"vers":"0.1.1","cksum":"bb"}\n'
        self.assertEqual(release.checksum(index, "0.1.1"), "bb")
        self.assertIsNone(release.checksum(index, "0.1"))
        self.assertIsNone(release.checksum("", "0.1.0"))


if __name__ == "__main__":
    unittest.main()
