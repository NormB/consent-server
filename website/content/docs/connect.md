+++
title = "Connect a telephone system"
description = "Which reports your system has to send, a small script that sends them, and the ready program for the recordings of rtpengine."
weight = 14

[extra]
group = "guides"
+++

consent-server learns of a call only from reports. This page says which ones your telephone system has to send, and
what is ready today.

## What is ready, and what is not

| Part | Today |
|---|---|
| **The reports** with [Kamailio](@/docs/kamailio.md) or [OpenSIPS](@/docs/opensips.md), and rtpengine | Two guides with the whole configuration. They were tried with test calls on one machine |
| **The reports and the recording** with [Asterisk](@/docs/asterisk.md) | A guide with the whole dial plan. It was tried in the same way |
| **The reports, and who may hear the voice,** in a [voice bot](@/docs/voice-bots.md) | A file for Python, and an example with LiveKit Agents. It was tried on one machine |
| **The reports** with another system | You build them. There is no ready module, and no tried guide for [FreeSWITCH](#freeswitch) |
| **The recording with rtpengine** | [The gate](#rtpengine), a part of `consent-client`. Its tests run with a real rtpengine, built from its branch `master` |
| **The recording with another program** | `consent-client run` starts [any command](@/docs/recorder.md) after a yes, and ends it |

Your system can be connected if it can do two things: play a text and take a key, and at that moment start a command or
send an HTTPS request.

## The reports

| When | Report |
|---|---|
| The call is answered, before the text | A new call: who is there |
| Somebody presses the key for yes or no | The answer of this line |
| Somebody says later "please stop" | A no of this line |
| Somebody joins, also by a transfer | A new line |
| Somebody leaves, and the call goes on | This line has left |
| The call is over | The end |

[Ask people, and report the answer](@/docs/asking.md) goes through each of them. **If you forget one, it should be none
of the first four.** Without them somebody can be recorded who has not agreed.

## One script for all reports

The commands use the trial of [get started](@/docs/getting-started.md). Leave it running, and type them in the
folder `consent-try`.

This script is an example to begin with. A dial plan can start it with the Call-ID of the call. It keeps the name that
the server gave to the call in a file of its own:

```sh
mkdir -p calls
cat > report <<'END'
#!/bin/sh
# report begin CALL-ID         a call with two people: line 0 calls, line 1 answers
# report yes CALL-ID LINE      this line pressed the key for yes
# report no CALL-ID LINE       this line pressed the key for no, or said stop
# report joins CALL-ID         one more person is in the call
# report leaves CALL-ID LINE   this line has left
# report end CALL-ID           the call is over
set -eu
event=$1 id=$2 line=${3:-0}
at=${at:-$(date -u +%Y-%m-%dT%H:%M:%SZ)}
# The Call-ID comes from outside, so it is no good name for a file.
file=calls/$(printf %s "$id" | sha256sum | cut -c1-32)

if [ "$event" = begin ]; then
  # With a random key the same report can be sent again if no answer comes.
  key=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
  body=$(jq -nc --arg id "$id" --arg key "$key" '{call_ids: [$id], key: $key,
    recorder: "relay-1", parties: [{kind: "human"}, {kind: "human"}]}')
  for try in 1 2 3; do
    ./phone POST /v1/sessions "$body" > "$file.new" && break
  done
  jq -er .session "$file.new" > "$file"
  rm "$file.new"
  exit
fi

call=/v1/sessions/$(cat "$file")
answer() {
  jq -nc --argjson line "$line" --argjson yes "$1" --arg at "$at" '{party: $line,
    answers: {record: $yes}, by: "key-press", at: $at,
    prompt: {id: "record-en", version: 1, language: "en"}}'
}
case $event in
  yes) ./phone POST "$call/evidence" "$(answer true)" ;;
  no) ./phone POST "$call/evidence" "$(answer false)" ;;
  joins) ./phone POST "$call/parties" '{"kind": "human", "since": "'"$at"'"}' ;;
  leaves) ./phone POST "$call/parties/$line/left" '{"at": "'"$at"'"}' ;;
  end) ./phone POST "$call/end" ;;
  *) echo "report: no such event: $event" >&2; exit 2 ;;
esac
END
chmod +x report
```

Now play a call with it, as your dial plan would. Two people talk, and both agree:

```sh
./report begin 3c26@pbx.example
./report yes 3c26@pbx.example 0
./report yes 3c26@pbx.example 1
```

```text
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"reference":"<digits>","second_copy":true}
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"reference":"<digits>","second_copy":true}
```

The first report prints nothing. The others print the answer of the server. From the answer to a yes, take the
`reference` and read it to the person.

A third person joins, and says no:

```sh
./report joins 3c26@pbx.example
./report no 3c26@pbx.example 2
```

```text
{"party":2,"second_copy":true}
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"second_copy":true}
```

The answer for this call is no now. The recorder needs the name of the call to ask, so the script that starts it has
to look into the same file. The gate below finds the call by its Call-ID instead.

```sh
./report end 3c26@pbx.example
```

```text
{}
```

**Before you use it for real calls, change four things:**

1. The paths. A dial plan starts it in another directory, so write whole paths to `phone`, to the token and to `calls`.
2. The parties. If a voice menu answers, line 1 is `machine` until a person takes the call.
3. The text: its `id`, `version` and `language`.
4. The failure. **If a report fails, write it into your log, and send it again.** A yes that never
   arrived is a no, which does no harm. For a no, or for somebody who joins, stop the recorder yourself until the
   report has arrived. The next script sends a report until it has arrived.

### Send it until it has arrived {#send}

`report` sends once. That is too little for real calls: if the server does not answer for a moment, a no must not get lost. This script calls
`report` again until the server has answered. Make it in the same folder:

```sh
cat > send <<'END'
#!/bin/sh
# send EVENT CALL-ID [LINE]: runs report, and tries again if the server does not answer
cd "$(dirname "$0")"
exec >> reports.log 2>&1
# When it happened, also if the report arrives later.
at=$(date -u +%Y-%m-%dT%H:%M:%SZ)
export at
tries=0
while :; do
  echo "$(date -u +%H:%M:%S) $*"
  answer=$(./report "$@" 2>&1)
  status=$?
  [ -z "$answer" ] || echo "$answer"
  case "$status $answer" in
    3*|*"consent-client: 5"*) most=86400 ;;  # no answer, or the server failed
    *"No such file"*) most=30 ;;             # the report "begin" is still on its way
    *) exit "$status" ;;
  esac
  case $1 in
    yes) most=8 ;;     # the server takes a yes only within 10 seconds
    begin) most=30 ;;
  esac                 # a no goes on for a day
  tries=$((tries + 1))
  [ "$tries" -lt "$most" ] || exit 3
  sleep 1
done
END
chmod +x send
```

It prints nothing and writes into `reports.log`:

```sh
./send begin 5d10@pbx.example
./send yes 5d10@pbx.example 0
cat reports.log
```

```text
<time> begin 5d10@pbx.example
<time> yes 5d10@pbx.example 0
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"reference":"<digits>","second_copy":true}
```

**Some details:**

- **A yes is tried for 8 seconds.** The server takes it only within 10 seconds after it was said. If it does not arrive, the person has not
  agreed, and nobody is recorded.
- **A no is tried for a day.** It has to arrive, also if the call is over by then. It has the time in `at` at which it was said, and the consent ends
  at that time. So send a no of a call to `/evidence`, as `report` does: `/withdrawals`, `/disputes` and `/objections` have no `at`, and there the
  consent ends only when the request arrives.
- **Each call leaves a small file in `calls`,** because a no can come late. Delete the old ones once a night:
  `find calls -type f -mtime +1 -delete`.

### Sending the request yourself

If your system can send HTTPS requests, it needs no script. A report is one `POST` with JSON, and the token in a
header:

```text
POST /v1/sessions HTTP/1.1
Host: consent.example:8445
Authorization: Bearer cst_...
Content-Type: application/json

{"parties": [{"kind": "human"}, {"kind": "human"}]}
```

The server wants TLS 1.3 with [ML-KEM](@/docs/glossary.md#post-quantum-ml-kem-ml-dsa), which many telephone systems do
not have yet. Then start `consent-client request` as the script does, or see
[an old curl, or another program without ML-KEM](@/docs/errors.md#old-tls).

## Recording with rtpengine {#rtpengine}

[rtpengine](https://github.com/sipwise/rtpengine) carries the voice of a call, and can write it into files. The *gate* is a
small program beside it, on the same machine. It asks the server, tells rtpengine to begin after a yes, and to stop
when the yes has ended.

**What it needs:**

- rtpengine records with `recording-method = pcap`, and its control port is on a loopback address, such as
  `127.0.0.1:2223`.
- Your proxy does **not** start the recording itself. Only the gate does.
- The report of a new call has two more members: `call_ids` with the Call-ID that rtpengine knows, and `recorder` with
  the name of the gate. The script above sends both.
- A token with the rights `ask` and `record`. The one of the recorder in the trial has them.

You can look what the server would tell the gate `relay-1`, before you have any rtpengine:

```sh
./report begin 7f01@pbx.example
cat > recorder <<'END'
#!/bin/sh
# recorder METHOD ADDRESS [JSON]: sends a request as the recorder
exec consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file recorder.token "$@"
END
chmod +x recorder
./recorder GET '/v1/recordings?recorder=relay-1' | jq -c '.recordings[-1].call_ids'
```

```text
["7f01@pbx.example"]
```

If this list is empty, the Call-ID is missing in the report, or `recorder` has another name.

Start the gate on the machine of rtpengine:

<!-- docs-test: skip it needs an rtpengine. The workflow "Recorder" runs the gate with a real one -->
```sh
consent-client gate --url https://consent.example:8445 --token-file recorder.token \
  --recorder relay-1 --rtpengine 127.0.0.1:2223 \
  --recording-dir /var/spool/rtpengine --out /srv/recordings
```

`--recording-dir` is the one from the settings of rtpengine. `--out` is where the finished recordings go. If the
server has a certificate of your own, add `--ca ca.pem`.

**What you get in `--out`:** one file for each stretch, with only the packets of the times in which the consent was
there. After a no the recording stops within about a second. What was written in that second does not come out.

| What happens | What the gate does |
|---|---|
| The server cannot be reached | It stops each recording when its yes has ended |
| The gate is stopped or fails | A second process stops every open recording |
| Both processes are killed at once | rtpengine records on. Run the gate with `--stop-only` after it has ended, with systemd as `ExecStopPost=`. What was written meanwhile stays closed, except for what was agreed |
| Two calls that have not ended have the same Call-ID | It records neither. So report each call once |
| Somebody says "that was not me", or your staff puts the call on hold | The file stays in a closed folder below `--recording-dir` until that is over |

**What comes after the call,** such as a deletion a week later, the gate does not do. [`consent-client watch`](@/docs/files.md#rtpengine) has these files
deleted.

`rtpengine did not answer: Connection refused (os error 111). Nothing is recorded until it does` means that rtpengine
does not run, or that its control port is another one. The gate tries again by itself.

The [README of the client](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md#the-gate-for-rtpengine)
has all the details.

## FreeSWITCH {#freeswitch}

**We have not tried FreeSWITCH, and there is no guide for it.** Its ready packages need an account with the company behind it, and we do not have
one. If you want to build it, you need what this page says: play a text, take a key, and start `send` for each event. Its dial plan has to start
the recording only with [`consent-client run`](@/docs/recorder.md#let-a-program-do-it), never by itself. Then go through the list below.

## Before the first real call

Call yourself, and check each line:

1. Say nothing. There is no recording.
2. Press 1 on one line only. With `parties = "all"` there is still none.
3. Press 1 on both. The recording begins, and has nothing from before.
4. Press 2. The recording stops. Note how long that took.
5. Let somebody join. The recording stops until they have agreed.
6. Stop consent-server during a recording. The recording ends within 60 seconds.
7. Give a wrong token to the recorder. There is no recording.

If one of these is not so, do not record real calls with it yet.

## Next

- [What a recorder does](@/docs/recorder.md): after a yes, after a no, and in the middle.
- [When something goes wrong](@/docs/errors.md): your message, and what to do.
- [What a yes means](@/docs/what-a-yes-means.md): what stays your responsibility.
