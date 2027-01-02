# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of examples/consent_bot.py: each course of a call, against a real server.

  test_consent_bot.py PROGRAMS [TEST...]     PROGRAMS is the directory with consent-server
                                             and consent-client
"""

import asyncio
import importlib.util
import json
import os
import pathlib
import signal
import socket
import subprocess
import sys
import tempfile
import time
import unittest
import unittest.mock

PATH = pathlib.Path(__file__).resolve().parent.parent / "examples/consent_bot.py"
SPEC = importlib.util.spec_from_file_location("consent_bot", PATH)
bot = importlib.util.module_from_spec(SPEC)
sys.modules["consent_bot"] = bot
SPEC.loader.exec_module(bot)

PROGRAMS = None
AGE_S = 8  # of a yes to `short`, so that a test of its end does not take a minute
SAYS = "May we do this? Press 1 or say yes, or press 2 or say no. With star you stop it at any time."
ASSIST = bot.Text("assist-en", 1, "en", "assist", SAYS)
RECORD = bot.Text("record-en", 1, "en", "record", SAYS)
SHORT = bot.Text("short-en", 1, "en", "short")
RULES = f"""version = 1
[purpose.assist]
about = "participant"
[purpose.record]
about = "participant"
[purpose.transcribe]
about = "participant"
[purpose.short]
about = "participant"
max_age_s = {AGE_S}
[[prompt]]
id = "assist-en"
version = 1
purposes = ["assist"]
[[prompt]]
id = "record-en"
version = 1
purposes = ["record"]
[[prompt]]
id = "transcribe-en"
version = 1
purposes = ["transcribe"]
[[prompt]]
id = "short-en"
version = 1
purposes = ["short"]
[keep]
call_days = 30
record_days = 365
"""


class Trial:
    """A server with TLS in a folder of its own."""

    def __init__(self, folder):
        self.folder, self.process = pathlib.Path(folder), None
        with socket.socket() as free:
            free.bind(("127.0.0.1", 0))
            self.port = free.getsockname()[1]
        self.url = f"https://localhost:{self.port}"
        os.umask(0o077)
        self.run("consent-server", "cert", "create", "--name", "localhost", "--dir", "tls")
        self.run("consent-server", "init", "--data", "data", "--stop-log", "stop-log")
        (self.folder / "rules.toml").write_text(RULES, encoding="utf-8")
        for name, *rights in (("phone", "evidence"), ("recorder", "ask", "record")):
            rights = [word for right in rights for word in ("--right", right)]
            token = self.run("consent-server", "token", "create", "--tokens", "tokens.toml", "--name", name, *rights)
            (self.folder / f"{name}.token").write_text(token, encoding="ascii")

    def run(self, program, *options, good=(0,)):
        done = subprocess.run([PROGRAMS / program, *options], cwd=self.folder, capture_output=True, text=True, check=False)
        if done.returncode not in good:
            raise AssertionError(f"{program} {options}: {done.stderr}")
        return done.stdout

    def start(self):
        log = self.folder / "server.log"
        with open(log, "w", encoding="utf-8") as out:
            options = "serve --data data --stop-log stop-log --rules rules.toml --tokens tokens.toml --tls-cert tls/cert.pem --tls-key tls/key.pem --allow-stop-log-on-same-volume"
            self.process = subprocess.Popen([PROGRAMS / "consent-server", *options.split(), "--listen", f"127.0.0.1:{self.port}"], cwd=self.folder, stderr=out)
        end = time.monotonic() + 60
        while "consent-server: ready\n" not in log.read_text(encoding="utf-8"):
            if self.process.poll() is not None or time.monotonic() > end:
                raise AssertionError(log.read_text(encoding="utf-8"))
            time.sleep(0.05)

    def stop(self):
        self.process.terminate()
        self.process.wait()

    def may(self, call, purpose):
        """What the server itself says: True, or the reasons of the no."""
        options = ["--url", self.url, "--ca", "tls/ca.pem", "--token-file", "recorder.token"]
        answer = json.loads(self.run("consent-client", "ask", *options, "--session", call.session, "--purpose", purpose, good=(0, 1)))
        return answer["allow"] or [one["code"] for one in answer["reasons"]]


class Courses(unittest.IsolatedAsyncioTestCase):
    @classmethod
    def setUpClass(cls):
        cls.place = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.place.cleanup)
        cls.trial = Trial(cls.place.name)
        cls.trial.start()
        cls.addClassCleanup(cls.trial.stop)

    def setUp(self):
        outbox = tempfile.TemporaryDirectory(dir=self.place.name)
        self.addCleanup(outbox.cleanup)
        folder = self.trial.folder
        self.server = bot.Server(self.trial.url, folder / "phone.token", folder / "recorder.token", outbox.name, ca=folder / "tls/ca.pem", program=PROGRAMS / "consent-client")
        self.changes, self.played = [], []

    async def call(self, *lines, begun=True, **options):
        call = bot.Call(self.server, on_change=lambda *change: self.changes.append(change), **options)
        self.addAsyncCleanup(call.end)
        self.assertIs(await call.begin(lines or ["caller"]), begun)
        return call

    async def ask(self, call, text, *then, line="caller", took=0.0, **options):
        """Asks, and does `then`, one thing each time that the text was played."""
        then = list(then)

        async def play():
            self.played.append("begun")
            await asyncio.sleep(took)
            self.played.append("whole")
            if then:
                asyncio.get_running_loop().call_soon(then.pop(0))

        return await call.ask(line, text, play, **{"wait_s": 0.3, **options})

    async def agreed(self, call, *texts, line="caller"):
        for text in texts:
            self.assertEqual(await self.ask(call, text, lambda: call.key(line, "1"), line=line), "yes")

    async def until(self, what, seconds=10):
        end = time.monotonic() + seconds
        while not what():
            self.assertLess(time.monotonic(), end, "it did not happen")
            await asyncio.sleep(0.02)

    def waiting(self):
        return list(pathlib.Path(self.server.outbox).glob("*.json"))

    # The question

    async def test_silence_is_asked_once_more_and_is_no_yes(self):
        call = await self.call()
        self.assertEqual(await self.ask(call, RECORD), "unclear")
        self.assertEqual(self.played.count("whole"), 2)
        self.assertFalse(call.may("record"))
        self.assertEqual(self.trial.may(call, "record"), ["no-record"])

    async def test_the_key_for_yes_opens_only_what_was_asked_for(self):
        call = await self.call()
        self.assertEqual(await self.ask(call, ASSIST, lambda: call.key("caller", "1")), "yes")
        self.assertTrue(call.may("assist"))
        self.assertFalse(call.may("record"))
        self.assertRegex(call.reference("caller"), r"^\d{10}$")
        self.assertEqual(self.changes, [("assist", True)])

    async def test_the_key_for_no_leaves_the_other_yes(self):
        call = await self.call()
        await self.agreed(call, ASSIST)
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "2")), "no")
        self.assertTrue(call.may("assist"))
        self.assertFalse(call.may("record"))
        await call.delivered()
        self.assertEqual(self.trial.may(call, "record"), ["refused"])
        self.assertIs(self.trial.may(call, "assist"), True)

    async def test_a_yes_needs_the_whole_text_and_a_no_does_not(self):
        call = await self.call()
        loop = asyncio.get_running_loop()
        loop.call_later(0.1, call.key, "caller", "1")
        self.assertEqual(await self.ask(call, RECORD, took=0.3), "unclear")
        self.played.clear()
        loop.call_later(0.1, call.key, "caller", "2")
        self.assertEqual(await self.ask(call, RECORD, took=5), "no")
        self.assertEqual(self.played, ["begun"])

    async def test_whoever_has_heard_the_text_can_answer_while_it_is_played_again(self):
        call = await self.call()
        asyncio.get_running_loop().call_later(0.8, call.key, "caller", "1")
        self.assertEqual(await self.ask(call, RECORD, took=0.3, wait_s=0.3), "yes")
        self.assertEqual(self.played, ["begun", "whole", "begun"])

    async def test_another_key_and_a_key_without_a_question_are_no_yes(self):
        call = await self.call()
        call.key("caller", "1")
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "7"), lambda: call.key("stranger", "1")), "unclear")
        call.key("caller", "1")
        await asyncio.sleep(0.3)
        self.assertFalse(call.may("record"))

    async def say(self, call, text, words, after_s=0.6):
        """Asks once, and says this some time after the text."""
        loop = asyncio.get_running_loop()
        return await self.ask(call, text, lambda: loop.call_later(after_s, call.heard, "caller", words, 0), tries=1, wait_s=after_s + 0.2)

    async def test_only_a_whole_answer_of_the_list_is_a_spoken_yes(self):
        call = await self.call(yes_by_word=True)
        for words in ("sure go ahead", "yes but wait", "yesterday", "ja", ""):
            self.assertEqual(await self.say(call, RECORD, words), "unclear", words)
        self.assertEqual(await self.say(call, RECORD, "Yes, please."), "yes")
        self.assertTrue(call.may("record"))

    async def test_a_word_of_no_anywhere_is_a_no(self):
        call = await self.call(yes_by_word=True)
        for words in ("no", "yes no", "sure why not", "I don't want that", "I DON\u2019T"):
            self.assertEqual(await self.say(call, RECORD, words), "no", words)
        german = bot.Text("record-en", 1, "de", "record", "Aufnahme? Ja, nein.")
        self.assertEqual(await self.say(call, german, "nein danke"), "no")

    async def test_a_spoken_yes_has_to_be_switched_on(self):
        call = await self.call()
        self.assertEqual(await self.say(call, RECORD, "yes"), "unclear")
        self.assertEqual(await self.say(call, RECORD, "no"), "no")

    async def test_the_echo_of_the_bot_is_no_answer(self):
        call = await self.call(yes_by_word=True)
        loop = asyncio.get_running_loop()
        for words in ("yes", "no"):
            loop.call_later(0.1, call.heard, "caller", words, 0)  # while the text is played
            self.assertEqual(await self.ask(call, RECORD, took=0.3, tries=1), "unclear")
            self.assertEqual(await self.say(call, RECORD, words, after_s=0.3), "unclear")
            # It is recognised late, and began too early.
            self.assertEqual(await self.ask(call, RECORD, lambda: loop.call_later(0.8, call.heard, "caller", words, 0.5), tries=1, wait_s=1), "unclear")

        def another_sound():
            sound = call.playing()
            sound.__enter__()
            loop.call_later(0.7, call.heard, "caller", "yes", 0)
            loop.call_later(0.8, sound.__exit__, None, None, None)

        self.assertEqual(await self.ask(call, RECORD, another_sound, tries=1, wait_s=1), "unclear")

    async def test_with_two_in_the_call_a_spoken_yes_is_none_and_a_no_is_one(self):
        call = await self.call("caller", "colleague", yes_by_word=True)
        self.assertEqual(await self.say(call, RECORD, "yes"), "unclear")
        self.assertEqual(await self.say(call, RECORD, "no"), "no")
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "yes")

    async def test_a_text_that_ends_with_a_yes_is_refused(self):
        call = await self.call(yes_by_word=True)
        for says in ("", "If you agree, say yes.", "Press 2 for no. Or say: I agree!"):
            with self.assertRaises(ValueError):
                await self.ask(call, bot.Text("record-en", 1, "en", "record", says))

    async def test_keys_of_another_menu_are_not_taken(self):
        call = await self.call()
        self.assertEqual([call.key("caller", digit) for digit in "12#"], [False] * 3)
        await self.agreed(call, ASSIST)
        self.assertEqual([call.key("caller", digit) for digit in "12"], [False] * 2)
        self.assertTrue(call.may("assist"))
        self.assertTrue(call.key("caller", "*"))
        self.assertFalse(call.may("assist"))

    # Later in the call

    async def test_a_later_no_works_at_once_and_for_everything(self):
        call = await self.call()
        await self.agreed(call, ASSIST, RECORD)
        call.key("caller", "*")
        self.assertFalse(call.may("assist") or call.may("record"))
        await call.delivered()
        self.assertEqual(self.trial.may(call, "assist"), ["refused"])
        self.assertEqual(self.trial.may(call, "record"), ["refused"])
        self.assertEqual(self.changes[-2:], [("assist", False), ("record", False)])
        await self.agreed(call, ASSIST)
        self.assertTrue(call.may("assist"))
        self.assertFalse(call.may("record"))

    async def test_stop_recording_ends_what_is_made_from_it_and_the_bot_still_hears(self):
        call = await self.call()
        await self.agreed(call, ASSIST, RECORD, bot.Text("transcribe-en", 1, "en", "transcribe"))
        self.assertTrue(call.may("transcribe"))
        call.heard("caller", "no, on Tuesday", 1)
        self.assertTrue(call.may("record"))
        call.heard("caller", "Could you please stop recording now?", 1)
        self.assertFalse(call.may("record") or call.may("transcribe"))
        self.assertTrue(call.may("assist"))
        await call.delivered()
        self.assertIs(self.trial.may(call, "assist"), True)
        self.assertIsNot(self.trial.may(call, "transcribe"), True)

    async def test_a_no_right_after_the_yes_wins(self):
        call = await self.call()

        def both():
            call.key("caller", "1")
            asyncio.get_running_loop().call_later(0.01, call.key, "caller", "2")

        self.assertNotEqual(await self.ask(call, RECORD, both), "yes")
        await call.delivered()
        await asyncio.sleep(0.5)
        self.assertFalse(call.may("record"))
        self.assertNotIn(("record", True), self.changes)
        self.assertEqual(self.trial.may(call, "record"), ["refused"])

    async def test_a_no_while_the_yes_is_fetched_wins(self):
        call = await self.call()
        fetch = bot.Held.start

        async def start(*what):
            held = await fetch(*what)
            call.key("caller", "*")
            return held

        with unittest.mock.patch.object(bot.Held, "start", start):
            self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "no")
        self.assertFalse(call.may("record"))
        self.assertEqual(self.changes, [])

    # Who is there

    async def test_somebody_who_joins_shuts_it_until_they_agree(self):
        call = await self.call()
        await self.agreed(call, ASSIST, RECORD)
        call.joins("colleague")
        self.assertFalse(call.may("assist") or call.may("record"))
        await self.agreed(call, ASSIST, line="colleague")
        self.assertTrue(call.may("assist"))
        self.assertFalse(call.may("record"))
        self.assertEqual(self.trial.may(call, "record"), ["no-record"])
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("colleague", "2"), line="colleague"), "no")
        self.assertFalse(call.may("record"))

    async def test_nothing_opens_before_the_server_knows_who_joined(self):
        call = await self.call()
        await self.agreed(call, RECORD)
        with unittest.mock.patch.object(self.server, "post", side_effect=bot.Failed("no answer")):
            call.joins("colleague")
            self.assertIs(self.trial.may(call, "record"), True)
            self.assertFalse(await call.look("record"))
            self.assertFalse(call.may("record"))
        await call.delivered()
        self.assertEqual(self.trial.may(call, "record"), ["no-record"])

    async def test_a_name_that_joins_twice_shuts_it_for_good(self):
        call = await self.call()
        await self.agreed(call, RECORD)
        with self.assertRaises(ValueError):
            call.joins("caller")
        self.assertFalse(call.may("record"))
        self.assertFalse(await call.look("record"))

    async def test_it_opens_again_when_whoever_did_not_answer_has_left(self):
        call = await self.call()
        await self.agreed(call, ASSIST, RECORD)
        call.joins("colleague")
        call.leaves("colleague")
        await self.until(lambda: call.may("record"))
        # For every use but the recording the server wants an answer of those who left too.
        self.assertEqual(self.trial.may(call, "assist"), ["no-record"])
        self.assertFalse(call.may("assist"))

    async def test_what_happens_before_the_call_is_on_file_is_reported(self):
        call = bot.Call(self.server)
        self.addAsyncCleanup(call.end)
        begun = asyncio.ensure_future(call.begin(["caller"]))
        await asyncio.sleep(0)
        call.joins("colleague")
        self.assertTrue(await begun)
        await self.agreed(call, RECORD)
        self.assertEqual(self.trial.may(call, "record"), ["no-record"])
        self.assertFalse(call.may("record"))

    async def test_a_program_that_joins_changes_nothing(self):
        call = await self.call()
        await self.agreed(call, ASSIST)
        call.joins("recorder", "machine")
        self.assertTrue(call.may("assist"))
        await call.delivered()
        self.assertIs(self.trial.may(call, "assist"), True)

    async def test_an_unknown_line_has_to_become_a_person_first(self):
        call = await self.call()
        await self.agreed(call, ASSIST)
        call.joins("dialled", "unknown")
        await call.delivered()
        self.assertEqual(self.trial.may(call, "assist"), ["parties-not-known"])
        call.known("dialled", "machine")
        await self.until(lambda: call.may("assist"))

    async def test_two_in_the_call_have_to_agree(self):
        call = await self.call("caller", "other")
        await self.agreed(call, ASSIST)
        self.assertFalse(call.may("assist"))
        await self.agreed(call, ASSIST, line="other")
        self.assertTrue(call.may("assist"))

    async def test_the_end_shuts_it(self):
        call = await self.call()
        await self.agreed(call, ASSIST)
        await call.end()
        self.assertFalse(call.may("assist"))
        self.assertEqual(self.waiting(), [])
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "not-noted")

    async def test_handing_over_shuts_it_and_leaves_the_call_open(self):
        call = await self.call()
        await self.agreed(call, ASSIST)
        session = await call.hand_over()
        self.assertEqual(session, call.session)
        self.assertFalse(call.may("assist"))
        self.assertIs(self.trial.may(call, "assist"), True)  # for whoever goes on with the call

    # The server does not answer

    async def test_without_a_server_nothing_is_asked_and_nothing_opens(self):
        self.trial.stop()
        try:
            call = await self.call(begun=False)
            self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "not-noted")
            self.assertEqual(self.played, [])
            call.joins("colleague")
            call.key("caller", "*")
        finally:
            self.trial.start()
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "not-noted")
        self.assertFalse(call.may("record"))

    async def test_a_yes_that_does_not_arrive_in_time_is_none(self):
        call = await self.call()
        self.trial.stop()
        try:
            begin = time.monotonic()
            self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "not-noted")
            self.assertLess(time.monotonic() - begin, 11)
        finally:
            self.trial.start()
        self.assertEqual(self.trial.may(call, "record"), ["no-record"])
        self.assertFalse(call.may("record"))

    async def test_a_yes_arrives_when_the_server_is_back_in_time(self):
        call = await self.call()
        self.trial.stop()
        back = asyncio.create_task(asyncio.to_thread(lambda: (time.sleep(2), self.trial.start())))
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "yes")
        await back
        self.assertTrue(call.may("record"))

    async def test_without_the_server_it_shuts_when_the_last_yes_ends(self):
        call = await self.call()
        await self.agreed(call, SHORT)
        begin = time.monotonic()
        self.trial.stop()
        try:
            self.assertTrue(call.may("short"))
            await self.until(lambda: not call.may("short"), AGE_S + 1)
            self.assertLess(time.monotonic() - begin, AGE_S)
            await self.until(lambda: self.changes[-1] == ("short", False), 1)
        finally:
            self.trial.start()

    async def test_a_yes_goes_on_as_long_as_the_server_says_so(self):
        call = await self.call()
        await self.agreed(call, SHORT)
        await asyncio.sleep(AGE_S + 2)
        self.assertTrue(call.may("short"))

    async def test_a_no_without_the_server_works_at_once_and_arrives_later(self):
        call = await self.call()
        await self.agreed(call, RECORD)
        self.trial.stop()
        try:
            call.key("caller", "*")
            self.assertFalse(call.may("record"))
            [file] = self.waiting()
            self.assertEqual(file.stat().st_mode & 0o777, 0o600)
            self.assertEqual(sorted(json.loads(file.read_text())["body"]), ["answers", "at", "by", "party"])
            self.assertEqual(json.loads(file.read_text())["url"], self.trial.url)
            self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "not-noted")
        finally:
            self.trial.start()
        await call.delivered()
        self.assertEqual(self.waiting(), [])
        self.assertEqual(self.trial.may(call, "record"), ["refused"])

    async def test_a_no_works_and_arrives_if_it_cannot_be_written_down(self):
        call = await self.call()
        await self.agreed(call, RECORD)
        self.server.outbox = self.trial.folder / "rules.toml"  # no folder can be made here
        call.key("caller", "*")
        self.assertFalse(call.may("record"))
        await call.delivered()
        self.assertEqual(self.trial.may(call, "record"), ["refused"])

    async def test_the_next_call_sends_what_an_earlier_one_left(self):
        call = await self.call()
        await self.agreed(call, RECORD)
        self.trial.stop()
        try:
            call.key("caller", "*")
            await call.end(wait_s=0.5)
            self.assertEqual(len(self.waiting()), 2)
        finally:
            self.trial.start()
        self.assertIs(self.trial.may(call, "record"), True)
        await self.call()
        await self.until(lambda: not self.waiting())
        self.assertEqual(self.trial.may(call, "record"), ["refused"])

    async def test_a_bad_file_and_one_for_another_server_stop_no_other_no(self):
        call = await self.call()
        await self.agreed(call, RECORD)
        outbox = pathlib.Path(self.server.outbox)
        (outbox / "0.json").write_text("")
        (outbox / "1.json").write_text('{"url": "https://other.example.com", "path": "/v1/sessions/x/evidence", "body": {"answers": {}}}')
        self.trial.stop()
        try:
            call.key("caller", "*")
            await call.end(wait_s=0.5)
        finally:
            self.trial.start()
        self.assertEqual(await self.server.send_rest(), 1)
        self.assertEqual(sorted(one.name for one in outbox.iterdir()), ["0.json.bad", "1.json"])
        self.assertEqual(self.trial.may(call, "record"), ["refused"])

    async def test_a_no_that_is_refused_is_kept(self):
        call = await self.call()
        call.session = "ses_" + "A" * 22  # the server does not know it
        with self.assertLogs("consent_bot", "ERROR") as log:
            call.key("caller", "*")
            call.no("caller", ["record"])
            await call.delivered()
            name = self.server.keep("/v1/sessions/ses_" + "B" * 22 + "/evidence", {"party": 0, "answers": {"record": False}})
            self.server.being_sent.discard(name)
            self.assertEqual(await self.server.send_rest(), 0)
        self.assertIn(self.trial.url, log.output[0])
        self.assertEqual(self.waiting(), [])
        kept = list((pathlib.Path(self.server.outbox) / "refused").iterdir())
        self.assertIn("record", json.loads(kept[-1].read_text())["body"]["answers"])
        self.assertEqual(len(kept), 3 if call.purposes else 2)

    async def test_a_yes_needs_an_answer_without_an_error(self):
        program = pathlib.Path(self.server.outbox) / "program"
        program.write_text("#!/bin/sh\necho '{\"session\": \"ses_x\"}'; exit 1\n")
        program.chmod(0o700)
        self.server.program = program
        self.assertEqual(await self.server.post("/v1/x", {}), {"session": "ses_x"})
        with self.assertRaises(bot.Failed):
            await self.server.post("/v1/x", {}, whole=True)
        call = bot.Call(self.server)
        self.assertFalse(await call.begin(["caller"], within=1))

    async def test_the_command_sends_what_was_left(self):
        call = await self.call()
        self.trial.stop()
        try:
            call.key("caller", "*")
            await call.end(wait_s=0.5)
            self.assertEqual(self.send(), 1)
            self.assertEqual(len(self.waiting()), 2)
        finally:
            self.trial.start()
        self.assertEqual(self.send(), 0)
        self.assertEqual(self.waiting(), [])
        self.assertEqual(self.trial.may(call, "record"), ["refused"])

    def send(self):
        folder = self.trial.folder
        options = ["--url", self.trial.url, "--ca", folder / "tls/ca.pem", "--token-file", folder / "phone.token", "--program", PROGRAMS / "consent-client"]
        return subprocess.run([sys.executable, PATH, *options, self.server.outbox], stderr=subprocess.DEVNULL, check=False).returncode

    async def test_a_wrong_token_is_no_yes(self):
        call = await self.call()
        self.server.report_token = self.trial.folder / "recorder.token"
        self.assertEqual(await self.ask(call, RECORD, lambda: call.key("caller", "1")), "not-noted")
        self.assertFalse(call.may("record"))

    # Something is killed

    async def test_it_shuts_when_the_program_that_holds_the_yes_is_killed(self):
        call = await self.call()
        await self.agreed(call, ASSIST)
        os.kill(call.held["assist"].process.pid, signal.SIGKILL)
        await self.until(lambda: not call.may("assist"), 1)
        await self.until(lambda: self.changes[-1] == ("assist", False), 1)

    async def test_nothing_holds_a_yes_when_the_bot_is_killed(self):
        folder = self.trial.folder
        code = f"""
