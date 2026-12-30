# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of proven_tree.py and release_gate.py. GitHub is a stand-in, and no test
asks the real one."""

import copy
import datetime
import io
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

sys.dont_write_bytecode = True
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import proven_tree  # noqa: E402
import release_gate  # noqa: E402

MERGE, BEFORE, HEAD, TREE, OTHER = "a" * 40, "b" * 40, "c" * 40, "d" * 40, "e" * 40
ACTIONS, SCANNING = 15368, 57789
BY = f"PR #7, head {HEAD}"
NOW = datetime.datetime(2027, 1, 10, 12, tzinfo=datetime.timezone.utc)


def commit(**changes):
    pull = {
        "number": 7,
        "merged": True,
        "baseRefName": "main",
        "headRefOid": HEAD,
        "isCrossRepository": False,
        "mergeCommit": {"oid": MERGE},
        "commits": {"nodes": [{"commit": {"oid": HEAD, "tree": {"oid": TREE}}}]},
        "timelineItems": {"filteredCount": 0, "nodes": []},
    }
    pulls = {"totalCount": 1, "nodes": [pull]}
    return {"oid": MERGE, "tree": {"oid": TREE}, "parents": {"nodes": [{"oid": BEFORE}]}, "associatedPullRequests": pulls, **changes}


def with_pull(**changes):
    changed = commit()
    changed["associatedPullRequests"]["nodes"][0].update(changes)
    return changed


def check(name, conclusion="success", app=ACTIONS, number=1):
    status = "completed" if conclusion else "in_progress"
    return {"id": number, "name": name, "status": status, "conclusion": conclusion, "app": {"id": app}}


def green(*more, without=()):
    usual = [check("repository"), check("rust"), check("CodeQL", app=SCANNING), check("publish", "skipped")]
    return [one for one in usual if one["name"] not in without] + list(more)


def night(conclusion="success", day=10, number=1, tree=TREE):
    status = "completed" if conclusion else "in_progress"
    return {
        "id": number,
        "status": status,
        "conclusion": conclusion,
        "run_started_at": f"2027-01-{day:02}T02:00:00Z",
        "head_commit": {"tree_id": tree},
        "html_url": f"https://example.com/{number}",
    }


def record(state="success", login="o", context=proven_tree.RECORD):
    return {"context": context, "state": state, "creator": {"login": login}}


class FakeGitHub:
    """The answers of GitHub. An exception among them is raised."""

    owner = "o"

    def __init__(self, commits=None, head=None, main=(), compare=None, required=None, nights=None, statuses=((),)):
        self.records = list(statuses)
        self.commits = list(commits or [commit()])
        self.runs = {HEAD: green() if head is None else head, MERGE: main}
        self.compared = compare or {"status": "ahead", "behind_by": 0}
        self.rules = [("repository", ACTIONS), ("rust", ACTIONS)] if required is None else required
        self.night_runs = nights or {}
        self.slept = []

    @staticmethod
    def give(value):
        if isinstance(value, Exception):
            raise value
        return copy.deepcopy(value)

    def commit(self, _):
        return self.give(self.commits.pop(0) if len(self.commits) > 1 else self.commits[0])

    def compare(self, base, head):
        assert (base, head) == (BEFORE, HEAD), (base, head)
        return self.give(self.compared)

    def required(self):
        return self.give(self.rules)

    def check_runs(self, sha):
        runs = self.runs[sha]
        # A list of lists is one answer after another.
        if runs and isinstance(runs[0], list):
            runs = runs.pop(0) if len(runs) > 1 else runs[0]
        return self.give(runs)

    def statuses(self, sha):
        assert sha == HEAD, sha
        return self.give(self.records.pop(0) if len(self.records) > 1 else self.records[0])

    def nights(self, workflow):
        return self.give(self.night_runs.get(workflow, [night()]))

    def sleep(self, seconds):
        self.slept.append(seconds)


class Rule(unittest.TestCase):
    def refused(self, why, **answers):
        proof = proven_tree.prove(FakeGitHub(**answers), MERGE, BEFORE)
        self.assertEqual(proof.by, "", proof)
        self.assertIn(why, proof.why)

    def test_a_green_head_with_the_same_tree_proves_it(self):
        two_parents = commit(parents={"nodes": [{"oid": BEFORE}, {"oid": HEAD}]})
        for one in [commit(), two_parents]:
            self.assertEqual(proven_tree.prove(FakeGitHub(commits=[one]), MERGE, BEFORE).by, BY)

    def test_another_push_proves_nothing(self):
        self.refused("more than the merge", commits=[commit(parents={"nodes": [{"oid": OTHER}]})])
        self.refused("more than the merge", commits=[commit(parents={"nodes": []})])
        for third in [OTHER, HEAD]:
            parents = {"nodes": [{"oid": BEFORE}, {"oid": OTHER}, {"oid": third}]}
            self.refused("something else", commits=[commit(parents=parents)])
        self.refused("not the merge of one", commits=[commit(associatedPullRequests={"totalCount": 0, "nodes": []})])
        self.refused("than were read", commits=[commit(associatedPullRequests={"totalCount": 21, "nodes": []})])
        self.refused("does not know", commits=[{}])

    def test_another_pull_request_proves_nothing(self):
        for changes in [{"merged": False}, {"baseRefName": "next"}, {"mergeCommit": {"oid": OTHER}}, {"mergeCommit": None}]:
            self.refused("not the merge of one", commits=[with_pull(**changes)])
        self.refused("fork", commits=[with_pull(isCrossRepository=True)])
        self.refused("not its last commit", commits=[with_pull(headRefOid=OTHER)])
        changed = {"filteredCount": 1, "nodes": [{"__typename": "BaseRefChangedEvent"}]}
        self.refused("base of PR #7 was changed", commits=[with_pull(timelineItems=changed)])

    def test_another_tree_proves_nothing(self):
        self.refused("the tree is not that", commits=[commit(tree={"oid": OTHER})])
        for answer in [{"status": "diverged", "behind_by": 1}, {"status": "behind", "behind_by": 0}]:
            self.refused("ran on another tree", compare=answer)

    def test_a_required_check_that_did_not_pass_proves_nothing(self):
        self.refused("'rust' has 0 results", head=green(without=["rust"]))
        self.refused("'rust' has 0 results", head=green(check("rust", app=SCANNING), without=["rust"]))
        for conclusion in ["failure", "skipped", "cancelled", None]:
            self.refused("'rust' is", head=green(check("rust", conclusion), without=["rust"]))
        self.refused("require no check", required=[])

    def test_another_check_that_is_red_or_runs_proves_nothing(self):
        for name, app in [("gate with rtpengine", ACTIONS), ("CodeQL", SCANNING)]:
            for conclusion in ["failure", "cancelled", None]:
                self.refused(f"{name!r} is", head=green(check(name, conclusion, app), without=[name]))

    def test_the_newest_run_of_a_check_counts(self):
        self.refused("'rust' is failure", head=green(check("rust", "failure", number=2)))
        again = green(check("rust", "failure", number=0))
        self.assertEqual(proven_tree.prove(FakeGitHub(head=again), MERGE, BEFORE).by, BY)

    def test_the_record_of_the_owner_stands_for_the_checks(self):
        proof = proven_tree.prove(FakeGitHub(head=[], statuses=[[record()]]), MERGE, BEFORE)
        self.assertEqual((proof.by, proof.partial), (BY, True))
        both = [record(), record(context=proven_tree.RECORD_X86_64)]
        proof = proven_tree.prove(FakeGitHub(head=[], statuses=[both]), MERGE, BEFORE)
        self.assertEqual((proof.by, proof.partial), (BY, False))
        self.refused("the tree is not that", commits=[commit(tree={"oid": OTHER})], statuses=[[record()]])
        self.refused("ran on another tree", compare={"status": "diverged", "behind_by": 1}, statuses=[[record()]])

    def test_another_record_does_not(self):
        for statuses in [
            [],
            [record(login="somebody")],
            [record(context="other")],
            [record(context=proven_tree.RECORD_X86_64)],
            [record("pending")],
            [record("failure"), record()],
            [{**record(), "creator": None}],
        ]:
            with self.subTest(statuses=statuses):
                self.refused("'repository' has 0 results", head=[], statuses=[statuses])
                self.assertEqual(proven_tree.prove_head(FakeGitHub(statuses=[statuses]), HEAD).by, "")
        self.refused("HTTP 502", statuses=[proven_tree.Unreadable("HTTP 502")])

    def test_a_head_waits_for_its_record(self):
        github = FakeGitHub(statuses=[[], [], [record()]])
        self.assertEqual(proven_tree.prove_head(github, HEAD).by, f"before-pr, head {HEAD}")
        self.assertEqual(len(github.slept), 2)
        github = FakeGitHub()
        self.assertIn("left no record", proven_tree.prove_head(github, HEAD).why)
        self.assertEqual(len(github.slept), proven_tree.LOOKS - 1, "then it gives up")
        for answer in [proven_tree.Unreadable("HTTP 502"), [{}]]:
            self.assertEqual(proven_tree.prove_head(FakeGitHub(statuses=[answer]), HEAD).by, "")

    def test_an_answer_that_cannot_be_read_proves_nothing(self):
        gone = proven_tree.Unreadable("HTTP 502")
        self.refused("HTTP 502", commits=[gone])
        self.refused("HTTP 502", compare=gone)
        self.refused("HTTP 502", required=gone)
        self.refused("another form", commits=[{"oid": MERGE}])
        self.refused("another form", head=[{}])

    def test_a_pull_request_that_is_named_late_is_waited_for(self):
        late = commit(associatedPullRequests={"totalCount": 0, "nodes": []})
        github = FakeGitHub(commits=[late, late, commit()])
        self.assertEqual(proven_tree.prove(github, MERGE, BEFORE).by, BY)
        self.assertEqual(len(github.slept), 2)
        github = FakeGitHub(commits=[late])
        self.assertEqual(proven_tree.prove(github, MERGE, BEFORE).by, "")
        self.assertEqual(len(github.slept), proven_tree.LOOKS - 1, "then it gives up")

    def test_the_output_is_empty_if_nothing_is_proven(self):
        for head, expected in [(green(), f"proven={BY}\n"), ([], "proven=\n")]:
            with tempfile.NamedTemporaryFile("r", encoding="utf-8") as file:
                arguments = ["o/r", MERGE, "--before", BEFORE, "--github-output", file.name]
                done = proven_tree.main(arguments, github=lambda _, head=head: FakeGitHub(head=head), out=io.StringIO())
                self.assertEqual((done, file.read()), (0, expected))


class Reads(unittest.TestCase):
    def github(self, *answers):
        todo = list(answers)
        self.asked = []

        def run(command, **_):
            self.asked.append(command[-1])
            answer = todo.pop(0)
            if isinstance(answer, str):
                return subprocess.CompletedProcess(command, 1, "", answer)
            return subprocess.CompletedProcess(command, 0, json.dumps(answer), "")

        return proven_tree.GitHub("o/r", run=run)

    def test_all_pages_are_read(self):
        github = self.github({"total_count": 3, "check_runs": [1, 2]}, {"total_count": 3, "check_runs": [3]})
        self.assertEqual(github.check_runs(HEAD), [1, 2, 3])
        self.assertIn("page=2", self.asked[1])
        github = self.github({"total_count": 3, "check_runs": [1]}, {"total_count": 3, "check_runs": []})
        self.assertRaises(proven_tree.Unreadable, github.check_runs, HEAD)

    def test_a_failure_is_no_answer(self):
        self.assertRaises(proven_tree.Unreadable, self.github("HTTP 404").compare, BEFORE, HEAD)
        errors = {"errors": [{"message": "no"}], "data": None}
        self.assertRaises(proven_tree.Unreadable, self.github(errors).commit, MERGE)

    def test_required_checks_have_their_app(self):
        checks = {"required_status_checks": [{"context": "rust", "integration_id": 1}, {"context": "x"}]}
        rules = [{"type": "deletion"}, {"type": "required_status_checks", "parameters": checks}]
        self.assertEqual(self.github(rules).required(), [("rust", 1), ("x", None)])

    def test_a_push_is_no_night(self):
        runs = [{"event": event} for event in ["push", "schedule", "pull_request", "workflow_dispatch"]]
        found = self.github({"workflow_runs": runs}).nights("ci.yml")
        self.assertEqual([run["event"] for run in found], ["schedule", "workflow_dispatch"])


class Gate(unittest.TestCase):
    def gate(self, github, max_wait=100):
        out, err = io.StringIO(), io.StringIO()
        clock = lambda: sum(github.slept)  # noqa: E731
        arguments = ["o/r", MERGE, "--max-wait", str(max_wait)]
        done = release_gate.main(arguments, github=lambda _: github, clock=clock, now=NOW, out=out, err=err)
        return done, out.getvalue() + err.getvalue()

    def test_a_proven_tree_is_released(self):
        done, said = self.gate(FakeGitHub())
        self.assertEqual(done, 0, said)
        self.assertIn(BY, said)

    def test_an_unproven_tree_needs_the_checks_on_the_commit(self):
        done, said = self.gate(FakeGitHub(head=[], main=[check("repository"), check("rust")]))
        self.assertEqual(done, 0, said)
        for conclusion in ["failure", "skipped"]:
            github = FakeGitHub(head=[], main=[check("repository"), check("rust", conclusion)])
            done, said = self.gate(github)
            self.assertEqual((done, github.slept), (1, []), said)
            self.assertIn(f"'rust' is {conclusion}", said)

    def test_a_tree_that_the_owner_checked_needs_x86_64_too_or_a_run_on_github(self):
        skipped = [check("repository", "skipped"), check("rust", "skipped")]
        for state, expected in [("success", 0), ("failure", 1)]:
            both = [record(), record(state, context=proven_tree.RECORD_X86_64)]
            done, said = self.gate(FakeGitHub(statuses=[both], main=skipped))
            self.assertEqual(done, expected, said)
        done, said = self.gate(FakeGitHub(statuses=[[record()]], main=skipped))
        self.assertEqual(done, 1, said)
        self.assertIn("was not checked on x86_64", said)
        self.assertIn("gh workflow run ci.yml --ref main", said)
        by_hand = [check("repository", number=2), check("rust", number=2)]
        done, said = self.gate(FakeGitHub(statuses=[[record()]], main=skipped + by_hand))
        self.assertEqual(done, 0, said)

    def test_it_waits_for_a_check_that_runs_and_not_for_ever(self):
        running, ended = [check("repository"), check("rust", None)], [check("repository"), check("rust")]
        github = FakeGitHub(head=[], main=[running, running, ended])
        self.assertEqual(self.gate(github)[0], 0)
        self.assertEqual(len(github.slept), 2)
        github = FakeGitHub(head=[], main=running)
        self.assertEqual(self.gate(github)[0], 1)
        self.assertEqual(len(github.slept), 2)

    def test_a_red_missing_or_old_night_stops_a_release(self):
        for runs, why in [
            ([night("failure")], "ended with failure"),
            ([night("success", 9, 1), night("cancelled", 10, 2)], "ended with cancelled"),
            ([], "has not run"),
            ([night(None)], "has not run"),
            ([night(day=1)], "9 days ago"),
            ([night(tree=OTHER)], "was not on what is released"),
            ([night("success", 9, 1), night("success", 10, 2, tree=OTHER)], "was not on what is released"),
            ([{**night(), "head_commit": None}], "could not be read"),
            (proven_tree.Unreadable("HTTP 502"), "HTTP 502"),
        ]:
            done, said = self.gate(FakeGitHub(nights={"recorder.yml": runs}))
            self.assertEqual(done, 1, said)
            self.assertIn(why, said)
            self.assertIn("gh workflow run recorder.yml --ref main", said)

    def test_without_the_tree_of_the_commit_nothing_is_released(self):
        done, said = self.gate(FakeGitHub(commits=[proven_tree.Unreadable("HTTP 502")], main=green()))
        self.assertEqual(done, 1, said)
        self.assertIn("could not be read: HTTP 502", said)

    def test_a_later_run_by_hand_clears_a_red_night(self):
        runs = [night("failure", 9, 1), night("success", 10, 2), night(None, 10, 3)]
        self.assertEqual(self.gate(FakeGitHub(nights={"recorder.yml": runs}))[0], 0)

    def test_each_nightly_workflow_runs_at_night_and_by_hand(self):
        for workflow in release_gate.NIGHTS:
            text = (HERE.parent / ".github/workflows" / workflow).read_text(encoding="utf-8")
            triggers = text.split("\non:\n", 1)[1].split("\npermissions:", 1)[0]
            with self.subTest(workflow=workflow):
                self.assertRegex(triggers, r"cron: '\d+ \d+ \* \* \*'")
                self.assertIn("workflow_dispatch:", triggers)


if __name__ == "__main__":
    unittest.main()
