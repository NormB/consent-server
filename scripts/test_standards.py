# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of standards.py."""

import copy
import datetime
import pathlib
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import standards  # noqa: E402

DRAFT = {
    "group": "a", "label": "EXPIRED", "name": "draft-x-y", "revision": "01", "date": "2026-02-03",
    "title": "About Y", "authors": ["A. Person"], "says": "It says y.", "used": "For reading only.",
}
RFC = {
    "group": "a", "label": "RFC", "name": "RFC 1234", "standing": "Proposed Standard", "date": "2020-05",
    "title": "About Z", "authors": ["B. Person"], "says": "It says z.", "used": "Everything.", "updated_by": ["RFC 2345"],
}
DATA = {"checked": datetime.date(2026, 12, 23), "group": [{"id": "a", "title": "Group A"}], "entry": [DRAFT, RFC]}
SOURCES = {
    "https://datatracker.ietf.org/doc/draft-x-y/doc.json": {
        "rev": "01", "state": "Expired", "title": "About  Y", "group": {"acronym": "none"},
        "rev_history": [
            {"name": "draft-x-y", "rev": "00", "published": "2026-01-01T00:00:00Z"},
            {"name": "draft-x-y", "rev": "01", "published": "2026-02-03T00:00:00Z"},
        ],
    },
    "https://www.rfc-editor.org/rfc/rfc1234.json": {
        "title": "About Z", "pub_date": "May 2020", "status": "PROPOSED STANDARD", "obsoleted_by": [], "updated_by": ["RFC2345"],
    },
}


class Standards(unittest.TestCase):
    def differences(self, changes=None, number=0):
        sources = copy.deepcopy(SOURCES)
        list(sources.values())[number].update(changes or {})
        return list(standards.differences(DATA, sources.__getitem__))

    def test_what_is_as_the_sources_say_is_no_difference(self):
        self.assertEqual(self.differences(), [])

    def test_each_change_at_a_source_is_named(self):
        for number, changes, expected in [
            (0, {"rev": "02"}, "revision is '02'"),
            (0, {"state": "Active"}, "state is 'Individual draft'"),
            (0, {"state": "Active", "group": {"acronym": "vcon"}}, "state is 'Working group draft'"),
            (0, {"state": "RFC"}, "state is 'RFC'"),
            (0, {"title": "About W"}, "title is 'About W'"),
            (1, {"obsoleted_by": ["RFC9999"]}, "obsoleted by is 'RFC9999'"),
            (1, {"updated_by": []}, "updated by is ''"),
            (1, {"status": "HISTORIC"}, "status is 'HISTORIC'"),
        ]:
            with self.subTest(changes=changes):
                found = self.differences(changes, number)
                self.assertTrue(any(expected in line for line in found), found)

    def test_the_page_shows_label_link_authors_date_and_use(self):
        text = standards.page(DATA)
        for part in [
            '<span class="status status-expired">EXPIRED</span> **[draft-x-y-01](https://datatracker.ietf.org/doc/draft-x-y/01/)**',
            "3 February 2026 · A. Person", "It says y.", "**Used here for:** For reading only.",
            "(https://www.rfc-editor.org/rfc/rfc1234.html)", "Proposed Standard · May 2020 · B. Person · updated by RFC 2345",
            "**23 December 2026**",
        ]:
            with self.subTest(part=part):
                self.assertIn(part, text)

    def test_the_readme_lists_the_drafts_and_nothing_around_the_table_changes(self):
        readme = f"before\n{standards.BEGIN}\nold\n{standards.END}\nafter\n"
        new = standards.with_table(readme, DATA)
        self.assertTrue(new.startswith("before\n") and new.endswith("\nafter\n"))
        self.assertIn("| **EXPIRED** | [About Y](https://datatracker.ietf.org/doc/draft-x-y/01/), `draft-x-y-01` | 3 February 2026 |", new)
        self.assertNotIn("RFC 1234", new)
        self.assertEqual(standards.with_table(new, DATA), new)
        with self.assertRaises(ValueError):
            standards.with_table("no place", DATA)

    def test_an_entry_that_is_not_complete_is_named(self):
        self.assertEqual(list(standards.problems_of_data(DATA)), [])
        for changes in [{"used": ""}, {"label": "Draft"}, {"group": "b"}, {"name": "RFC 1234"}, {"label": "RFC"}]:
            with self.subTest(changes=changes):
                data = DATA | {"entry": [DRAFT | changes, RFC]}
                self.assertNotEqual(list(standards.problems_of_data(data)), [])


if __name__ == "__main__":
    unittest.main()
