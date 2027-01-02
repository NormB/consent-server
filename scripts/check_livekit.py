#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Whether the installed LiveKit Agents still has the defaults that examples/livekit/bot.py was written for, and whether its gate works.

By default a session asks two services of LiveKit Cloud, and takes sound from before the yes. The example
switches that off. A new version can rename a setting or add one: then this fails, and somebody has to read
what is new, try the example, and change the version on the page "Voice bots".
"""

import asyncio
import dataclasses
import importlib.metadata
import inspect
import pathlib
import sys

from livekit.agents import AgentSession, inference, room_io
from livekit.agents.voice.turn import TurnHandlingOptions

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent.parent / "examples/livekit"))
import bot  # noqa: E402

# Each setting of the sound that comes in, and of the turns. A new one may be a new way out for the voice.
TURNS = {"endpointing", "interruption", "preemptive_generation", "turn_detection", "user_turn_limit"}
SOUND = {"auto_gain_control", "frame_size_ms", "noise_cancellation", "num_channels", "pre_connect_audio", "pre_connect_audio_timeout", "sample_rate"}


class Source(bot.AudioInput):
    def __init__(self):
        super().__init__(label="test")
        self.pieces = asyncio.Queue()

    async def __anext__(self):
        return await self.pieces.get()


class Yes:
    """Takes the place of the call and of the recorder."""

    def __init__(self):
        self.purposes, self.recorded = set(), []

    def may(self, purpose):
        return purpose in self.purposes

    def write(self, piece):
        self.recorded.append(piece)


async def gate():
    """What goes through the gate of the example. Its faults."""
    source, yes, heard, wrong = Source(), Yes(), [], []

    async def listen():
        async for piece in bot.Gate(source, yes, yes):
            heard.append(piece)

    async def talk(piece):
        for _ in range(8):
            await asyncio.sleep(0.05)
            source.pieces.put_nowait(piece)
        await asyncio.sleep(0.05)

    listener = asyncio.create_task(listen())
    await talk("before")
    for _ in range(40):
        source.pieces.put_nowait("old")
    yes.purposes = {"assist", "record"}  # before the gate has seen the old ones
    await talk("both")
    if set(heard) != {"both"} or yes.recorded != heard:
        wrong.append(f"after the yes the gate lets through: {set(heard)}, and records {set(yes.recorded)}")
    for purposes, goes_on, is_recorded in (({"record"}, False, False), ({"assist"}, True, False), (set(), False, False)):
        yes.purposes = purposes
        heard.clear()
        yes.recorded.clear()
        await talk("more")
        if (bool(heard), bool(yes.recorded)) != (goes_on, is_recorded):
            wrong.append(f"with a yes to {purposes or 'nothing'} the gate lets through {len(heard)} pieces, and records {len(yes.recorded)}")
    listener.cancel()
    return wrong


async def main():
    default, ours = AgentSession(), AgentSession(stt=bot.StandIn(), turn_handling=bot.TURNS)
    options = room_io.RoomOptions(audio_input=room_io.AudioInputOptions(pre_connect_audio=False), text_output=False)
    wrong = [
        text
        for good, text in (
            (isinstance(default.turn_detection, inference.TurnDetector), "the default for the end of a turn has changed"),
            ("mode" not in default.options.interruption, "the default for an interruption has changed"),
            (ours.turn_detection == "stt", "the example does not choose the end of a turn any more"),
            (ours.options.interruption.get("mode") == "vad", "the example does not choose the interruption any more"),
            ("record" in inspect.signature(AgentSession.start).parameters, "a session cannot be started with record=False"),
            (options.get_audio_input_options().pre_connect_audio is False, "sound from before the yes is not switched off"),
            (options.get_text_output_options() is None, "the words of the caller go into the room"),
            (set(TurnHandlingOptions.__annotations__) == TURNS, "the settings of a turn have changed"),
            ({one.name for one in dataclasses.fields(room_io.AudioInputOptions)} == SOUND, "the settings of the sound have changed"),
        )
        if not good
    ]
    wrong += await gate()
    version = importlib.metadata.version("livekit-agents")
    if wrong:
        sys.exit("\n".join(f"check_livekit: LiveKit Agents {version}: {one}" for one in wrong))
    print(f"check_livekit: LiveKit Agents {version}: ok")


asyncio.run(main())
