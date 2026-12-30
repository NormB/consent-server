# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Runs the commands of a page and compares what they print with the page.

  try_it.py PROGRAMS PAGE...     PROGRAMS is the directory with the programs,
                                 such as target/debug

Each block ```sh of a page is run, in order, in one empty directory for the page.
Pages joined with + go on from each other: they share the directory, and what runs
in the background. A block ```text right after it is what it prints on standard
output. `<words>` in it stands for any text on a line, and a line with only `…` for
any number of lines. A block that fails, or that prints something no page shows, is
a problem. A comment on the line before a block says what is special:

  <!-- docs-test: skip REASON -->        never run
  <!-- docs-test: exit 1 -->             it ends with this status
  <!-- docs-test: stderr -->             the text is what it prints on standard error
  <!-- docs-test: background WORDS -->   it keeps running. Wait until it prints WORDS.
                                         The text is some of its lines, in their order
  <!-- docs-test: copy FILE -->          it downloads this file, which is taken from the
                                         tree instead

They combine with `;`. If the last line of a block is `cd DIR`, the next ones run there.
Exits 0, or 1 with the problems.
"""

import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

BLOCK = re.compile(r"^(?:<!-- docs-test: (?P<marks>.*?) -->\n)?```(?P<language>\w*)\n(?P<code>.*?)^```$", re.M | re.S)
CD = re.compile(r"^cd (\S+)\n\Z", re.M)
ROOT = pathlib.Path(__file__).resolve().parent.parent
WAIT = 30


def marks_of(text):
    """The marks of a block, each with what follows it."""
    marks = {}
    for mark in filter(None, map(str.strip, (text or "").split(";"))):
        word, _, rest = mark.partition(" ")
        if word not in ("skip", "exit", "stderr", "background", "copy") or (word == "stderr") == bool(rest):
            raise ValueError(f"{mark!r} is no mark of a block")
        marks[word] = rest
    return marks


def commands(text):
    """(command, expected output, marks) of each block ```sh of a page."""
    blocks = list(BLOCK.finditer(text))
    for block, after in zip(blocks, [*blocks[1:], None]):
        if block["language"] != "sh":
            continue
        shown = after is not None and after["language"] == "text" and not text[block.end():after.start()].strip()
        yield block["code"], after["code"] if shown else "", marks_of(block["marks"])


def matches(expected, printed, some=False):
    """Whether `printed` is what a page shows; with `some`, other lines can stand between.

    Spaces at the end of a printed line do not count: clap leaves some, and an editor removes them.
    """
    lines = []
    for line in expected.splitlines():
        if line == "…":
            lines.append(r"(?:.*\n)*?")
        else:
            lines.append(".+".join(map(re.escape, re.split(r"<[a-z][a-z -]*>", line))) + r" *\n")
    if some:
        return re.search(r"^" + r"(?:.*\n)*?".join(lines), printed, re.M) is not None
    return re.fullmatch("".join(lines), printed) is not None


def start(command, words, log, **options):
    """Starts a command that keeps running. Returns it and what it printed until `words`."""
    with open(log, "w", encoding="utf-8") as out:
        process = subprocess.Popen(["bash", "-euo", "pipefail", "-c", command], stdout=out, stderr=out, start_new_session=True, **options)
    end = time.monotonic() + WAIT
    while words not in (printed := log.read_text(encoding="utf-8")) and process.poll() is None and time.monotonic() < end:
        time.sleep(0.1)
    return process, printed


def problems(text, programs):
    """What is wrong with a page, or with pages that go on from each other: a text for each block."""
    found = list(commands(text))
    if not found:
        yield "it has no command"
    env = os.environ | {"PATH": f"{programs}{os.pathsep}{os.environ['PATH']}"}
    running = []
    with tempfile.TemporaryDirectory() as directory, tempfile.TemporaryDirectory() as logs:
        place = pathlib.Path(directory)
        try:
            for command, expected, marks in found:
                if "skip" in marks:
                    continue
                if "copy" in marks:
                    shutil.copy(ROOT / marks["copy"], place)
                    continue
                if words := marks.get("background"):
                    process, printed = start(command, words, pathlib.Path(logs, str(len(running))), cwd=place, env=env)
                    running.append(process)
                    if words not in printed or not matches(expected, printed, some=True):
                        yield f"{command}printed:\n{printed}instead of:\n{expected}and {words!r}"
                    continue
                result = subprocess.run(["bash", "-euo", "pipefail", "-c", command], cwd=place, env=env, capture_output=True, text=True, check=False)
                printed = result.stderr if "stderr" in marks else result.stdout
                if result.returncode != int(marks.get("exit", 0)):
                    yield f"exit status {result.returncode}:\n{command}{result.stderr}"
                elif not matches(expected, printed):
                    yield f"{command}printed:\n{printed}instead of:\n{expected}"
                if to := CD.search(command):
                    place /= to[1]
        finally:
            for process in running:
                # The shell and what it started.
                if process.poll() is None:
                    os.killpg(process.pid, signal.SIGTERM)
                process.wait(timeout=WAIT)


def main(argv):
    if len(argv) < 2:
        print("usage: try_it.py PROGRAMS PAGE...", file=sys.stderr)
        return 2
    programs = pathlib.Path(argv[0]).resolve()
    failed = False
    for pages in argv[1:]:
        text = "\n".join(pathlib.Path(page).read_text(encoding="utf-8") for page in pages.split("+"))
        for problem in problems(text, programs):
            failed = True
            print(f"{pages}: {problem}", file=sys.stderr)
    if not failed:
        print("try_it: ok")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
