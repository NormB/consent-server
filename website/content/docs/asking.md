+++
title = "Ask people, and report the answer"
description = "What the text has to say, and what your telephone system tells the server: a call, an answer, somebody who joins or leaves, the end."
weight = 11

[extra]
group = "guides"
+++

This page is for whoever writes the announcement and connects the telephone system. consent-server does not play
the text and hears nobody. **Your telephone system plays it, listens, and reports the answer.**

The commands use the trial of [get started](@/docs/getting-started.md). Leave it running, and type them in the
folder `consent-try`. `./phone` sends a request as the telephone system.

## 1. Write the text

Somebody can agree only to what they were asked. So the text should say:

| Say | For example |
|---|---|
| Who asks | "This is Example Bank." |
| What you want to do, one thing at a time | "May we record this call?" |
| That everybody on the line is meant | "You, and anyone with you on this line." |
| How to say yes, and how to say no | "Press 1 for yes, or 2 for no." |
| That a no is fine, if it is | "We can also talk without a recording." |

Three texts that do not work well:

- **"This call may be recorded."** Nobody was asked, so there is no answer to report.
- **"Press 1 to go on."** Whoever presses 1 wants to go on. That is no yes to a recording.
- **"May we record the call and use it for training and for our partners?"** These are three questions. With one key,
  nobody can say yes to the first and no to the others.

Which text the law asks for depends on where you and the other people are. Have yours read by somebody who knows it.

## 2. Name the text in the rules

The server cannot hear what was played. You write down which text asks for what. This example has two texts, one for
the recording alone, and one for the recording and its transcript:

```sh
cat > two-texts.toml <<'END'
version = 2

[purpose.record]
about = "participant"

[purpose.transcribe]
about = "participant"

[[prompt]]
id = "record"
version = 1
purposes = ["record"]

[[prompt]]
id = "record-and-transcribe"
version = 1
purposes = ["record", "transcribe"]

[keep]
call_days = 30
record_days = 365
END
consent-server check-rules two-texts.toml
```

```text
rules, version 2
record: about the participant, level 0, all parties, ask again within 60 s
transcribe: about the participant, level 0, all parties, ask again within 60 s, made from record
text record, version 1: record
text record-and-transcribe, version 1: record, transcribe
Call-IDs and codes of numbers end 30 days after the call
all else ends 365 days after the last yes or no of a call has ended
```

`check-rules` only reads the file. The trial goes on with its own rules, which have one text, `record-en`.

- **If you change the wording,** make `version` of this text larger. The old answers stay with the old text, so
  you can show later what somebody agreed to. Keep the recording and the wording of each version yourself.
- **If you change this file,** make the `version` in its first line larger too.
- **For another language,** use the same `id` if the text says the same. The report of each answer names the language.

A yes to something that the text does not ask for is refused with [`409 not-in-text`](@/docs/errors.md#not-in-text).

## 3. Report the call

Do it when the call is answered, and before the text is played. Say who is there. Here a voice menu has answered the
caller:

```sh
./phone POST /v1/sessions '{"parties": [
  {"kind": "human", "leg": "caller"},
  {"kind": "machine", "leg": "voice-menu"}]}' > call.json
jq -r .session call.json > call
```

| Name | What to write |
|---|---|
| `kind` | `human` for a person, `machine` for a program, `unknown` if you do not know |
| `leg` | Your own name for this line. You can leave it out. It helps if a report is sent twice |

**A program does not have to agree, and cannot.** So only line 0 is missing:

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"no-record","party":0}]}
```

`session` in the answer is the name of the call. Every later report needs it, so keep it as long as the call lasts.
Send this report once: a second one makes a second call.

## 4. Report the answer

The caller has pressed 1. Report it at once:

```sh
at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
cat > yes.json <<END
{"party": 0,
 "answers": {"record": true},
 "by": "key-press",
 "at": "$at",
 "prompt": {"id": "record-en", "version": 1, "language": "en"}}
