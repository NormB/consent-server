+++
title = "Kamailio with rtpengine"
description = "Kamailio asks both people of a call, reports the keys that they press, and the gate records only after a yes."
weight = 19

[extra]
group = "guides"
+++

This guide is for you if Kamailio already sends your calls through rtpengine. At the end, both people of a call hear a text. If both
press 1, the call is recorded. If one presses 2, the recording stops.

**It was tried, but not with real telephones.** We played calls on one machine, with the development versions of Kamailio and rtpengine
from the end of December 2026. The calls came from SIPp, a program that makes test calls. [What we saw, and with which versions](#tried), and
[what nobody has tried](#not-tried), are below. Try it with your own telephones before you record anybody.

## How it fits together

| Part | What it does |
|---|---|
| **Kamailio** | Sets up the call. It tells rtpengine to play the text, and starts a script for each event |
| **rtpengine** | Carries the voice. It plays the text, and tells Kamailio which key was pressed |
| **The script `send`** | Reports each event to consent-server |
| **The gate,** a part of `consent-client` | Asks consent-server, and lets rtpengine record only while there is a yes |

Kamailio never starts a recording. Only the gate does.

## What you need

- A running server: [run it as a service](@/docs/service.md). For a try, the trial of [get started](@/docs/getting-started.md) is enough.
- `consent-client` and `jq` on the machine of Kamailio and rtpengine. If these are two machines, the gate goes beside rtpengine.
- Two tokens: one with the right `evidence` for the reports, and one with `ask` and `record` for the gate. In the trial they are
  `phone.token` and `recorder.token`.
- Telephones that send a key as an event (RFC 4733, in many menus "RFC 2833"). Most do. A key that comes as SIP INFO, or as a tone only,
  is not heard here.
- **Is your version older?** We tried only the development versions, no released ones. Compare the names of the settings and of the functions
  with the documentation of your version.

## 1. The scripts {#send}

Make `report` and `send` as on [connect a telephone system](@/docs/connect.md#one-script-for-all-reports), and try them there. `report` sends one
report. `send` calls it again until the server has answered, because a no must not get lost.

For real calls, put `phone`, `report`, `send`, the token and `ca.pem` into `/srv/consent`, with an empty folder `calls`. All of it belongs to the
user of Kamailio, and nobody else can read it. In `phone`, write the address of your server.

## 2. The text

Record what people hear, for example: "We would like to record this call. Press 1 for yes, or 2 for no. If you press nothing, we do
not record." [How to ask fairly](@/docs/asking.md) says what belongs into it.

Save it as `/srv/consent-texts/record-en.wav`: 8000 samples a second, one channel, 16 bits. That is what we tried. rtpengine has to be able to
read the file.

The rules of your server and the script `report` name the text too, as `record-en`, version 1. If you change the text, change the version in both:
[rules](@/docs/rules.md).

## 3. rtpengine

These lines belong into the file that rtpengine starts with, in the part `[rtpengine]`. Mostly it is `/etc/rtpengine/rtpengine.conf`:

```ini
listen-ng = 127.0.0.1:2223
dtmf-log-dest = 127.0.0.1:2224
recording-dir = /var/spool/rtpengine
recording-method = pcap
```

| Line | Why |
|---|---|
| `listen-ng` | Kamailio and the gate give their orders here. **Whoever reaches it can record,** so only this machine may |
| `dtmf-log-dest` | Here Kamailio hears of each key |
| `recording-method` | The gate can only read `pcap`. The example file of rtpengine has `proc` |

## 4. Kamailio

**[Download the whole file that we tried](/kamailio.cfg).** It is a small proxy for a try, without any login, so never let the internet reach it.
For your own configuration, take the parts marked with `consent`. Here they are.

**Four modules and their settings.** `htable` is a table in memory. It keeps which line of a call is which, and whose question runs:

```text
loadmodule "dialog.so"
loadmodule "htable.so"
loadmodule "exec.so"
loadmodule "rtpengine.so"
```

```ini
modparam("rtpengine", "rtpengine_sock", "udp:127.0.0.1:2223")
modparam("rtpengine", "dtmf_events_sock", "127.0.0.1:2224")
# Who pressed which key, and when.
modparam("rtpengine", "dtmf_event_callid", "$avp(key_call)")
modparam("rtpengine", "dtmf_event_source_tag", "$avp(key_tag)")
modparam("rtpengine", "dtmf_event_timestamp", "$avp(key_time)")
modparam("rtpengine", "dtmf_event", "$avp(key)")
# Which line of the call has which tag, for a day.
modparam("htable", "htable", "line=>size=10;autoexpire=86400;")
# Whose question runs now. After 30 seconds a 1 is no yes any more.
modparam("htable", "htable", "asked=>size=10;autoexpire=30;")
```

**A new call,** before `t_relay()`. `$ci` is the Call-ID, the name that the telephone gave to the call:

```ini
    # consent: the names go to a shell later, so nothing else may be in them.
    if (!($ci =~ "^[A-Za-z0-9@._-]+$") || !($ft =~ "^[A-Za-z0-9._-]+$")) {
        xlog("L_WARN", "consent: a name that cannot be reported, so nobody is recorded\n");
    } else {
        dlg_manage();
    }
```

**Do not leave this check out.** The caller chooses the Call-ID. Without the check, a stranger can put a command into it, and your machine
runs it. A call with another name goes on as usual, and is not recorded.

**The call is up,** where you handle requests inside a call:

```ini
        # consent: the call is up, so ask both people, once.
        if (is_method("ACK") && is_known_dlg() && $dlg_var(asked) == $null) {
            $dlg_var(asked) = "1";
            route(ASK);
        }
```

**The question and the reports,** as routes of their own:

```ini
# consent: both have to hear the text, each on their own line.
route[ASK] {
    $sht(asked=>$ci) = 1;
    play_media("file=/srv/consent-texts/record-en.wav block-egress from-tag=$ft");
    play_media("file=/srv/consent-texts/record-en.wav block-egress from-tag=$tt");
}

# consent: somebody has answered the call. Line 0 calls, line 1 answers.
event_route[dialog:start] {
    if (!($tt =~ "^[A-Za-z0-9._-]+$")) exit;
    $sht(line=>$ci::$ft) = 0;
    $sht(line=>$ci::$tt) = 1;
    exec_cmd("/srv/consent/send begin $ci &");
}

# consent: somebody pressed a key.
event_route[rtpengine:dtmf-event] {
    # rtpengine tells of every call. Only one that was reported has a line.
    if ($sht(line=>$avp(key_call)::$avp(key_tag)) == $null) exit;
    if (!($avp(key_call) =~ "^[A-Za-z0-9@._-]+$")) exit;
    $var(line) = $sht(line=>$avp(key_call)::$avp(key_tag));
    if ($avp(key) == "1" && $sht(asked=>$avp(key_call)) != $null) {
        exec_cmd("/srv/consent/send yes $avp(key_call) $var(line) &");
    } else if ($avp(key) == "2") {
        # At once, also if consent-server does not answer.
        stop_recording("call-id=$avp(key_call)");
        exec_cmd("/srv/consent/send no $avp(key_call) $var(line) &");
    }
}

# consent: the call is over, or nobody has heard of it for a long time.
event_route[dialog:end] {
    exec_cmd("/srv/consent/send end $dlg(callid) &");
}
```

- **`block-egress` keeps the other voice away** while the text plays. Without it, a telephone gets the text and the other person at the same time.
- **A 1 counts only for 30 seconds after the question.** Later it can be meant for the voice menu of a bank.
- **A 2 counts for the whole call.** It is a no, so a mistake does no harm.
- **The `&` at the end is needed.** Without it, one of the few processes of Kamailio waits until the script has ended.

Check your file before you start Kamailio with it:

<!-- docs-test: skip it needs a Kamailio -->
```sh
kamailio -c -f /etc/kamailio/kamailio.cfg
```

It says `config file ok, exiting...`.

## 5. Start the gate

On the machine of rtpengine, with a user who may read and delete in the recording folder:

<!-- docs-test: skip it needs an rtpengine -->
```sh
consent-client gate --url https://consent.example:8445 --token-file recorder.token \
  --recorder relay-1 --rtpengine 127.0.0.1:2223 \
  --recording-dir /var/spool/rtpengine --out /srv/recordings
```

`relay-1` is the name that `report` sends as `recorder`. Both have to be the same. [More about the gate](@/docs/connect.md#rtpengine),
and [what deletes a recording later](@/docs/files.md#rtpengine).

## 6. The first call

Call from one telephone to another, and press 1 on both. Then press 2 on one. `reports.log` of our call:

```text
11:29:09 begin 1-128@127.0.0.1
11:29:12 yes 1-128@127.0.0.1 0
{"records":[{"handle":"rec_…","purpose":"record"}],"reference":"5235010893","second_copy":true}
11:29:15 yes 1-128@127.0.0.1 1
{"records":[{"handle":"rec_…","purpose":"record"}],"reference":"3204226412","second_copy":true}
11:29:19 no 1-128@127.0.0.1 1
{"records":[{"handle":"rec_…","purpose":"record"}],"second_copy":true}
```

Behind each `…` is the rest of a long name. The gate says when it records:

```text
consent-client: gate: ses_…: is recorded
consent-client: gate: ses_…: stops: refused
```

The recording is in the folder of `--out`, one file for each stretch. Each file has the packets of the voices, in the format `pcap`.
Wireshark can open it and play them.

## What we saw {#tried}

On 30 December 2026 we took the newest state of the branch `master` of each project, and built it from source on Debian 13, on a machine with
an ARM processor. consent-server and `consent-client` were version 0.4.0.

| Program | Calls itself | Commit |
|---|---|---|
| Kamailio | 6.2.0-pre0 | [`d6f794c`](https://github.com/kamailio/kamailio/commit/d6f794c10f50fe13befaceeeb3bb9679f45f7898) |
| rtpengine | master | [`a5ec7ea`](https://github.com/sipwise/rtpengine/commit/a5ec7ea87bb7057e54a891dfefe0f78b2982b456) |
| SIPp | master | [`4124518`](https://github.com/SIPp/sipp/commit/412451842dbfc7f9fe394cf5dba2c86c9de21041) |

| What we did | What happened |
|---|---|
| Nobody pressed a key | No recording |
| Only the caller pressed 1 | No recording |
| Both pressed 1 | The recording began, within about 3 seconds |
| One pressed 2 | It stopped. The last packet came at most 0.2 seconds after the key |
| Then both pressed 1 again, within the 30 seconds | A new recording, in a second file |
| Both pressed 1 more than 30 seconds after the question | No recording |
| A third person was reported with `./send joins` | It stopped. After their yes it began again |
| consent-server was stopped in a recording | It ended after about 58 seconds, the rest of the last yes. When the server was back, it began again, because both had said yes |
| The same, and one pressed 2 meanwhile | It stopped, 0.2 seconds after the key. The no arrived when the server was back |
| consent-server was down when the call began | No recording, also when the server was back |
| A Call-ID with a command in it | The command did not run. The call went on, without a recording |

## A third person {#third}

Kamailio passes a call on from one telephone to another. It does not see who joins in a conference, because that happens in another
program. **That program has to report it,** with `./send joins CALL-ID`. If it cannot, do not record calls that can become a conference.

A transfer can be a new call with a new Call-ID. Then both people are asked again in that call.

## What nobody has tried {#not-tried}

- Real telephones, a telephone company, and more than one call at the same time.
- Encrypted voice (SRTP), and telephones behind a router (NAT).
- The kernel module of rtpengine. We ran it without, with `table = -1`.
- The programs as services with their own users. We ran all of them as one normal user.
- A transfer, a call that rings at several telephones, and two machines for Kamailio and rtpengine.
- Other versions of Kamailio or rtpengine, and so no released version.

**Three limits that we know:**

- **Kamailio forgets the lines when it starts again.** Then a 2 in a call from before is not heard. So restart it only when no call is
  up, or stop the gate first and start it when these calls are over.
- **After a time without the server, the recording can begin again for a moment.** Somebody pressed 2 while the server was down. When it is
  back, the gate can ask before the no has arrived. That does no harm: the no says when the key was pressed, and the gate hands on nothing from
  after that time. We tried it with a no that arrived seven seconds late. Only what was handed on before the no arrived cannot be taken back, for
  example if the call was over by then.
- **A no that still waits for the server is lost if the machine stops.** Such calls are over then too, if rtpengine runs on it.

## If it does not work

| What you see | Look here |
|---|---|
| Nobody hears a text | Can rtpengine read the file? Look into its log |
| `reports.log` has no `yes` | The telephone does not send the key as an event, or it was pressed after 30 seconds |
| The keys do not arrive | Are all four `dtmf_event` settings there? |
| `No such file or directory` with `calls/`, again and again | The report `begin` did not arrive. Look at the lines above it. Once or twice is harmless: `send` tries again |
| `begin` and `yes` are there, and no recording | Does the gate have the same name as `recorder` in `report`? Did both press 1? |
| `recv error from RTPEngine` with `Connection refused` | rtpengine does not run, or has another `listen-ng` |

After that, go through [before the first real call](@/docs/connect.md#before-the-first-real-call).

## Next

- [Connect a telephone system](@/docs/connect.md): the reports, and the gate in detail.
- [Stop, delete, hold](@/docs/stop.md): what people can ask for after the call.
- The documentation of the development version of Kamailio: [rtpengine](https://www.kamailio.org/docs/modules/devel/modules/rtpengine.html),
  [dialog](https://www.kamailio.org/docs/modules/devel/modules/dialog.html) and
  [exec](https://www.kamailio.org/docs/modules/devel/modules/exec.html). And of
  [rtpengine](https://rtpengine.readthedocs.io/en/latest/).
