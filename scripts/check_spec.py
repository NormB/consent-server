# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Checks the rules in docs/spec.md: no number is there twice, and each rule
either names a test of the crates or the version in which it is planned.

Exits 0, or 1 with one line for each thing that is wrong.
"""

import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
RULE = re.compile(r"^\| ([A-Z]{3}-\d+) \|.*\| ([^|]*) \|$", re.M)
TEST = re.compile(r"#\[test\]\s+fn (\w+)\(")


def problems(spec, tests):
    """What is wrong in the text `spec`. `tests` are the names of all tests."""
    seen = set()
    for number, last in RULE.findall(spec):
        if number in seen:
            yield f"{number} is there twice"
        seen.add(number)
        if re.fullmatch(r"\*0\.\d+\*", last):
            continue
        name = re.fullmatch(r"`(\w+)`", last)
        if not name:
            yield f"{number} names no test and no version"
        elif name[1] not in tests:
            yield f"{number}: there is no test {name[1]}"
    if not seen:
        yield "there is no rule"


def main():
    tests = {name for path in (ROOT / "crates").rglob("*.rs") for name in TEST.findall(path.read_text(encoding="utf-8"))}
    found = list(problems((ROOT / "docs/spec.md").read_text(encoding="utf-8"), tests))
    for problem in found:
        print(f"docs/spec.md: {problem}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
