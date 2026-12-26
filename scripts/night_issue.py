#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Keeps one open issue while a scheduled workflow fails: nobody pushed anything, so
nobody sees that run otherwise.

  night_issue.py NAME RESULT

NAME is the workflow's, and RESULT that of its job, as `needs.<job>.result` gives it.
Every result but `success` opens the issue "Nightly NAME failed", or comments on it if it
is open. `success` closes it. Only an issue that the workflow opened itself is touched.

Reads GITHUB_REPOSITORY, GITHUB_SHA, GITHUB_SERVER_URL and GITHUB_RUN_ID, which GitHub
sets. `gh` needs GH_TOKEN with `issues: write`.
"""

import json
import os
import subprocess
import sys

# Who opens an issue with the token of a workflow.
AUTHOR = "github-actions[bot]"


def gh(*arguments):
    """The output of a `gh` command."""
    done = subprocess.run(["gh", *arguments], capture_output=True, text=True, timeout=60)
    if done.returncode != 0:
        raise RuntimeError(done.stderr.strip() or f"gh ended with {done.returncode}")
    return done.stdout


def report(name, result, env, run=gh):
    """Opens the issue, comments on it or closes it. Returns what was done."""
    repository, title = env["GITHUB_REPOSITORY"], f"Nightly {name} failed"
    where = f"{env['GITHUB_SERVER_URL']}/{repository}/actions/runs/{env['GITHUB_RUN_ID']}"
    text = f"The scheduled run on {env['GITHUB_SHA']} ended with `{result}`: {where}"
    issues = f"repos/{repository}/issues?state=open&per_page=100"
    pages = json.loads(run("api", "--paginate", "--slurp", issues))
    # GitHub lists pull requests as issues too, with a key of their own.
    ours = [
        str(issue["number"])
        for page in pages
        for issue in page
        if issue["title"] == title and "pull_request" not in issue and issue["user"]["login"] == AUTHOR
    ]
    to = ["--repo", repository]
    if result == "success":
        for number in ours:
            run("issue", "close", number, *to, "--comment", text)
        return f"closed {len(ours)} issues"
    if ours:
        run("issue", "comment", ours[0], *to, "--body", text)
        return f"commented on issue {ours[0]}"
    return "opened " + run("issue", "create", *to, "--title", title, "--body", text).strip()


def main(arguments):
    """Reports a run. Ends with 1 if that failed."""
    if len(arguments) != 2 or not all(arguments):
        print("usage: night_issue.py NAME RESULT", file=sys.stderr)
        return 2
    try:
        print(f"night_issue: {report(*arguments, os.environ)}")
    except (RuntimeError, OSError, subprocess.TimeoutExpired, ValueError, KeyError) as error:
        print(f"night_issue: the run could not be reported: {error!r}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
