# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""A telephone for bot.py in a terminal: it prints what the bot says, and sends the keys that you type.

  python phone.py [NAME] [--voice FILE]      1, 2, 0 or * and Enter. Ctrl-D hangs up

Its voice is a file with sound, again and again, or a hum.
"""

import argparse
import asyncio
import math
import os
import sys

from livekit import api, rtc
from livekit.agents.utils.audio import audio_frames_from_file

URL = os.environ.get("LIVEKIT_URL", "ws://127.0.0.1:7880")
RATE = 48000


class Phone:
    def __init__(self, name, room="try", on_text=print):
        self.name, self.room_name, self.on_text = name, room, on_text
        self.room, self.source, self.tasks = rtc.Room(), rtc.AudioSource(RATE, 1), set()

    async def call(self):
        grants = api.VideoGrants(room_join=True, room=self.room_name)
        token = api.AccessToken(os.environ.get("LIVEKIT_API_KEY", "devkey"), os.environ.get("LIVEKIT_API_SECRET", "secret"))
        self.room.register_text_stream_handler("says", lambda reader, _: self.start(self.show(reader)))
        await self.room.connect(URL, token.with_identity(self.name).with_grants(grants).to_jwt())
        options = rtc.TrackPublishOptions(source=rtc.TrackSource.SOURCE_MICROPHONE)
        await self.room.local_participant.publish_track(rtc.LocalAudioTrack.create_audio_track("voice", self.source), options)

    def start(self, work):
        task = asyncio.ensure_future(work)
        self.tasks.add(task)
        task.add_done_callback(self.tasks.discard)
        return task

    async def show(self, reader):
        self.on_text(await reader.read_all())

    async def press(self, digit):
        code = {"*": 10, "#": 11}.get(digit)
        await self.room.local_participant.publish_dtmf(code=int(digit) if code is None else code, digit=digit)

    async def say(self, file):
        async for frame in audio_frames_from_file(file, sample_rate=RATE):
            await self.source.capture_frame(frame)

    async def hum(self):
        size, place = RATE // 50, 0
        while True:
            samples = (int(3000 * math.sin(2 * math.pi * 200 * (place + one) / RATE)) for one in range(size))
            data = b"".join(one.to_bytes(2, sys.byteorder, signed=True) for one in samples)
            await self.source.capture_frame(rtc.AudioFrame(data, RATE, 1, size))
            place += size


async def main():
    parser = argparse.ArgumentParser(description="A telephone in a terminal.")
    parser.add_argument("name", nargs="?", default="caller")
    parser.add_argument("--voice", help="a file with sound")
    options = parser.parse_args()
    phone = Phone(options.name, on_text=lambda text: print(f"BOT: {text}", flush=True))
    await phone.call()

    async def voice():
        while True:
            await (phone.say(options.voice) if options.voice else phone.hum())

    phone.start(voice())
    print("You are connected. Type 1, 2, 0 or * and Enter. Ctrl-D hangs up.", flush=True)
    while line := await asyncio.to_thread(sys.stdin.readline):
        for digit in line.strip():
            if digit in "0123456789*#":
                await phone.press(digit)
    await phone.room.disconnect()


if __name__ == "__main__":
    asyncio.run(main())
