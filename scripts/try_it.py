# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Runs the commands of a page and compares what they print with the page.

  try_it.py PROGRAMS PAGE...     PROGRAMS is the directory with the programs,
                                 such as target/debug

Each block ```sh of a page is run, in order, in one empty directory for the page.
A block ```text right after it is what it prints, to the letter. A block that
fails, or that prints something no page shows, is a problem. Exits 0, or 1 with
the problems.
"""

import os
import pathlib
import re
import subprocess
import sys
import tempfile

BLOCK = re.compile(r"^```(\w*)\n(.*?)^```$", re.M | re.S)


def commands(text):
    """(command, expected output) of each block ```sh of a page."""
    blocks = list(BLOCK.finditer(text))
    for block, after in zip(blocks, [*blocks[1:], None]):
        if block[1] != "sh":
            continue
        shown = after is not None and after[1] == "text" and not text[block.end():after.start()].strip()
        yield block[2], after[2] if shown else ""


def problems(text, programs):
    """What is wrong with a page, a text for each block."""
    found = list(commands(text))
    if not found:
        yield "it has no command"
    env = os.environ | {"PATH": f"{programs}{os.pathsep}{os.environ['PATH']}"}
    with tempfile.TemporaryDirectory() as directory:
        for command, expected in found:
            result = subprocess.run(["bash", "-euo", "pipefail", "-c", command], cwd=directory, env=env, capture_output=True, text=True, check=False)
            if result.returncode != 0:
                yield f"exit status {result.returncode}:\n{command}{result.stderr}"
            elif result.stdout != expected:
                yield f"{command}printed:\n{result.stdout}instead of:\n{expected}"


def main(argv):
    if len(argv) < 2:
        print("usage: try_it.py PROGRAMS PAGE...", file=sys.stderr)
        return 2
    programs = pathlib.Path(argv[0]).resolve()
    failed = False
    for page in argv[1:]:
        for problem in problems(pathlib.Path(page).read_text(encoding="utf-8"), programs):
            failed = True
            print(f"{page}: {problem}", file=sys.stderr)
    if not failed:
        print("try_it: ok")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