END
./phone POST "/v1/sessions/$(cat call)/evidence" "$(cat yes.json)" > first.json
jq . first.json
```

```text
{
  "records": [
    {
      "handle": "rec_<letters>",
      "purpose": "record"
    }
  ],
  "reference": "<digits>",
  "second_copy": true
}
```

| Name | What to write |
|---|---|
| `party` | The number of the line, from 0 |
| `answers` | For each purpose `true` for a yes or `false` for a no |
| `by` | `key-press`, or `speech` if they said it |
| `at` | When they answered, in UTC. For a yes it must be within 10 seconds of the server's clock |
| `prompt` | Which text was played, which version, and in which language |

**Read the `reference` to them,** or send it as a text message: "Your number for this call is ...". With it and the
date they can stop the use of the call later.

**If you are not sure that a report arrived,** send the same one again, with the same `at`. It is then one answer and
not two. The names of the records are the same:

```sh
./phone POST "/v1/sessions/$(cat call)/evidence" "$(cat yes.json)" > second.json
jq -r '.records[0].handle' first.json second.json | uniq | wc -l
```

```text
1
```

### What counts as an answer

| What happened | What to report |
|---|---|
| They pressed the key for yes | `true`, with `"by": "key-press"` |
| They pressed the key for no | `false` |
| They said clearly "yes" or "no" | The same, with `"by": "speech"` |
| They said something else, or you are not sure | Nothing. Ask again, or let them press a key |
| They pressed another key, or nothing | Nothing. Without an answer it is a no |
| They say later "please stop recording" | `false`, at any time in the call |

Do not let a program with AI decide what counts as a yes, because a caller can talk it into things. A token for such
a program, made with `--agent`, cannot report answers. [Voice bots](@/docs/voice-bots.md) says what to do instead.

### A no

A no is simpler. It counts even if it comes late, or if something else in the report is wrong:

```sh
./press 0 false
```

```text
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"second_copy":true}
```

The recorder hears of it when it asks the next time. If that is too late for you, stop your recorder yourself at the
same moment.

## 5. Somebody joins

First back to a yes. Then a colleague joins the call. Report it as soon as they are there:

```sh
sleep 1
./press 0 true > yes.json
./phone POST "/v1/sessions/$(cat call)/parties" '{"kind": "human", "leg": "colleague"}'
```

```text
{"party":2,"second_copy":true}
```

They are line 2. With `parties = "all"` the answer is no again until they have agreed too:

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"no-record","party":2}]}
```

Play the text to them, and report the answer with their number:

```sh
./press 2 true > yes.json
./may-i | jq -c '{allow, max_age_s}'
```

```text
{"allow":true,"max_age_s":60}
```

With `parties = "one"` the answer would have stayed a yes, unless the colleague says no.

**If the report comes late,** add `since` with the time at which they joined: `"since": "2027-01-31T14:02:31Z"`. That
part of the call is then not agreed either.

## 6. Somebody leaves

```sh
./phone POST "/v1/sessions/$(cat call)/parties/2/left"
```

```text
{"party":2,"second_copy":true}
```

From now on nobody has to ask them. If the report comes late, say in `at` when they left. If they said no before, that no stays. Whoever comes back is a new party and gets
a new number, also if it is the same person.

## 7. A person or a program?

If a call goes to another number, you may not know what answers there. Report `unknown`:

```sh
./phone POST "/v1/sessions/$(cat call)/parties" '{"kind": "unknown", "leg": "transfer"}'
```

```text
{"party":3,"second_copy":true}
```

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"parties-not-known"}]}
```

As long as one line is `unknown`, the answer is no. As soon as you know, say so. It is a mailbox:

```sh
./phone POST "/v1/sessions/$(cat call)/parties/3" '{"kind": "machine"}'
./may-i | jq -c '{allow, max_age_s}'
```

```text
{"party":3,"second_copy":true}
{"allow":true,"max_age_s":60}
```

## 8. The call ends

```sh
./phone POST "/v1/sessions/$(cat call)/end"
```

```text
{}
```

After that nobody can say yes in this call. A no still counts, for example one from your website with the reference.

**The end does not turn the yes into a no.** A recorder stops because the call is over, and not because of this
report.

## If it does not work

- [`409 late`](@/docs/errors.md#late): the yes came more than 10 seconds after `at`, or a clock is wrong.
- [`409 said-before`](@/docs/errors.md#said-before): the yes was not after the no.
- [`409 not-in-text`](@/docs/errors.md#not-in-text): the text does not ask for this, or its version is not in the rules.
- [`409 left`, `409 session-ended`, `409 not-a-person`](@/docs/errors.md#no-yes-from-this-line): this line can give no yes.

## Next

- [What a recorder does](@/docs/recorder.md): ask, record, stop.
- [Connect a telephone system](@/docs/connect.md): these reports as one script, and what is ready today.
- [What a yes means](@/docs/what-a-yes-means.md): what stays your responsibility.
