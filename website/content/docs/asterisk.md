+++
title = "Asterisk"
description = "Asterisk asks both people before they talk, records after both have pressed 1, and stops when one presses star 2."
weight = 21

[extra]
group = "guides"
+++

This guide is for you if your telephones are connected to Asterisk. At the end, the caller hears a text and presses a key, then the person who
answers does the same, and then they talk. If both pressed 1, the call is recorded. If one presses `*2` later, the recording stops.

**It was tried, but not with real telephones.** We played calls on one machine, with the development version of Asterisk
from the end of December 2026. The calls came from SIPp, a program that makes test calls. [What we saw, and with which versions](#tried), and
[what nobody has tried](#not-tried), are below. Try it with your own telephones before you record anybody.

## How it fits together

| Part | What it does |
|---|---|
| **The dial plan** of Asterisk | Plays the text, takes the key, and starts the script `consent` |
| **The script `consent`** | Reports the answer. After a yes it starts the recording, and after a no it stops it |
| **`consent-client run`** | Asks consent-server, and lets the recording run only while there is a yes |
| **MixMonitor,** a part of Asterisk | Writes both voices into one file |

The dial plan never starts MixMonitor itself. Take it out where your dial plan has it now.

## What you need

- A running server: [run it as a service](@/docs/service.md). For a try, the trial of [get started](@/docs/getting-started.md) is enough.
- `consent-client` and `jq` on the machine of Asterisk.
- Two tokens: one with the right `evidence` for the reports, and one with the right `ask` for the recording. In the trial they are
  `phone.token` and `recorder.token`.
- **Is your version older?** We tried only the development version, no released one. Compare the names of the applications in the dial plan
  with the documentation of your version.

## 1. The scripts

Make `report` and `send` as on [connect a telephone system](@/docs/connect.md#one-script-for-all-reports), and try them there. Then make this one
in the same folder:

```sh
cat > consent <<'END'
#!/bin/sh
# consent yes CALL LINE CHANNEL   a yes: report it, and record if that is enough
# consent no CALL LINE            stop at once, and report it
# consent joins CALL              one more person: stop at once, and report it
# consent mix CHANNEL FILE        used by this script: records until the end
cd "$(dirname "$0")"
exec >> reports.log 2>&1
call=calls/$2

# The recorder has the lock as long as it runs.
stop() { flock -n "$call.lock" true || kill "$(cat "$call.pid")"; }

case $1 in
yes)
  ./send yes "$2" "$3" || exit
  exec 9> "$call.lock"
  flock -w 15 9 || exit 0   # it is recorded already
  echo $$ > "$call.pid"
  session=$(cat "calls/$(printf %s "$2" | sha256sum | cut -c1-32)")
  exec consent-client run --url https://localhost:8445 --ca tls/ca.pem \
    --token-file recorder.token --session "$session" --purpose record \
    -- ./consent mix "$4" "$PWD/recordings/$2-$(date +%s).wav" ;;
# Once more after the report: a recorder can have begun in between.
no) stop; ./send no "$2" "$3"; stop ;;
joins) stop; ./send joins "$2"; stop ;;
mix)
  trap 'asterisk -rx "mixmonitor stop $2"; exit 0' TERM
  asterisk -rx "mixmonitor start $2 $3"
  while asterisk -rx "core show channel $2" | grep -q "State:"; do
    sleep 1 & wait $!
  done ;;
esac
END
chmod +x consent
mkdir -p -m 700 recordings
```

For real calls, put `phone`, `report`, `send`, `consent`, both tokens and `ca.pem` into `/srv/consent`, with the empty folders `calls` and
`recordings`. All of it belongs to the user of Asterisk, and nobody else can read it. In `phone` and in `consent`, write the address of your server.

## 2. The text

Record what people hear, for example: "We would like to record this call. Press 1 for yes, or 2 for no. If you press nothing, we do
not record. You can stop the recording at any time with star 2." [How to ask fairly](@/docs/asking.md) says what belongs into it.

Save it as `/srv/consent-texts/record-en.wav`: 8000 samples a second, one channel, 16 bits. That is what we tried. The user of Asterisk has to be
able to read the file.

The rules of your server and the script `report` name the text too, as `record-en`, version 1. If you change the text, change the version in both:
[rules](@/docs/rules.md).

## 3. The dial plan

In `extensions.conf`. `bob` is the person who is called: write your own extensions and telephones in his place.

```ini
; extensions.conf
[from-phones]
exten => bob,1,Answer()
 same => n,Set(__CONSENT=${UNIQUEID})
 same => n,Set(__CONSENT_CHANNEL=${CHANNEL})
 same => n,Set(__DYNAMIC_FEATURES=consent-no)
 same => n,Set(CHANNEL(hangup_handler_push)=consent-end,s,1)
 same => n,System(/srv/consent/send begin ${CONSENT} &)
 same => n,Gosub(consent-ask,s,1(0))
 same => n,Dial(PJSIP/bob,30,U(consent-ask^1))
 same => n,Hangup()

; Asks one person. Line 0 calls, line 1 answers.
[consent-ask]
exten => s,1,Set(CONSENT_LINE=${ARG1})
 same => n,Read(KEY,/srv/consent-texts/record-en,1,,1,10)
 same => n,ExecIf($["${KEY}" = "1"]?System(/srv/consent/consent yes ${CONSENT} ${CONSENT_LINE} ${CONSENT_CHANNEL} &))
 same => n,ExecIf($["${KEY}" = "2"]?System(/srv/consent/consent no ${CONSENT} ${CONSENT_LINE} &))
 same => n,Return()

; Somebody pressed *2 while they talk.
[consent-no]
exten => s,1,System(/srv/consent/consent no ${CONSENT} ${CONSENT_LINE} &)
 same => n,Return()

[consent-end]
exten => s,1,System(/srv/consent/send end ${CONSENT} &)
 same => n,Return()
```

And in `features.conf`, the key for a no while they talk:

```ini
; features.conf
[applicationmap]
consent-no => *2,self/both,Gosub(consent-no,s,1)
```

- **Only names that Asterisk made itself go to the script:** `UNIQUEID` and the name of the channel. Never write the number or the name of the
  caller, or the Call-ID, into `System()`. The caller chooses them, and a stranger can put a command into them.
- **Each person is asked alone,** before they talk. The caller waits while the other one hears the text.
- **The `&` at the end is needed.** Without it, the call waits until the script has ended.

## 4. The first call

Call, and press 1 on both telephones. Talk, and then press `*2` on one. `reports.log` of our call:

```text
11:27:24 begin 1798630044.0
11:27:26 yes 1798630044.0 0
{"records":[{"handle":"rec_…","purpose":"record"}],"reference":"5137563875","second_copy":true}
consent-client: no: no-record
11:27:28 yes 1798630044.0 1
{"records":[{"handle":"rec_…","purpose":"record"}],"reference":"7676410329","second_copy":true}
11:27:33 no 1798630044.0 1
consent-client: told to end, and the command was ended
{"records":[{"handle":"rec_…","purpose":"record"}],"second_copy":true}
11:27:50 end 1798630044.0
{}
```

Behind each `…` is the rest of a long name. `no: no-record` after the first yes is as it should be: the other person has not answered yet.
`told to end` is as it should be too: the no ended the recorder. The recording is in the folder `recordings`, as a sound file.

## What we saw {#tried}

On 30 December 2026 we took the newest state of the branch `master` of each project, and built it from source on Debian 13, on a machine with
an ARM processor. consent-server and `consent-client` were version 0.4.0.

| Program | Calls itself | Commit |
|---|---|---|
| Asterisk | master | [`476ebeb`](https://github.com/asterisk/asterisk/commit/476ebebf870db7174ca4cc9e1c66abb19323c7b9) |
| SIPp | master | [`4124518`](https://github.com/SIPp/sipp/commit/412451842dbfc7f9fe394cf5dba2c86c9de21041) |

| What we did | What happened |
|---|---|
| Nobody pressed a key | The call went on, without a recording |
| Only the caller pressed 1 | No recording |
| Both pressed 1 | The recording began |
| One pressed `*2` while they talked | It stopped within about a second |
| The caller pressed 2 at the text, and the other one 1 | No recording |
| A third person was reported with `./consent joins` | It stopped. After their yes it began again, in a second file |
| consent-server was stopped in a recording | It ended after about 53 seconds, and did not begin again when the server was back |
| The same, and one pressed `*2` meanwhile | It stopped within about a second. The no arrived when the server was back |
| consent-server was down when the call began | No recording, also when the server was back |
| A Call-ID with a command in it | The command did not run. The call was recorded as usual, because the script never sees this name |

## A third person {#third}

If somebody comes into the call, by a conference or by a transfer, your dial plan has to say so:
`/srv/consent/consent joins ${CONSENT} &`. This stops the recording. Ask them in the same way as line 1, as line 2. After their yes the recording
begins again.

We tried only the script for this, and no conference and no transfer in Asterisk itself. If you cannot build it, do not record calls that can
become a conference.

## What nobody has tried {#not-tried}

- Real telephones, a telephone company, and more than one call at the same time.
- Encrypted voice (SRTP), and telephones behind a router (NAT).
- Other versions of Asterisk, and so no released version, and systems that are built on it, such as FreePBX. They write their dial plan themselves.
- Asterisk as a service with its own user. We ran all programs as one normal user.
- Queues, voice mail, a conference, a transfer, and a call that rings at several telephones.

**Limits that we know:**

- **After a no, up to about a second more can be in the file.** [Which part may be kept](@/docs/recorder.md#keep) says how to find it.
- **If the script `consent` and `consent-client` are both killed at once** (SIGKILL), MixMonitor records on until the call is over.
- **After a no, the recording does not begin again in this call,** unless a new person agrees. The dial plan asks each person once.
- **After a time without the server it does not begin again either.** It ends some seconds before the last yes is over.

## If it does not work

| What you see | Look here |
|---|---|
| Nobody hears a text | Can Asterisk read the file? Look into its log |
| `reports.log` has no `yes` | Asterisk did not get the key. Does the telephone send it as an event (RFC 4733)? |
| Both pressed 1, and there is no recording | The script has to run as the user of Asterisk, and find the program `asterisk`. Try `asterisk -rx "core show uptime"` as this user |
| A file in `calls` is missing, again and again | The report `begin` did not arrive. Look at the lines above it. Once or twice is harmless: `send` tries again |
| `*2` does nothing | Does the dial plan name `consent-no` before `Dial`? Both keys have to come within a short time |

After that, go through [before the first real call](@/docs/connect.md#before-the-first-real-call).

## Next

- [What a recorder does](@/docs/recorder.md): which part of a recording you may keep.
- [Connect a telephone system](@/docs/connect.md): the reports in detail.
- [Stop, delete, hold](@/docs/stop.md): what people can ask for after the call.
- The documentation of Asterisk: [Read](https://docs.asterisk.org/Latest_API/API_Documentation/Dialplan_Applications/Read/),
  [MixMonitor](https://docs.asterisk.org/Latest_API/API_Documentation/Dialplan_Applications/MixMonitor/) and
  [hangup handlers](https://docs.asterisk.org/Configuration/Dialplan/Subroutines/Hangup-Handlers/).