import asyncio, sys
sys.path.insert(0, {str(PATH.parent)!r})
import consent_bot as bot
async def main():
    server = bot.Server({self.trial.url!r}, {str(folder / "phone.token")!r}, {str(folder / "recorder.token")!r}, {str(self.server.outbox)!r}, ca={str(folder / "tls/ca.pem")!r}, program={str(PROGRAMS / "consent-client")!r})
    call = bot.Call(server)
    await call.begin(["caller"])
    async def play(): asyncio.get_running_loop().call_soon(call.key, "caller", "1")
    await call.ask("caller", bot.Text("assist-en", 1, "en", "assist"), play)
    print(call.held["assist"].process.pid, call.may("assist"), flush=True)
    await asyncio.sleep(60)
asyncio.run(main())
"""
        with subprocess.Popen([sys.executable, "-c", code], stdout=subprocess.PIPE, text=True) as process:
            pid, may = (await asyncio.to_thread(process.stdout.readline)).split()
            process.kill()
        self.assertEqual(may, "True")
        await self.until(lambda: not pathlib.Path("/proc", pid, "cmdline").exists() or not pathlib.Path("/proc", pid, "cmdline").read_bytes(), 8)


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("usage: test_consent_bot.py PROGRAMS [TEST...]")
    PROGRAMS = pathlib.Path(sys.argv.pop(1)).resolve()
    unittest.main()
