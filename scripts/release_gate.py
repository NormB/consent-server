# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Whether a tagged commit may be released: its tree passed every check, and no
nightly check of it is red.

    release_gate.py REPO SHA [--max-wait SECONDS]

The checks passed if a pull request proves the tree (scripts/proven_tree.py),
or if the required checks passed on the commit itself, as after a run of CI by
hand. While one of them still runs, it waits. A pull request that the owner checked
himself is enough if that was on x86_64 too. Otherwise it needs a run on GitHub.

The nightly checks are too slow to run for each change, or find what changed
elsewhere: the workflows in NIGHTS. The newest run of each on main has to be a
success on the tree that is released, and no older than MAX_AGE_DAYS, because
what it looks up changes.

Exits 0, or 1 with what is missing and the command that runs it.
"""

import argparse
import datetime
import pathlib
import sys
import time

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import proven_tree  # noqa: E402

NIGHTS = ("ci.yml", "codeql.yml", "docs.yml", "osv-scanner.yml", "recorder.yml")
MAX_AGE_DAYS = 8
POLL_S = 60


def checks(github, sha):
    """("pass", "wait" or "fail", why) for the tree of a commit."""
    proof = proven_tree.prove(github, sha)
    if proof.by and not proof.partial:
        return "pass", f"proven by {proof.by}"
    try:
        runs = proven_tree.newest(github.check_runs(sha))
        required = github.required()
        problem = proven_tree.required_problem(required, runs)
    except (proven_tree.Unreadable, KeyError, TypeError) as error:
        return "wait", f"the checks could not be read: {error}"
    if not problem:
        return "pass", "the required checks passed on the commit"
    unproven = f"{proof.by} was not checked on x86_64" if proof.partial else f"no pull request proves it: {proof.why}"
    why = f"{problem}; and {unproven}"
    named = {name for name, _ in required}
    ours = [run for (_, name), run in runs.items() if name in named]
    has_ended = len(ours) >= len(named) and all(run.get("status") == "completed" for run in ours)
    return ("fail" if has_ended else "wait"), why


def night_problem(workflow, runs, tree, now):
    """Why the runs of a nightly workflow allow no release, or None. One that
    still runs says nothing yet, and the one before it counts."""
    ended = [run for run in runs if run["status"] == "completed"]
    if not ended:
        return f"{workflow} has not run on main"
    newest = max(ended, key=lambda run: (run["run_started_at"], run["id"]))
    if newest["conclusion"] != "success":
        return f"the newest run of {workflow} on main ended with {newest['conclusion']}: {newest['html_url']}"
    if newest["head_commit"]["tree_id"] != tree:
        return f"the newest run of {workflow} on main was not on what is released: {newest['html_url']}"
    age = now - datetime.datetime.fromisoformat(newest["run_started_at"].replace("Z", "+00:00"))
    if age > datetime.timedelta(days=MAX_AGE_DAYS):
        return f"{workflow} last ran on main {age.days} days ago"
    return None


def nights(github, sha, now):
    """A line for each nightly workflow that allows no release."""
    try:
        tree = github.commit(sha)["tree"]["oid"]
    except (proven_tree.Unreadable, KeyError, TypeError) as error:
        yield f"the tree of {sha} could not be read: {error}"
        return
    for workflow in NIGHTS:
        try:
            problem = night_problem(workflow, github.nights(workflow), tree, now)
        except (proven_tree.Unreadable, KeyError, TypeError, ValueError) as error:
            problem = f"the runs of {workflow} could not be read: {error}"
        if problem:
            yield f"{problem}. Run it: gh workflow run {workflow} --ref main"


def main(arguments, github=proven_tree.GitHub, clock=time.monotonic, now=None, out=sys.stdout, err=sys.stderr):
    parser = argparse.ArgumentParser(prog="release_gate.py")
    parser.add_argument("repo")
    parser.add_argument("sha")
    parser.add_argument("--max-wait", type=int, default=3600)
    options = parser.parse_args(arguments)
    github = github(options.repo)
    end = clock() + options.max_wait
    while True:
        word, why = checks(github, options.sha)
        if word != "wait" or clock() >= end:
            break
        print(f"waiting: {why}", file=out, flush=True)
        github.sleep(POLL_S)
    problems = list(nights(github, options.sha, now or datetime.datetime.now(datetime.timezone.utc)))
    if word != "pass":
        problems.insert(0, f"{options.sha}: {why}. If it is the newest commit of main, run it: gh workflow run ci.yml --ref main")
    for problem in problems:
        print(f"::error::{problem}", file=err)
    if problems:
        return 1
    print(f"{options.sha} can be released: {why}, and each nightly check of it is green", file=out)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
