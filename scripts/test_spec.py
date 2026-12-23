# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of check_spec.py."""

import pathlib
import sys
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import check_spec  # noqa: E402


class Spec(unittest.TestCase):
    def test_rules(self):
        for text, count in [
            ("| LIB-101 | Text `a \\| b`. | `it_works` |\n| SRV-1 | Text. | *0.1* |\n", 0),
            ("| LIB-101 | Text. | `it_is_gone` |\n", 1),
            ("| LIB-101 | Text. | `it_works` |\n| LIB-101 | Text. | *0.2* |\n", 1),
            ("| LIB-101 | Text. | later |\n", 1),
            ("| No. | Rule | Test |\n", 1),
        ]:
            with self.subTest(text=text):
                self.assertEqual(len(list(check_spec.problems(text, {"it_works"}))), count)


if __name__ == "__main__":
    unittest.main()
