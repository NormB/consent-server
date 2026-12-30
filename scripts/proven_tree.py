# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Whether the checks of a push to main have passed already on its tree, in the
pull request that it merged. Then they do not run a second time.

    proven_tree.py REPO SHA --before SHA [--github-output FILE]
    proven_tree.py REPO SHA --head [--github-output FILE]

writes `proven`, "PR #N, head SHA" or empty, and says why. It exits 0 also if
nothing is proven: then everything runs. scripts/release_gate.py asks by the
same rule before a release.

With --head it asks about the last commit of a pull request: whether the owner of
the repository ran the checks before the push (scripts/before-pr.sh). The record is
the commit status RECORD, and only one that the owner's account made counts.

A commit of main is proven if GitHub says all of this (`judge`):

1. It is the merge of exactly one pull request into main, from a branch of this
   repository, and its first parent is what main was before the push.
2. Its tree is the tree of the pull request's last commit, the head.
3. The checks ran on that tree. They run on the head merged into main, so the
   head has to hold the first parent, and the pull request never had another
   base.
4. The newest run of each check that the rules of main require is a success on
   the head, by the app that the rules name.
5. The newest run of every other check on the head has ended, and not red.

The record of the owner on the head stands for points 4 and 5. Without the record
RECORD_X86_64 beside it the checks ran on one processor only, and the proof is `partial`.

