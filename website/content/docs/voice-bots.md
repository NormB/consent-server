+++
title = "Voice bots"
description = "A voice bot asks before it listens and before it records, obeys a no, and shows what is on file. With LiveKit, on your own machine."
weight = 22

[extra]
group = "guides"
+++

This page is for you if you build a voice bot, for example with LiveKit Agents. In about ten minutes, a bot on your own machine asks you two
questions, obeys your no, goes on after your yes, and stops when you press star. You need no account, and no voice leaves your machine.

**The one hard rule: the AI never decides what is a yes.** A caller can talk it into things. The yes is the key 1, or a whole answer from a
fixed list that a program on your machine has heard. Everything else is a no: silence, "sure, why not", and a server that does not answer.

**It was tried, but not with a real telephone and not with a real speech service.** [What we saw](#tried) is below.

## The two questions

| The bot asks | Purpose in the rules | Before the yes |
|---|---|---|
| "May I send your voice to a speech service, to answer you?" | `assist` | Nobody else gets the voice. The bot throws it away. Only with [a spoken yes](#spoken), a program on your machine listens |
| "May we also record this call?" | `record` | Nothing is written down |

They are two, because somebody can want the bot and no recording. If you keep the **words** of the call, for example in a database or in the
insights of a platform, that is a third one: `transcribe`. It needs a yes to `record` too.

Does the first question have to be asked at all? [That is a question of law](#law). If not, leave it out.

## 1. Run it

You need Linux, Python 3.10 or later, `curl` and `jq`, and the two programs of [get started](@/docs/getting-started.md#1-install-the-programs).
Make an empty folder, and open four terminals in it.

**Terminal 1: consent-server.** Start the trial, and leave it running:

<!-- docs-test: copy website/static/try.sh -->
```sh
curl -fsSO https://consent-server.com/try.sh
```

<!-- docs-test: background Ctrl-C here stops the server. -->
```sh
sh try.sh
```

**Terminal 2: the rules, then LiveKit.** The trial knows only one question. Give it both:

```sh
cat > consent-try/rules.toml <<'END'
version = 2

[purpose.assist]
about = "participant"

[purpose.record]
about = "participant"

[[prompt]]
id = "assist-en"
version = 1
purposes = ["assist"]

[[prompt]]
id = "record-en"
version = 1
purposes = ["record"]

[keep]
call_days = 30
record_days = 365
END
kill -HUP "$(cat consent-try/server.pid)"
```

Then start a LiveKit server on this machine. [LiveKit says how to install it](https://docs.livekit.io/transport/self-hosting/local/):

<!-- docs-test: skip it needs LiveKit -->
```sh
livekit-server --dev
```

**Terminal 3: the bot.**

<!-- docs-test: skip it needs LiveKit -->
```sh
git clone --depth 1 https://github.com/NormB/consent-server
python3 -m venv venv
venv/bin/pip install livekit-agents==1.9.8
export LIVEKIT_URL=ws://127.0.0.1:7880 LIVEKIT_API_KEY=devkey LIVEKIT_API_SECRET=secret
venv/bin/python consent-server/examples/livekit/bot.py dev
```

The key and the secret are those of every LiveKit server that runs with `--dev`. Wait for `registered worker`.

**Terminal 4: your telephone.** It shows what the bot says, and sends the keys that you type. Its voice is a hum:

<!-- docs-test: skip it needs LiveKit -->
```sh
venv/bin/python consent-server/examples/livekit/phone.py
```

## 2. Be asked

Do nothing. After about 15 seconds for the text and 6 for your answer, the bot asks once more. Then it says:

```text
BOT: I am not listening to you, and nothing is recorded. If you want to be asked again, press 0.
```

You hum all the time. In terminal 3 there is no line `the speech service has heard`: the bot gave your voice to nobody.

## 3. Say no

Type `0` and Enter, and while it asks, `2` and Enter. It stops in the middle of its question, and says the same as before. A no does not have to
wait for the end of the text. A yes does: whoever presses 1 before that has not heard what they agree to.

## 4. Say yes, and stop it

Type `0`. After the whole text, type `1`. After the second question, type `1` again:

```text
BOT: Thank you. I am listening, and the call is recorded.
BOT: With this number you can stop the use of this call later.
```

Terminal 3 now counts what the speech service hears, and names the file of the recording. Then type `*`. Both stop at once, before the server
has heard of it.

**Try it without the server too:** stop it with Ctrl-C in terminal 1, and call again. The bot says that it cannot note your answer, and does not
listen. Without a server there is no yes.

## 5. See what is on file

Terminal 3 has the name of each call: `the name of this call: ses_...`. Put it in here:

<!-- docs-test: skip it needs the call from above -->
```sh
cd consent-try
consent-client request --url https://localhost:8445 --ca tls/ca.pem --token-file recorder.token \
  POST /v1/sessions/ses_.../agreed '{"purpose": "record"}' | jq '{state, intervals}'
```

```text
{
  "state": "ok",
  "intervals": [
    {
      "from": "<time>",
      "until": "<time>"
    }
  ]
}
```

From your yes to your star. What was recorded outside of these times had no consent. With `"purpose": "assist"` you see when the speech service
could hear you.

## Put it into your bot

You need one file, [`examples/consent_bot.py`](https://github.com/NormB/consent-server/blob/main/examples/consent_bot.py). It needs no package,
knows no framework, and starts `consent-client` for each connection. In
[`examples/livekit/bot.py`](https://github.com/NormB/consent-server/blob/main/examples/livekit/bot.py) you see it at work: your speech service, your
language model and your voice go in at `YOUR BOT`.

| Your bot has to | With |
|---|---|
| Report the call when it is answered | `await call.begin(["caller"])` |
| Play the question as a **sound file**, and take the answer | `await call.ask("caller", text, play)` |
| Hand on each key | `call.key("caller", "1")`. It returns `False` for a key that is not ours |
| Ask before **each piece of sound** goes to anybody | `call.may("assist")`, `call.may("record")` |
| Say who comes and goes | `call.joins("colleague")`, `call.leaves("colleague")` |
| Say that it is over, or that a person takes the call | `await call.end()`, `await call.hand_over()` |

**What `ask` returns:**

| Answer | Say to them |
|---|---|
| `yes` | Go on, if `may` says yes too. With more people in the call, all have to agree |
| `no`, `unclear` | "I do not listen, and nothing is recorded." Then a person, or goodbye |
| `not-noted` | "I cannot note your answer." It is no yes |

### The keys

| Key | It means | When |
|---|---|---|
| 1 | Yes | Only while our question is open. At any other time it belongs to your own menu |
| 2 | No | The same |
| `*` | No to everything | Always. The text has to say so |

If your menu needs the star, take another key, with `stop_key`, and say it in the text.

### A spoken yes {#spoken}

It is off at first. With `yes_by_word=True`, give `call.heard(line, words, ago_s)` the words of a recogniser **on your machine**, from the
track of this one person. `ago_s` says how long ago the words began. An outside service cannot do this: it would have the voice before the yes.

- **Only a whole answer counts as yes,** such as "yes", "yes please" or "I agree". A "no" anywhere is a no, so "no problem" is a no too.
- **The bot can hear itself,** through a loudspeaker, and its question has the word "yes" in it. So nothing counts until half a second after the last
  sound of the bot, and no text may end with an answer for yes.
- **With two people in the call, no spoken yes counts,** as the voice of one comes out of the loudspeaker of the other. Then only the key does. A
  spoken no counts always.
- **Your AI has to be silent while a question is open,** as it could say "yes" itself. The example switches its voice off. If your bot makes any other
  sound then, put it into `with call.playing():`.
- **The recogniser needs a word for "something else".** Otherwise it hears one of its words in each noise. The example takes
  [Vosk](https://alphacephei.com/vosk/models) with `[unk]`: `pip install vosk`, and the folder of a model in `WORDS_MODEL`.
- The lists are there for English, German, Spanish and French. You can bring your own with `words`.

**Your AI may say no for somebody.** Give it a tool that calls `call.no(line)`, for "I don't like that you record this". Never give it one
for a yes.

### With LiveKit

- **Take the version that we tried, `livekit-agents==1.9.8`.** What follows are its defaults, and another version can have new ones. Look at each new
  version before you take it.
- `record=False` when the session starts. If you leave it out, LiveKit Cloud can record the session, by the setting of your project, and this
  [cannot be changed in the middle](https://docs.livekit.io/reference/agents/session-recording-options).
- `pre_connect_audio=False`. Otherwise the bot gets sound from before the yes.
- `turn_handling` with `"turn_detection": "stt"` and `"interruption": {"mode": "vad"}`, as in the example. If you leave them out, the session
  asks a service of LiveKit Cloud when somebody has finished, also from a server of your own. We saw it in the log. If you want that
  service, it belongs into your first question.
- `text_output=False`. Otherwise the words of the caller go into the room as text.
- After a no, `session.interrupt()` and `session.clear_user_turn()`, as in the example. `may` stops new sound, but what your AI has heard before the no
  would still be answered.
- With LiveKit Cloud the voice goes through their servers before any yes. Whether that needs more is [question 3](#law). With a LiveKit server of your
  own it does not.
- A recording by [Egress](https://docs.livekit.io/transport/media/ingress-egress/egress/) is not behind `may`. Start it after the yes, and stop it
  in `on_change`.

### With Pipecat, and with Vapi

**Pipecat:** put `may` into a processor of your own directly after `transport.input()`, and give it each `InputDTMFFrame`. The
[mute strategies](https://docs.pipecat.ai/api-reference/server/utilities/turn-management/user-mute-strategies) are not enough: they work after the
speech service. We have not tried Pipecat.

**Vapi:** this does not fit. Vapi has the voice from the first second, and there is no place for a gate in between. They have a
[consent plan](https://docs.vapi.ai/security-and-privacy/recording-consent-plan) of their own.

## What to know before real calls

- **A no that did not arrive lies in the folder `outbox`,** one small file for each, which only the user of the bot can read. It has the name of the call
  and the time, and no name and no number. It is deleted when it has arrived. The next call sends it. If no call comes, a timer should:
  `python3 consent_bot.py --url ... --token-file phone.token outbox`. In the bot itself the no works at once, in any case.
- **Watch the log for `A NO WAS REFUSED` and `A REPORT CANNOT BE READ`.** The server did not take a no, for example because it was restored from an
  older copy. Then a yes can still stand. The file is kept in `outbox/refused`, or has the ending `.bad`. Somebody has to look at it,
  [stop the use](@/docs/stop.md), and delete the file.
- **The bot has two tokens:** `phone.token` may report, and `recorder.token` may ask. In one program this is order, and no wall: code that your AI can
  run freely can read both. So let it run no code in the bot.
- **When the server goes away in a call,** the bot goes on with the yes that it has, for at most a minute. Then it stops, and says so.
- **When somebody joins,** everything stops until they have agreed. LiveKit tells the bot of them a moment after they came: half a
  second in our runs, and 1.5 seconds on a busy machine. If they leave without an answer, the recording can go on. The speech
  service cannot, for the rest of this call: for every use but the recording, the server wants the answer of those who have left too.
- **When a person takes the call,** `hand_over` ends what the bot does, and returns the name of the call. Whoever records from then on
  [asks for themselves](@/docs/recorder.md).
- **The command lines of `consent-client`** have the whole report in them: the name of the call, the answers, the times, and the Call-ID of the telephone
  company if you give it. Other users of the same machine can see them. So let the bot run on a machine, or in a container, of its own.
- **Whoever knows the ten digits can stop the use, and have the call deleted.** So the example does not write them into the log, and reads them
  only if nobody else is in the call.
- **When the first caller leaves,** the bot of the example leaves too, and reports the end of the call, also if others stay.

## Questions for somebody who knows the law {#law}

1. Does the live use by a speech service need consent, or is there another ground?
2. May a program on your machine listen for a "yes" before the yes? If you are not sure, take the keys alone.
3. In which country is your speech service, and what may it do with the voice? The same for a service such as LiveKit Cloud, which the voice goes
   through before any yes.
4. What do you have to say about the machine that they talk to?
5. May you refuse the call after a no? And what has to happen with what was said before a later no?

[What a yes means](@/docs/what-a-yes-means.md) has more of them.

## What we saw {#tried}

On 2 January 2027, on one machine with an ARM processor. LiveKit server and LiveKit Agents were the newest state of their main branch
([`924be2d`](https://github.com/livekit/livekit/commit/924be2d274b46f10da1a9a7d72ae95a2111133a8),
[`14c31b0`](https://github.com/livekit/agents/commit/14c31b0b4cc21ff45173bc7d3fdbae40af809624)), and consent-server a build of 0.5.0. The caller was `phone.py`, with a voice
from a file that talked all the time.

| What we did | What happened |
|---|---|
| Pressed nothing | It asked twice. The speech service heard nothing |
| Pressed 2 in the middle of the question | It stopped asking. The speech service heard nothing |
| Pressed 1, and then 2 for the recording | The speech service heard the voice from the yes on. There was no recording |
| Pressed 1 twice, and `*` after 12 seconds | The recording has 12 seconds, and the speech service heard no voice after the key |
| Stopped consent-server before the call | The bot said that it cannot note the answer. Nobody heard anything |
| Stopped it in the middle of a call | After 42 seconds the bot stopped by itself, and said so |
| The same, and pressed `*` meanwhile | It stopped at once. The no arrived when the server was back, and its file was gone |
| A second person joined | It stopped, and asked them. After their yes it went on, with a new recording |
| A second person joined, agreed only to the speech service, and left | It went on without a recording. When they had left, it said that it records again, and did |
| Said yes to both, was asked again, and pressed 2 at the first question | Both stopped: without the speech service the bot of the example records nothing |
| Said "yes" and "no", with Vosk | Both were understood |
| Played all that the bot says back into its ear | No answer was counted |

**What nobody has tried:** a real telephone, LiveKit Cloud, a real speech service and language model, many calls at once, and real people who say
"yes" in many ways. The spoken answers came from a computer voice.

## If it does not work

| What you see | Look here |
|---|---|
| `the call is not on file` in the log of the bot | Does consent-server run, and are the two tokens and `tls/ca.pem` in `consent-try`? `CONSENT_DIR` and `CONSENT_URL` name other places |
| You press 1, and it asks again | Was the text over? |
| `the yes is none: ... 409 not-in-text` | The rules do not have this text, or not this version |
| The bot hears the yes, and `may` stays no | Somebody else in the call has not agreed. The log says `no-record` |
| `others can use this token` | `chmod 600` for the file |

## Next

- [What a recorder does](@/docs/recorder.md): which part of a recording you may keep.
- [Stop, delete, hold](@/docs/stop.md): what people can ask for after the call, with the ten digits.
- [Rules](@/docs/rules.md): what may be asked, and who has to agree.
