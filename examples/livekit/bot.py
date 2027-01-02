# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""A voice bot with LiveKit Agents that asks before it listens, and before it records.

  python bot.py dev

https://consent-server.com/docs/voice-bots/ says what has to run before that. No voice leaves this
program before the yes. What it has for a speech service only counts the seconds that it hears: put
yours in its place, at YOUR BOT.
"""

import asyncio
import contextlib
import json
import logging
import os
import pathlib
import sys
import time
import wave

from livekit import rtc
from livekit.agents import Agent, AgentServer, AgentSession, JobContext, cli, room_io, stt
from livekit.agents.utils.audio import audio_frames_from_file
from livekit.agents.voice.io import AudioInput

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
from consent_bot import WORDS, Call, Server, Text  # noqa: E402

log = logging.getLogger("bot")
TRIAL = pathlib.Path(os.environ.get("CONSENT_DIR", "consent-try")).resolve()  # the two tokens, tls/ca.pem, and what the bot keeps
URL = os.environ.get("CONSENT_URL", "https://localhost:8445")
MODEL = os.environ.get("WORDS_MODEL")  # the folder of a model of Vosk: then a spoken yes counts too

SAYS = json.loads((HERE / "sounds/words.json").read_text(encoding="utf-8"))
QUESTIONS = [Text(f"{purpose}-en", 1, "en", purpose, SAYS[f"{purpose}-en"]) for purpose in ("assist", "record")]
# Without these two, LiveKit asks a service of its cloud when somebody has finished, also from a server of your own.
TURNS = {"turn_detection": "stt", "interruption": {"mode": "vad"}}
KINDS = rtc.ParticipantKind
KIND = {
    KINDS.PARTICIPANT_KIND_STANDARD: "human",
    KINDS.PARTICIPANT_KIND_SIP: "human",
    KINDS.PARTICIPANT_KIND_AGENT: "machine",
    KINDS.PARTICIPANT_KIND_EGRESS: "machine",
}


class StandIn(stt.STT):
    """Takes the place of a speech service. It says in the log how much it was given to hear."""

    def __init__(self):
        super().__init__(capabilities=stt.STTCapabilities(streaming=True, interim_results=False))

    async def _recognize_impl(self, buffer, *, language, conn_options):
        raise NotImplementedError

    def stream(self, *, language=None, conn_options=None):
        return StandInStream(stt=self, conn_options=conn_options)


class StandInStream(stt.RecognizeStream):
    async def _run(self):
        heard = 0.0
        async for frame in self._input_ch:
            # When a turn is over, LiveKit puts in some silence of its own. That is no voice.
            if isinstance(frame, rtc.AudioFrame) and any(frame.data):
                before, heard = heard, heard + frame.duration
                if int(before) != int(heard):
                    log.info("the speech service has heard %d s", heard)


class Recorder:
    """Writes the voice of the caller, in a new file after each yes."""

    def __init__(self, folder):
        self.folder, self.file = folder, None
        folder.mkdir(mode=0o700, exist_ok=True)

    def write(self, frame):
        if not self.file:
            name = self.folder / f"{time.time_ns()}.wav"
            os.close(os.open(name, os.O_CREAT | os.O_EXCL, 0o600))
            self.file = wave.open(str(name), "wb")
            self.file.setparams((frame.num_channels, 2, frame.sample_rate, 0, "NONE", ""))
            log.info("the recording begins: %s", name)
        self.file.writeframes(bytes(frame.data))

    def stop(self):
        if self.file:
            self.file.close()
            self.file = None
            log.info("the recording has ended")


class Gate(AudioInput):
    """Stands before all of the session and the recorder. Each piece of sound goes on only if there is a yes now.

    If the bot was busy, sound from before the yes can still wait in front of the gate. Such pieces come at once, and new ones
    have to be waited for. So each gate opens after three pieces in a row that were new. A piece is 50 ms long, and on a very busy
    machine an old one could still look new.
    """

    def __init__(self, source, call, recorder):
        super().__init__(label="consent", source=source)
        self.call, self.recorder, self.new = call, recorder, {"assist": 0, "record": 0}

    async def __anext__(self):
        while True:
            begin = time.monotonic()
            frame = await super().__anext__()
            waited = time.monotonic() - begin > 0.02
            for purpose, new in self.new.items():
                if not self.call.may(purpose):
                    self.new[purpose] = 0
                elif new < 3:
                    self.new[purpose] = new + 1 if waited else 0
            if self.new["assist"] == 3:
                if self.new["record"] == 3:  # never alone: without `assist` the bot says that nothing is recorded
                    self.recorder.write(frame)
                return frame


class Speaker:
    """Plays the texts of the bot on a track of its own, so that they work before the session begins and after a no."""

    def __init__(self, room):
        self.room, self.source = room, rtc.AudioSource(48000, 1)

    async def publish(self):
        track = rtc.LocalAudioTrack.create_audio_track("questions", self.source)
        publication = await self.room.local_participant.publish_track(track)
        # Before that nobody hears a question. A bot that nobody hears ends.
        await asyncio.wait_for(publication.wait_for_subscription(), 15)

    async def play(self, *names):
        """Returns when it was played to its end."""
        try:
            for name in names:
                if name in SAYS:
                    await self.room.local_participant.send_text(SAYS[name], topic="says")
                async for frame in audio_frames_from_file(str(HERE / f"sounds/{name}.ogg")):
                    await self.source.capture_frame(frame)
            await self.source.wait_for_playout()
        except asyncio.CancelledError:
            self.source.clear_queue()
            raise


class Words:
    """A recogniser on this machine, with a fixed list of answers. It keeps nothing."""

    RATE = 16000

    def __init__(self, call):
        import vosk

        vosk.SetLogLevel(-1)
        self.call, self.model = call, vosk.Model(MODEL)
        # Without [unk] each noise would be one of the words.
        lists = WORDS["en"]
        self.grammar = json.dumps([*lists["yes"], *lists["no"], *lists["stop"], "[unk]"])

    async def listen(self, line, track):
        import vosk

        recogniser = vosk.KaldiRecognizer(self.model, self.RATE, self.grammar)
        recogniser.SetWords(True)
        fed = 0.0
        # If this machine is too slow, old sound is dropped: a word has to be known soon after it was said.
        async for event in rtc.AudioStream(track, sample_rate=self.RATE, num_channels=1, frame_size_ms=100, capacity=3):
            fed += event.frame.duration
            if await asyncio.to_thread(recogniser.AcceptWaveform, bytes(event.frame.data)):
                found = json.loads(recogniser.Result())
                if found.get("result"):
                    words = found["text"]
                    if min(one["conf"] for one in found["result"]) < 0.9:
                        words += " [unk]"  # it is not sure: that can be a no, and is no yes
                    self.call.heard(line, words, fed - found["result"][0]["start"])


class Conversation:
    def __init__(self, ctx):
        self.ctx, self.room, self.events, self.session = ctx, ctx.room, asyncio.Queue(), None
        server = Server(URL, TRIAL / "phone.token", TRIAL / "recorder.token", TRIAL / "outbox", ca=TRIAL / "tls/ca.pem", used_by="bot")
        self.call = Call(server, yes_by_word=bool(MODEL), on_change=self.changed)
        self.recorder, self.speaker = Recorder(TRIAL / "recordings"), Speaker(ctx.room)
        self.words, self.tasks, self.saying = Words(self.call) if MODEL else None, set(), None

    def start(self, work):
        task = asyncio.ensure_future(work)
        self.tasks.add(task)
        task.add_done_callback(self.ended)
        return task

    def ended(self, task):
        self.tasks.discard(task)
        if not task.cancelled() and task.exception():
            log.error("the bot has failed", exc_info=task.exception())
            self.ctx.shutdown()

    async def over(self):
        for task in self.tasks:
            task.cancel()
        self.recorder.stop()
        await self.call.end()  # nobody else reports this call. If your telephone system goes on with that: hand_over()

    def people(self):
        return [one.identity for one in self.room.remote_participants.values() if KIND.get(one.kind) != "machine"]

    async def run(self, caller):
        self.caller = caller
        people = {one.identity: KIND.get(one.kind, "unknown") for one in self.room.remote_participants.values()}
        self.room.on("sip_dtmf_received", lambda key: self.pressed(key.participant, key.digit))
        self.room.on("participant_connected", self.came)
        self.room.on("participant_disconnected", self.went)
        # With the Call-ID of the telephone company the call can be found later.
        call_ids = [one for one in [caller.attributes.get("sip.callIDFull")] if one]
        begun = self.start(self.call.begin(people, **({"call_ids": call_ids} if call_ids else {})))
        await self.speaker.publish()
        if self.words:
            self.room.on("track_subscribed", lambda track, _, person: self.subscribed(track, person))
            for person in self.room.remote_participants.values():
                for publication in person.track_publications.values():
                    if publication.track:
                        self.subscribed(publication.track, person)
        if await begun:
            log.info("the name of this call: %s", self.call.session)
        for name, kind in people.items():
            if kind == "human":
                self.events.put_nowait(name)
        said = None
        while True:
            # Whoever came, or None if something has opened or shut.
            who = {await self.events.get()}
            while not self.events.empty():
                who.add(self.events.get_nowait())
            answer = None
            for name in who - {None}:
                answer = await self.ask(name)
            if self.call.may("assist"):
                if not self.session:
                    await self.listen()
                state = "recording" if self.call.may("record") else "hearing"
            else:
                state = "not-noted" if answer == "not-noted" else "deaf"
            if state == said and not answer:
                continue
            said, texts = state, [state]
            # Whoever knows these digits can stop the use, so they are not in the log, and nobody else may hear them.
            if answer and state in ("recording", "hearing") and len(self.people()) == 1 and (digits := self.call.reference(name)):
                texts += ["number", *digits]
            self.saying = self.start(self.speaker.play(*texts))
            await asyncio.wait({self.saying})

    async def ask(self, name):
        """Each question, until there is one without a yes."""
        if self.session:
            # A "yes" of your AI could come back from a loudspeaker. So it is silent as long as a question is open.
            self.silence()
            self.session.output.set_audio_enabled(False)
        try:
            for question in QUESTIONS:
                answer = await self.call.ask(name, question, lambda question=question: self.speaker.play(question.id))
                log.info("%s: %s", question.id, answer)
                if answer != "yes":
                    break
        finally:
            if self.session:
                self.silence()
                self.session.output.set_audio_enabled(True)
        # The first answer that is missing decides what the bot says.
        return answer

    async def listen(self):
        """YOUR BOT: the speech service, the language model and the voice go in here."""
        self.session = AgentSession(stt=StandIn(), turn_handling=TURNS)
        self.session.input.set_audio_enabled(False)  # until the gate is there
        options = room_io.AudioInputOptions(pre_connect_audio=False)  # that is sound from before the yes
        await self.session.start(
            Agent(instructions=""),
            room=self.room,
            record=False,  # LiveKit Cloud would record the session, and could not stop after a no
            # Without text_output=False, the words of the caller go into the room as text.
            room_options=room_io.RoomOptions(audio_input=options, text_output=False, participant_identity=self.caller.identity),
        )
        self.session.input.audio = Gate(self.session.input.audio, self.call, self.recorder)
        self.session.input.set_audio_enabled(True)

    def silence(self):
        """Your AI stops to speak, and what it has heard but not answered yet is thrown away."""
        with contextlib.suppress(RuntimeError):  # the session has ended
            self.session.interrupt(force=True)
            self.session.clear_user_turn()

    def changed(self, purpose, is_open):
        log.info("%s: %s", purpose, "open" if is_open else "shut")
        if not is_open:
            self.recorder.stop()
            if purpose == "assist" and self.session:
                self.silence()
        if self.saying:
            self.saying.cancel()  # it is not true any more
        self.events.put_nowait(None)  # the bot says what is true now

    def pressed(self, person, digit):
        if not person:
            if digit == self.call.stop_key:  # somebody said no, and LiveKit does not know who
                for name in self.people():
                    self.call.no(name)
        elif not self.call.key(person.identity, digit) and digit == "0" and not self.call.questions:
            self.events.put_nowait(person.identity)  # your own menu: here they want to be asked again

    def came(self, person):
        kind = KIND.get(person.kind, "unknown")
        self.call.joins(person.identity, kind)
        if kind == "human":
            self.events.put_nowait(person.identity)

    def went(self, person):
        # The bot is there for the first caller. It leaves with them, also if others stay.
        if self.people() and person.identity != self.caller.identity:
            self.call.leaves(person.identity)
        else:
            self.ctx.shutdown()

    def subscribed(self, track, person):
        if track.kind == rtc.TrackKind.KIND_AUDIO:
            self.start(self.words.listen(person.identity, track))


server = AgentServer()


@server.rtc_session()
async def entrypoint(ctx: JobContext):
    await ctx.connect()
    conversation = Conversation(ctx)
    ctx.add_shutdown_callback(conversation.over)
    caller = await ctx.wait_for_participant()
    conversation.start(conversation.run(caller))


if __name__ == "__main__":
    cli.run_app(server)