Everything else proves nothing: another tree, a direct push, a check that is
missing, skipped, red or still running, an answer that cannot be read.
"""

import argparse
import json
import subprocess
import sys
import time
import urllib.parse
from typing import NamedTuple

ENDED_WELL = ("success", "skipped", "neutral")
# GitHub may name the pull request of a new commit some seconds late.
LOOKS = 6
PAUSE_S = 10
RECORD = "before-pr"
RECORD_X86_64 = "before-pr-x86_64"

QUERY = """
query($owner: String!, $name: String!, $sha: GitObjectID!) {
  repository(owner: $owner, name: $name) {
    object(oid: $sha) { ... on Commit {
      oid
      tree { oid }
      parents(first: 3) { nodes { oid } }
      associatedPullRequests(first: 20) { totalCount nodes {
        number merged baseRefName headRefOid isCrossRepository
        mergeCommit { oid }
        commits(last: 1) { nodes { commit { oid tree { oid } } } }
        timelineItems(first: 1, itemTypes: [BASE_REF_CHANGED_EVENT, BASE_REF_FORCE_PUSHED_EVENT]) {
          filteredCount nodes { __typename } }
      } }
    } }
  }
}
"""


class Unreadable(Exception):
    """An answer of GitHub that could not be had or read."""


class Proof(NamedTuple):
    """`by` names what proved it, and is empty if nothing did. `partial` is true if
    the owner ran the checks, and not on x86_64, which the programs are used on too."""

    by: str
    why: str
    partial: bool = False


def nothing(why):
    return Proof("", why)


def merged_pull(commit, before):
    """(the pull request whose merge the commit is, None), or (None, why there
    is none): points 1 and 2, and that the base never changed."""
    parents = [parent["oid"] for parent in commit["parents"]["nodes"]]
    if not parents or (before and parents[0] != before):
        return None, "the push holds more than the merge of one pull request"
    pulls = commit["associatedPullRequests"]
    if pulls["totalCount"] > len(pulls["nodes"]):
        return None, "more pull requests name the commit than were read"
    ours = [
        pull
        for pull in pulls["nodes"]
        if pull["merged"] is True and pull["baseRefName"] == "main" and (pull["mergeCommit"] or {}).get("oid") == commit["oid"]
    ]
    if len(ours) != 1:
        return None, "the commit is not the merge of one pull request into main"
    pull = ours[0]
    named, head = f"PR #{pull['number']}", pull["headRefOid"]
    if pull["isCrossRepository"] is not False:
        return None, f"{named} comes from a fork"
    if pull["timelineItems"]["filteredCount"] != 0 or pull["timelineItems"]["nodes"] != []:
        return None, f"the base of {named} was changed, so its checks may have run on another tree"
    last = pull["commits"]["nodes"][0]["commit"]
    if last["oid"] != head:
        return None, f"the head of {named} is not its last commit"
    if len(parents) > 2 or (len(parents) == 2 and parents[1] != head):
        return None, f"the commit merges something else than the head of {named}"
    if last["tree"]["oid"] != commit["tree"]["oid"]:
        return None, f"the tree is not that of {named}, head {head}"
    return pull, None


def newest(check_runs):
    """The newest run of each check, by the app and the name."""
    found = {}
    for run in check_runs:
        key = ((run.get("app") or {}).get("id"), run["name"])
        if key not in found or run["id"] > found[key]["id"]:
            found[key] = run
    return found


def state(run):
    return run.get("conclusion") or run.get("status") or "unknown"


def required_problem(required, runs):
    """Why the required checks have not all passed, or None. `required` are
    pairs of a name and the id of an app."""
    if not required:
        return "the rules of main require no check"
    for name, app in required:
        named = [run for (by, what), run in runs.items() if what == name and app in (None, by)]
        if len(named) != 1:
            return f"the required check {name!r} has {len(named)} results"
        if state(named[0]) != "success":
            return f"the required check {name!r} is {state(named[0])}"
    return None


def checks_problem(required, check_runs):
    """Why the checks of a head prove nothing, or None: points 4 and 5."""
    runs = newest(check_runs)
    if problem := required_problem(required, runs):
        return problem
    for (_, name), run in sorted(runs.items(), key=lambda item: item[0][1]):
        if run.get("status") != "completed" or run.get("conclusion") not in ENDED_WELL:
            return f"the check {name!r} is {state(run)}"
    return None


def is_recorded(statuses, owner, name=RECORD):
    """Whether the newest record of that name on a commit is a success that the owner
    made. GitHub gives the newest first."""
    for status in statuses:
        if status["context"] == name and (status.get("creator") or {}).get("login") == owner:
            return status["state"] == "success"
    return False


def judge(github, commit, before):
    if not commit or not commit.get("oid"):
        return nothing("GitHub does not know the commit")
    pull, why = merged_pull(commit, before)
    if pull is None:
        return nothing(why)
    head = pull["headRefOid"]
    by = f"PR #{pull['number']}, head {head}"
    held = github.compare(commit["parents"]["nodes"][0]["oid"], head)
    if held["behind_by"] != 0 or held["status"] not in ("ahead", "identical"):
        return nothing(f"{by}, did not hold the commit of main before it, so its checks ran on another tree")
    statuses = github.statuses(head)
    if is_recorded(statuses, github.owner):
        is_partial = not is_recorded(statuses, github.owner, RECORD_X86_64)
        return Proof(by, "its owner ran the checks before the push", is_partial)
    if problem := checks_problem(github.required(), github.check_runs(head)):
        return nothing(f"{by}: {problem}")
    return Proof(by, "every check passed there")


class GitHub:
    """What the rule reads, through gh."""

    def __init__(self, repo, run=subprocess.run, sleep=time.sleep):
        self.repo, self.run, self.sleep = repo, run, sleep
        self.owner = repo.partition("/")[0]

    def gh(self, *args):
        try:
            done = self.run(["gh", "api", *args], capture_output=True, text=True, timeout=60, check=False)
        except (OSError, subprocess.TimeoutExpired) as error:
            raise Unreadable(str(error)) from error
        if done.returncode != 0:
            raise Unreadable((done.stderr or "").strip() or f"gh ended with {done.returncode}")
        try:
            return json.loads(done.stdout)
        except ValueError as error:
            raise Unreadable("the answer is no JSON") from error

    def commit(self, sha):
        name = self.repo.partition("/")[2]
        answer = self.gh("graphql", "-f", f"query={QUERY}", "-f", f"owner={self.owner}", "-f", f"name={name}", "-f", f"sha={sha}")
        if answer.get("errors"):
            raise Unreadable(str(answer["errors"][0].get("message")))
        return answer["data"]["repository"]["object"]

    def compare(self, base, head):
        return self.gh(f"repos/{self.repo}/compare/{base}...{head}?per_page=1")

    def required(self):
        rules = self.gh(f"repos/{self.repo}/rules/branches/main?per_page=100")
        return [
            (check["context"], check.get("integration_id"))
            for rule in rules
            if rule["type"] == "required_status_checks"
            for check in rule["parameters"]["required_status_checks"]
        ]

    def check_runs(self, sha):
        found, page = [], 1
        while True:
            query = urllib.parse.urlencode({"filter": "latest", "per_page": 100, "page": page})
            answer = self.gh(f"repos/{self.repo}/commits/{sha}/check-runs?{query}")
            found += answer["check_runs"]
            if len(found) >= answer["total_count"]:
                return found
            if not answer["check_runs"]:
                raise Unreadable(f"GitHub gave {len(found)} of {answer['total_count']} checks")
            page += 1

    def statuses(self, sha):
        return self.gh(f"repos/{self.repo}/commits/{sha}/statuses?per_page=100")

    def nights(self, workflow):
        """The newest runs of a workflow on main that no change started."""
        path = f"repos/{self.repo}/actions/workflows/{workflow}/runs?branch=main&per_page=100"
        runs = self.gh(path)["workflow_runs"]
        return [run for run in runs if run["event"] in ("schedule", "workflow_dispatch")]


def prove(github, sha, before=None):
    """The proof of a commit. An answer that cannot be read proves nothing."""
    try:
        for look in range(LOOKS):
            commit = github.commit(sha)
            if not commit or commit["associatedPullRequests"]["nodes"] or look + 1 == LOOKS:
                break
            github.sleep(PAUSE_S)
        return judge(github, commit, before)
    except Unreadable as error:
        return nothing(f"GitHub could not be read: {error}")
    except (KeyError, TypeError, IndexError, AttributeError, ValueError) as error:
        return nothing(f"an answer of GitHub has another form: {type(error).__name__} {error}")


def prove_head(github, sha):
    """The proof of the last commit of a pull request. The record is made just after
    the push, so it is waited for."""
    try:
        for look in range(LOOKS):
            if is_recorded(github.statuses(sha), github.owner):
                return Proof(f"{RECORD}, head {sha}", "its owner ran the checks before the push")
            if look + 1 < LOOKS:
                github.sleep(PAUSE_S)
        return nothing(f"the owner left no record {RECORD!r} on {sha}")
    except Unreadable as error:
        return nothing(f"GitHub could not be read: {error}")
    except (KeyError, TypeError, AttributeError) as error:
        return nothing(f"an answer of GitHub has another form: {type(error).__name__} {error}")


def main(arguments, github=GitHub, out=sys.stdout):
    parser = argparse.ArgumentParser(prog="proven_tree.py")
    parser.add_argument("repo")
    parser.add_argument("sha")
    asked = parser.add_mutually_exclusive_group(required=True)
    asked.add_argument("--before")
    asked.add_argument("--head", action="store_true")
    parser.add_argument("--github-output")
    options = parser.parse_args(arguments)
    there = github(options.repo)
    proof = prove_head(there, options.sha) if options.head else prove(there, options.sha, options.before)
    if options.github_output:
        with open(options.github_output, "a", encoding="utf-8") as file:
            file.write(f"proven={proof.by}\n")
    if proof.by:
        print(f"::notice title=Proven by {proof.by}::The tree of {options.sha} is the one that its checks passed on.", file=out)
    else:
        print(f"Nothing is proven, so everything runs: {proof.why}", file=out)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
