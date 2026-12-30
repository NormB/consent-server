# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Checks the form of the entries of CHANGELOG.md.

    - **`crate`: what changed, in one sentence.**
      - Effect: what the user sees or can do now.
      - Do: what the user has to do.
      - Limit: what it does not do.
      - Docs: [page](link).

A release with security fixes says only NOTICE about them, before its first
heading. CONTRIBUTING.md, "Changelog entries", states the rules for people. Exits 0, or
1 with one line for each thing that is wrong.
"""

import pathlib
import re
import sys

HEADINGS = ("Added", "Changed", "Deprecated", "Removed", "Fixed", "Security")
LABELS = ("Effect", "Do", "Limit", "Docs")
NOTICE = "This release contains security fixes. Install it."
LEAD_WORDS = 15
BULLET_WORDS = 25

LINK = re.compile(r"\[([^\]]*)\]\([^)]*\)")


def words(text):
    """How many words a reader sees: a link is its text."""
    return len(LINK.sub(r"\1", text).split())


def sections(text):
    """(name, lines) of each section. The targets of links end the last one."""
    parts = re.split(r"^## \[([^\]]+)\].*$", re.sub(r"^\[[^\]]+\]: .*$", "", text, flags=re.M), flags=re.M)[1:]
    if not parts:
        raise ValueError("CHANGELOG.md has no section")
    return list(zip(parts[::2], (part.splitlines() for part in parts[1::2])))


def items(lines):
    """The lines of a section with each wrapped line joined to its bullet:
    (indent, text), where a heading or other text has the indent None."""
    found = []
    for line in filter(str.strip, lines):
        bullet = re.match(r"( *)- (.*)", line)
        if bullet:
            found.append((len(bullet[1]), bullet[2].strip()))
        elif line.startswith(" ") and found and found[-1][0] is not None:
            found[-1] = (found[-1][0], f"{found[-1][1]} {line.strip()}")
        else:
            found.append((None, line))
    return found


def problems_of(lines):
    """What is wrong with one section."""
    heading, lead, labels = False, None, []

    def end():
        if lead is not None and "Effect" not in labels:
            yield f"{lead}: no Effect:"

    for indent, text in items(lines):
        if indent == 2 and lead is not None:
            label, colon, rest = text.partition(": ")
            if not colon or label not in LABELS:
                yield f"{lead}: {text[:40]!r} does not start with one of {', '.join(LABELS)}"
            elif label in labels:
                yield f"{lead}: {label}: is there twice"
            elif words(rest) > BULLET_WORDS:
                yield f"{lead}: {label}: has {words(rest)} words, at most {BULLET_WORDS}"
            labels.append(label)
            continue
        yield from end()
        lead, labels = None, []
        if indent is None and text.startswith("### "):
            heading = True
            if text[4:] not in HEADINGS:
                yield f"{text!r} is not one of {', '.join(HEADINGS)}"
        elif indent == 0 and heading:
            lead = text
            if not re.fullmatch(r"\*\*.+\*\*", text):
                yield f"{text[:40]!r} is not one bold sentence"
            elif words(text) > LEAD_WORDS:
                yield f"{text[:40]!r} has {words(text)} words, at most {LEAD_WORDS}"
        elif heading or text != NOTICE:
            yield f"{text[:40]!r} is not part of an entry"
    yield from end()


def problems(text):
    for name, lines in sections(text):
        if name == "Unreleased" and [line for line in lines if line.strip()] == ["Nothing yet."]:
            continue
        for problem in problems_of(lines):
            yield f"[{name}] {problem}"


def main():
    changelog = pathlib.Path(__file__).resolve().parent.parent / "CHANGELOG.md"
    found = list(problems(changelog.read_text(encoding="utf-8")))
    for problem in found:
        print(f"CHANGELOG.md: {problem}", file=sys.stderr)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
