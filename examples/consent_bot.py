#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Asks the people in a call of a voice bot, and says whether the bot may use their voice now.

  server = Server("https://localhost:8445", "phone.token", "recorder.token", "outbox", ca="tls/ca.pem")
  call = Call(server)
  await call.begin(["caller"])
  answer = await call.ask("caller", Text("assist-en", 1, "en", "assist"), play)
  if call.may("assist"): ...    for each piece of sound, before anybody else gets it

  consent_bot.py --url URL --token-file phone.token outbox      sends what did not arrive

It needs Python 3.10 or later, and `consent-client` 0.5 or later for every connection. It knows no
framework for bots: give it the keys and the words, and put `may` in front of whatever gets the voice.

Three rules. The yes is a key, or a whole answer of a fixed list that a recogniser ON THIS MACHINE heard:
never let a model decide it, and give a model no way to `key`, `heard` or `ask`. It may call `no`.
Whatever is no clear yes is a no. And all of it belongs into one event loop.
"""

import argparse
import asyncio
import collections
import contextlib
import dataclasses
import datetime
import json
import logging
import os
import pathlib
import re
import secrets
import sys
import time
import unicodedata

log = logging.getLogger("consent_bot")

YES_WITHIN_S = 8  # the server takes a yes only within 10 seconds after it was said
TIMEOUT_S = 5
AGAIN_S = 1
QUIET_S = 0.5  # after a sound of the bot: what is heard before that can be its echo
MADE_FROM = {"transcribe": "record"}

# yes: only these, as the whole answer. no: anywhere in the answer. stop: anywhere, at any time in the call.
WORDS = {
    "en": {
        "yes": ["yes", "yes please", "i agree", "yes i agree", "yes that is fine", "yes that's fine"],
        "no": ["no", "nope", "not", "don't", "never", "stop"],
        "stop": ["stop recording", "stop the recording", "don't record", "do not record", "no recording"],
    },
    "de": {
        "yes": ["ja", "ja bitte", "ja gerne", "einverstanden", "ja einverstanden", "ich stimme zu", "ja ich stimme zu"],
        "no": ["nein", "nö", "nicht", "kein", "keine", "niemals", "stopp", "stop"],
        "stop": ["aufnahme stoppen", "aufnahme beenden", "nicht aufnehmen", "keine aufnahme"],
    },
    "es": {
        "yes": ["sí", "sí por favor", "estoy de acuerdo", "sí estoy de acuerdo"],
        "no": ["no", "nunca", "tampoco"],
        "stop": ["no grabe", "no graben", "deje de grabar", "pare la grabación", "detenga la grabación"],
    },
    "fr": {
        "yes": ["oui", "oui s'il vous plaît", "d'accord", "oui d'accord", "je suis d'accord", "oui je suis d'accord"],
        "no": ["non", "pas", "jamais"],
        "stop": ["arrêtez l'enregistrement", "arrêtez d'enregistrer", "n'enregistrez pas", "pas d'enregistrement"],
    },
}


@dataclasses.dataclass(frozen=True)
class Text:
    """A question that is played, as the rules of the server name it. It asks for one purpose."""

    id: str
    version: int
    language: str
    purpose: str
    says: str = ""  # its words. A spoken yes needs them


class Failed(Exception):
    """A request without a good answer. `status` is that of the server, or None if it did not answer."""

    def __init__(self, text, status=None, final=False):
        super().__init__(text)
        self.status, self.final = status, final  # final: the same request will never be taken


class Server:
    """Where the server is, and the two tokens: one may only report, and the other one may only ask.

    `outbox` is a folder for what did not arrive yet, such as a no. It names the call, so nobody else may read it.
    """

    def __init__(self, url, report_token, ask_token, outbox, *, ca=None, program="consent-client", options=(), used_by="bot"):
        self.url, self.report_token, self.ask_token, self.outbox = url.rstrip("/"), report_token, ask_token, pathlib.Path(outbox)
        self.ca, self.program, self.options, self.used_by = ca, program, options, used_by
        self.being_sent = set()

    def command(self, what, token):
        ca = ["--ca", str(self.ca)] if self.ca else []
        return [str(self.program), what, "--url", self.url, *ca, "--token-file", str(token), *self.options]

    async def post(self, path, body, within=TIMEOUT_S, *, whole=False):
        """Reports something. The answer, or Failed. With `whole`, all of it has to be taken, as for a yes."""
        command = [*self.command("request", self.report_token), "POST", path, json.dumps(body)]
        try:
            process = await asyncio.create_subprocess_exec(*command, stdin=asyncio.subprocess.DEVNULL, stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE)
        except OSError as error:
            raise Failed(f"{self.program}: {error}") from error
        try:
            answer, text = await asyncio.wait_for(process.communicate(), within)
        except asyncio.TimeoutError as error:
            raise Failed("no answer in time") from error
        finally:
            if process.returncode is None:
                with contextlib.suppress(ProcessLookupError):
                    process.kill()
                await process.wait()
        text = text.decode(errors="replace").strip()
        # A no can count although something else in the report is wrong: then there is an answer too.
        if process.returncode == 0 or (answer.strip() and not whole):
            try:
                return json.loads(answer)
            except ValueError as error:
                raise Failed(f"an answer that is no JSON: {error}") from error
        found = re.search(r"^consent-client: (\d{3}) ", text, re.M)
        status = int(found[1]) if found else None
        raise Failed(text, status, final=status in (400, 404, 409, 413))

    def keep(self, path, body):
        """Writes a report into the outbox. None if that is not possible: then it is sent from memory only."""
        name = self.outbox / f"{time.time_ns()}-{secrets.token_hex(4)}.json"
        try:
            self.outbox.mkdir(mode=0o700, parents=True, exist_ok=True)
            new = os.open(name.with_suffix(".new"), os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            with os.fdopen(new, "w", encoding="utf-8") as file:
                json.dump({"url": self.url, "path": path, "body": body}, file)
            name.with_suffix(".new").rename(name)
        except OSError as error:
            log.error("a report cannot be kept, and is lost if the bot ends before it arrives: %s", error)
            with contextlib.suppress(OSError):
                name.with_suffix(".new").unlink()
            return None
        self.being_sent.add(name)
        return name

    def refused(self, name, body):
        """The server will never take it. A no is kept for somebody who looks: a yes may still stand without it."""
        if "answers" not in body:
            name.unlink(missing_ok=True)
            return
        aside = name.parent / "refused" / name.name
        log.error("A NO WAS REFUSED by %s, and is kept: %s", self.url, aside)
        try:
            aside.parent.mkdir(mode=0o700, exist_ok=True)
            name.rename(aside)
        except OSError as error:  # then it stays where it is
            log.error("%s: %s", name, error)

    async def send_rest(self):
        """Sends what earlier calls left in the outbox, the oldest first. How many are left.

        What is for another server stays, and a file that cannot be read gets the ending `.bad`.
        """
        files = [name for name in sorted(self.outbox.glob("*.json")) if name not in self.being_sent]
        others = 0
        for done, name in enumerate(files):
            try:
                report = json.loads(name.read_text(encoding="utf-8"))
                url, path, body = report["url"], report["path"], report["body"]
            except FileNotFoundError:
                continue  # another bot has sent it
            except OSError as error:
                log.error("%s: %s", name, error)
                others += 1
                continue
            except (ValueError, KeyError, TypeError) as error:
                log.error("A REPORT CANNOT BE READ, perhaps a no: %s.bad: %s", name, error)
                with contextlib.suppress(FileNotFoundError):
                    name.rename(f"{name}.bad")
                continue
            if url != self.url:
                log.error("%s is for %s, and was not sent", name, url)
                others += 1
                continue
            try:
                await self.post(path, body)
            except Failed as error:
                log.warning("%s: %s", name.name, error)
                if not error.final:
                    return others + len(files) - done
                self.refused(name, body)
            else:
                name.unlink(missing_ok=True)
        return others


class Held:
    """A yes that is good now. `consent-client run` renews it, and ends when it has ended."""

    # It says that there is a yes, and waits until the bot closes the pipe, or is gone.
    COMMAND = ("sh", "-c", "echo open; exec cat > /dev/null")

    def __init__(self, process):
        self.process, self.open = process, True

    @classmethod
    async def start(cls, server, session, purpose):
        """A yes, or None."""
        command = server.command("run", server.ask_token)
        what = ["--session", session, "--purpose", purpose, "--used-by", server.used_by, "--", *cls.COMMAND]
        try:
            # What it says goes into the log of the bot.
            process = await asyncio.create_subprocess_exec(*command, *what, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE)
        except OSError as error:
            log.error("%s: %s", server.program, error)
            return None
        held = cls(process)
        try:
            if await asyncio.wait_for(process.stdout.readline(), 2 * TIMEOUT_S) == b"open\n":
                return held
        except asyncio.TimeoutError:
            pass
        except BaseException:
            process.kill()
            raise
        await held.stop()
        return None

    def shut(self):
        self.open = False
        self.process.stdin.close()

    async def stop(self):
        """Shuts it at once. Then the program tells the server that the use has ended."""
        self.shut()
        try:
            await asyncio.wait_for(self.process.wait(), TIMEOUT_S)
        except asyncio.TimeoutError:
            self.process.kill()  # the command ends with it
            await self.process.wait()


class Question:
    def __init__(self, text):
        self.text, self.answer = text, asyncio.get_running_loop().create_future()
        self.whole = False  # the text was played to its end once

    def settle(self, answer):
        if not self.answer.done():
            self.answer.set_result(answer)


class Call:
    """One call. The names of the lines are yours, such as the identity of a participant. They stay in here."""

    def __init__(self, server, *, purposes=("assist", "record"), yes_by_word=False, words=None, stop_key="*", on_change=None):
        self.server, self.session, self.held, self.over = server, None, {}, False
        self.yes_by_word, self.words, self.stop_key = yes_by_word, words or WORDS, stop_key
        self.on_change = on_change
        self.purposes = dict.fromkeys(purposes)  # an ordered set
        self.languages = {}
        self.lines, self.references, self.questions = {}, {}, {}
        self.wanted = set()  # somebody said yes, and nobody no
        self.noes = collections.Counter()  # of a line, to a purpose
        self.rounds = collections.Counter()  # goes up each time that a purpose is shut
        self.reports, self.sender, self.wrong = collections.deque(), None, False
        self.early = []  # reports from before the call was on file
        self.playing_now, self.quiet_since = 0, float("-inf")
        self.looking, self.tasks = asyncio.Lock(), set()

    # What the bot needs in each moment

    def may(self, purpose):
        """Whether the voice may be used for this now. It asks nobody, so ask it for each piece of sound."""
        held = self.held.get(purpose)
        return held is not None and held.open and held.process.returncode is None

    def reference(self, line):
        """The ten digits to read to this person, or None. Read them after the last question."""
        return self.references.get(line)

    # The questions

    async def begin(self, lines, within=6, **more):
        """Reports the call and who is there. False if the server did not take it: then nothing can be asked.

        `lines` has the names of the people, or is a dict with `human`, `machine` or `unknown` for each.
        The bot itself is one more line. `more` can be `call_ids` and `recorder`.
        """
        kinds = dict(lines) if isinstance(lines, dict) else dict.fromkeys(lines, "human")
        self.lines = {name: place for place, name in enumerate(kinds)}
        self.bot, self.count = len(kinds), len(kinds) + 1
        parties = [{"kind": kind, "leg": f"line-{self.lines[name]}"} for name, kind in kinds.items()]
        body = {"parties": [*parties, {"kind": "machine", "leg": "bot"}], **more}
        if more.get("call_ids"):
            # It can arrive twice. Two calls with one Call-ID are in doubt, and with the key it is one.
            body["key"] = secrets.token_hex(16)
        try:
            session = (await self.insist("/v1/sessions", body, within))["session"]
        except (Failed, KeyError, TypeError) as error:
            log.error("the call is not on file, so nobody is asked and every answer is no: %s", error)
            return False
        self.session = session
        early, self.early = self.early, []
        for one in early:
            self.report(*one)
        self.start(self.server.send_rest())
        return True

    async def ask(self, line, text, play, *, wait_s=6, tries=2):
        """Asks one person for one thing. `play` is a function: it plays the text, and returns when nothing is heard of it any more.

        "yes"        It is on file. `may` is still no if somebody else has to agree.
        "no"         They said it.
        "unclear"    Silence, or something else, each time that it was played. Take it as a no.
        "not-noted"  The server did not take the yes, or cannot be asked. It is none: tell them.
        """
        if self.yes_by_word and self.ends_with_a_yes(text):
            raise ValueError("the text has to say its words, and may not end with an answer for yes: a recogniser can hear the bot itself")
        if line in self.questions:
            raise RuntimeError("this line is being asked already")
        if line not in self.lines or not self.session or self.over or self.wrong or not await self.delivered(2):
            return "not-noted"
        self.purposes[text.purpose] = None
        self.languages[text.language] = None
        question = self.questions[line] = Question(text)
        try:
            for _ in range(tries):
                await self.play(question, play)
                if not question.answer.done():
                    await asyncio.wait({question.answer}, timeout=wait_s)
                if question.answer.done():
                    break
            else:
                return "unclear"
            answer = question.answer.result()
            return await self.report_yes(line, text, *answer) if answer else "no"
        finally:
            del self.questions[line]

    async def play(self, question, play):
        async def whole():
            with self.playing():
                await play()
            question.whole = True

        player = asyncio.ensure_future(whole())
        try:
            await asyncio.wait({player, question.answer}, return_when=asyncio.FIRST_COMPLETED)
        finally:
            if not player.done():
                player.cancel()  # a no needs no more of it
                await asyncio.gather(player, return_exceptions=True)
        if not player.cancelled():
            player.result()

    @contextlib.contextmanager
    def playing(self):
        """Put it around each sound that the bot makes while a question is open. What is heard meanwhile is no word of anybody."""
        self.playing_now += 1
        try:
            yield
        finally:
            self.playing_now -= 1
            self.quiet_since = time.monotonic()

    async def report_yes(self, line, text, by, at, noes):
        def said_no():
            return self.noes[line, text.purpose] != noes

        body = {"party": self.lines.get(line), "answers": {text.purpose: True}, "by": by, "at": iso(at)}
        body["prompt"] = {"id": text.id, "version": text.version, "language": text.language}
        try:
            answer = await self.insist(f"/v1/sessions/{self.session}/evidence", body, YES_WITHIN_S, said_no)
        except Failed as error:
            log.warning("the yes is none: %s", error)
            return "no" if said_no() else "not-noted"
        if said_no():
            return "no"
        self.references[line] = answer.get("reference")
        self.wanted.add(text.purpose)
        await self.look(text.purpose)
        return "no" if said_no() else "yes"

    # What the people do

    def key(self, line, digit):
        """Somebody pressed a key. True if it was for this, and False if it is one of your own menu."""
        question = self.questions.get(line)
        if line not in self.lines:
            return False
        if digit == self.stop_key:
            self.no(line)
        elif question and digit == "2":
            self.no(line, [question.text.purpose])
        elif question and digit == "1":
            if question.whole:
                self.yes(line, question, "key-press")
        else:
            return False
        return True

    def heard(self, line, words, ago_s):
        """Words from the track of this line alone. They began `ago_s` seconds ago.

        While a question is open, they may come only from a recogniser on this machine. A spoken yes counts only if nobody
        else is in the call: their voices come out of the loudspeaker too.
        """
        if line not in self.lines:
            return
        said, question = plain(words), self.questions.get(line)
        if question:
            # Its own text can come back from a loudspeaker, and it has the words for yes and for no.
            if not question.whole or self.playing_now or time.monotonic() - ago_s < self.quiet_since + QUIET_S:
                return
            lists = self.lists(question.text.language)
            if has(said, lists.get("no", ())):
                self.no(line, [question.text.purpose], "speech")
            elif self.yes_by_word and len(self.lines) == 1 and said in map(plain, lists.get("yes", ())):
                self.yes(line, question, "speech")
        elif any(has(said, self.lists(language).get("stop", ())) for language in self.languages):
            self.no(line, ["record"] if "record" in self.purposes else None, "speech")

    def no(self, line, purposes=None, by="key-press"):
        """Somebody said no, to everything or to some purposes. It works at once. The report follows."""
        purposes = list(self.purposes if purposes is None else purposes)
        at = iso(time.time())
        question = self.questions.get(line)
        self.wanted.difference_update(purposes)
        for purpose in purposes:
            self.noes[line, purpose] += 1
        self.shut(purposes)
        if question and question.text.purpose in purposes:
            question.settle(None)
        if line in self.lines:
            self.report("evidence", {"party": self.lines[line], "answers": dict.fromkeys(purposes, False), "by": by, "at": at})

    def yes(self, line, question, by):
        purpose = question.text.purpose
        question.settle((by, time.time(), self.noes[line, purpose]))

    # Who is there

    def joins(self, name, kind="human"):
        """Somebody came into the call. Everything is shut until the server has said yes again."""
        if kind != "machine" or name in self.lines:
            self.shut()
        if name in self.lines:
            self.wanted.clear()  # who is there is in doubt, so nothing opens without a new yes
            raise ValueError("this line is there already: if they came back, they left before")
        place = self.lines[name] = self.count
        self.count += 1
        self.report("parties", {"kind": kind, "leg": f"line-{place}", "since": iso(time.time())}, place)

    def known(self, name, kind):
        """An `unknown` line is a `human` or a `machine`."""
        self.report(f"parties/{self.lines[name]}", {"kind": kind})

    def leaves(self, name):
        """Somebody left, and the call goes on."""
        place = self.lines.pop(name)
        if question := self.questions.get(name):
            question.settle(None)
        self.report(f"parties/{place}/left", {"at": iso(time.time())})

    async def hand_over(self):
        """The bot leaves, and others go on with the call. Returns its name for whoever reports from now on."""
        if not self.over:
            self.report(f"parties/{self.bot}/left", {"at": iso(time.time())})
            await self.close(TIMEOUT_S)
        return self.session

    async def end(self, wait_s=TIMEOUT_S):
        """The call is over. What does not arrive within `wait_s` stays in the outbox."""
        if not self.over:
            self.report("end", {})
            await self.close(wait_s)

    async def close(self, wait_s):
        self.over = True
        self.shut()
        for question in list(self.questions.values()):
            question.settle(None)
        await self.delivered(wait_s)
        if self.sender:
            self.sender.cancel()
        for task in self.tasks - {asyncio.current_task()}:
            if task.get_name() != "stop":
                task.cancel()
        await asyncio.gather(*self.tasks, return_exceptions=True)
        self.server.being_sent.difference_update(report[0] for report in self.reports)

    # The reports

    def report(self, what, body, place=None):
        """Everything but a yes: it is sent until it has arrived. Nothing opens as long as one is on its way."""
        if not self.session:
            self.early.append((what, body, place))
            return
        path = f"/v1/sessions/{self.session}/{what}"
        self.reports.append((self.server.keep(path, body), path, body, place))
        if not self.sender or self.sender.done():
            self.sender = self.start(self.send())

    async def send(self):
        while self.reports:
            name, path, body, place = self.reports[0]
            try:
                answer = await self.server.post(path, body)
                if place is not None and answer.get("party") != place:
                    log.error("somebody else reports this call too: every answer is no")
                    self.wrong = True
            except Failed as error:
                log.warning("%s: %s", path.rpartition("/")[2], error)
                if not error.final:
                    if name:  # it can take long now, so it has to outlive a power cut. This may block, so not in the loop
                        await asyncio.to_thread(on_disk, name)
                    await asyncio.sleep(AGAIN_S)
                    continue
                self.wrong = True
                if name:
                    self.server.refused(name, body)
            else:
                if name:
                    name.unlink(missing_ok=True)
            self.reports.popleft()
            if name:
                self.server.being_sent.discard(name)
        if self.wrong:
            self.shut()
        for purpose in sorted(self.wanted):
            self.start(self.look(purpose))

    async def delivered(self, wait_s=None):
        """Whether each report has arrived, after at most `wait_s` seconds."""
        if self.reports:
            await asyncio.wait({self.sender}, timeout=wait_s)
        return not self.reports

    async def insist(self, path, body, within, is_stale=lambda: False):
        """Sends it again until there is an answer. Failed if there is none `within` so many seconds."""
        end = time.monotonic() + within
        while True:
            left = end - time.monotonic()
            if left <= 0 or is_stale():
                raise Failed("it was too late")
            try:
                return await self.server.post(path, body, min(left, TIMEOUT_S), whole=True)
            except Failed as error:
                if error.final or error.status in (401, 403) or end - time.monotonic() < AGAIN_S:
                    raise
                log.warning("once more: %s", error)
                await asyncio.sleep(AGAIN_S)

    # The yes that is held

    async def look(self, purpose):
        """Asks the server, and opens if it says yes. Use it if a yes ended because the server was away."""
        async with self.looking:
            if self.may(purpose) or self.over or self.wrong or self.reports or purpose not in self.wanted:
                return self.may(purpose)
            rounds = self.rounds[purpose]
            held = await Held.start(self.server, self.session, purpose)
            if held is None:
                return False
            if rounds != self.rounds[purpose] or self.over:
                self.start(held.stop(), "stop")
                return False
            self.held[purpose] = held
            self.start(self.watch(purpose, held))
            self.tell(purpose, True)
            return True

    async def watch(self, purpose, held):
        await held.process.wait()
        if held.open:
            held.shut()
            self.tell(purpose, False)

    def shut(self, purposes=None):
        """At once: these, and what is made from them."""
        for purpose in list(self.purposes):
            if purposes is None or purpose in purposes or MADE_FROM.get(purpose) in purposes:
                self.rounds[purpose] += 1
                held = self.held.pop(purpose, None)
                if held and held.open:
                    held.shut()
                    self.start(held.stop(), "stop")
                    self.tell(purpose, False)

    def tell(self, purpose, is_open):
        if self.on_change:
            try:
                self.on_change(purpose, is_open)
            except Exception:  # a no has to be reported all the same
                log.exception("on_change failed")

    def start(self, work, name=None):
        task = asyncio.ensure_future(work)
        if name:
            task.set_name(name)
        self.tasks.add(task)
        task.add_done_callback(self.ended)
        return task

    def ended(self, task):
        self.tasks.discard(task)
        if not task.cancelled() and task.exception():
            log.error("this should not happen", exc_info=task.exception())
            self.wrong = True
            self.shut()

    def lists(self, language):
        return self.words.get(language.partition("-")[0].lower(), {})

    def ends_with_a_yes(self, text):
        said = plain(text.says)
        return not said or any(f" {said}".endswith(f" {plain(one)}") for one in self.lists(text.language).get("yes", ()))


def on_disk(name):
    for one in (name, name.parent):
        with contextlib.suppress(OSError):
            file = os.open(one, os.O_RDONLY)
            try:
                os.fsync(file)
            finally:
                os.close(file)


def iso(at):
    return datetime.datetime.fromtimestamp(at, datetime.timezone.utc).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def plain(words):
    """Small letters, and one space between two words."""
    words = unicodedata.normalize("NFC", words).casefold().replace("\u2019", "'")
    return " ".join(re.findall(r"[\w']+", words))


def has(said, phrases):
    return any(f" {plain(one)} " in f" {said} " for one in phrases)


def main():
    parser = argparse.ArgumentParser(description="Sends the reports that did not arrive. The exit status is 1 if some are left.")
    parser.add_argument("outbox", type=pathlib.Path)
    parser.add_argument("--url", required=True)
    parser.add_argument("--ca")
    parser.add_argument("--token-file", required=True, help="the token that may report")
    parser.add_argument("--program", default="consent-client")
    options = parser.parse_args()
    server = Server(options.url, options.token_file, None, options.outbox, ca=options.ca, program=options.program)
    left = asyncio.run(server.send_rest())
    if left:
        sys.exit(f"consent_bot.py: {left} not sent yet")


if __name__ == "__main__":
    main()
