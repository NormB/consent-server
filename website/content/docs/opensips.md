+++
title = "OpenSIPS with rtpengine"
description = "OpenSIPS asks both people of a call, reports the keys that they press, and the gate records only after a yes."
weight = 20

[extra]
group = "guides"
+++

This guide is for you if OpenSIPS already sends your calls through rtpengine. At the end, both people of a call hear a text. If both
press 1, the call is recorded. If one presses 2, the recording stops. Do you have Kamailio? It has [its own guide](@/docs/kamailio.md).

**It was tried, but not with real telephones.** We played calls on one machine, with the development versions of OpenSIPS and rtpengine
from the end of December 2026. The calls came from SIPp, a program that makes test calls. [What we saw, and with which versions](#tried), and
[what nobody has tried](#not-tried), are below. Try it with your own telephones before you record anybody.

## How it fits together

| Part | What it does |
|---|---|
| **OpenSIPS** | Sets up the call. It tells rtpengine to play the text, and starts a script for each event |
| **rtpengine** | Carries the voice. It plays the text, and tells OpenSIPS which key was pressed |
| **The script `send`** | Reports each event to consent-server |
| **The gate,** a part of `consent-client` | Asks consent-server, and lets rtpengine record only while there is a yes |

OpenSIPS never starts a recording. Only the gate does.

## What you need

- A running server: [run it as a service](@/docs/service.md). For a try, the trial of [get started](@/docs/getting-started.md) is enough.
- `consent-client` and `jq` on the machine of OpenSIPS and rtpengine. If these are two machines, the gate goes beside rtpengine.
- Two tokens: one with the right `evidence` for the reports, and one with `ask` and `record` for the gate. In the trial they are
  `phone.token` and `recorder.token`.
- Telephones that send a key as an event (RFC 4733, in many menus "RFC 2833"). We tried nothing else.
- **Is your version older?** We tried only the development versions, no released ones. Compare the names of the settings and of the functions
  with the documentation of your version.

## 1. The scripts

Make `report` and `send` as on [connect a telephone system](@/docs/connect.md#one-script-for-all-reports), and try them there. `report` sends one
report. `send` calls it again until the server has answered, because a no must not get lost.

For real calls, put `phone`, `report`, `send`, the token and `ca.pem` into `/srv/consent`, with an empty folder `calls`. All of it belongs to the
user of OpenSIPS, and nobody else can read it. In `phone`, write the address of your server.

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
| `listen-ng` | OpenSIPS and the gate give their orders here. **Whoever reaches it can record,** so only this machine may |
| `dtmf-log-dest` | Here OpenSIPS hears of each key |
| `recording-method` | The gate can only read `pcap`. The example file of rtpengine has `proc` |

## 4. OpenSIPS

**[Download the whole file that we tried](/opensips.cfg).** It is a small proxy for a try, without any login, so never let the internet reach it.
For your own configuration, take the parts marked with `consent`. Here they are.

**Where the modules are.** If you start with our file, look at its line `mpath`. It has the folder of the packages for Debian and Ubuntu on
x86-64. If you built OpenSIPS yourself, it is mostly `/usr/local/lib64/opensips/modules/`.

**Four modules and their settings.** `cachedb_local` is a table in memory. It keeps which line of a call is which, and whose question runs:

```ini
loadmodule "dialog.so"
loadmodule "cachedb_local.so"
loadmodule "exec.so"
loadmodule "rtpengine.so"

modparam("rtpengine", "rtpengine_sock", "udp:127.0.0.1:2223")
modparam("rtpengine", "notification_sock", "127.0.0.1:2224")
```

**A new call,** before `t_relay()`. `$ci` is the Call-ID, the name that the telephone gave to the call:

```ini
    # consent: the names go to a shell later, so nothing else may be in them.
    if (!($ci =~ "^[A-Za-z0-9@._-]+$") || !($ft =~ "^[A-Za-z0-9._-]+$")) {
        xlog("L_WARN", "consent: a name that cannot be reported, so nobody is recorded\n");
    } else {
        create_dialog();
    }
```

**Do not leave this check out, nor the ones below.** The caller chooses the Call-ID. Without a check, a stranger can put a command into it, and
your machine runs it. A call with another name goes on as usual, and is not recorded.

**The call is up,** where you handle requests inside a call:

```ini
        # consent: the call is up, so ask both people, once.
        if (is_method("ACK") && $DLG_did != NULL && $dlg_val(asked) == NULL) {
            $dlg_val(asked) = "1";
            route(ask);
        }
```

**The question and the reports,** as routes of their own:

```ini
# consent: both have to hear the text, each on their own line.
# For 30 seconds a 1 is a yes. Later it can be meant for something else.
route[ask] {
    cache_store("local", "asked_$ci", "1", 30);
    rtpengine_play_media("file=/srv/consent-texts/record-en.wav block-egress from-tag=$ft");
    rtpengine_play_media("file=/srv/consent-texts/record-en.wav block-egress from-tag=$tt");
}

# consent: 3 is a call that somebody has answered, and 5 one that is over.
event_route[E_DLG_STATE_CHANGED] {
    if (!($param(callid) =~ "^[A-Za-z0-9@._-]+$")) exit;
    if ($param(new_state) == 3) {
        # Line 0 calls, line 1 answers. The table keeps it for a day.
        cache_store("local", "line_$param(callid) $param(from_tag)", "0", 86400);
        cache_store("local", "line_$param(callid) $param(to_tag)", "1", 86400);
        exec("/srv/consent/send begin $param(callid) > /dev/null 2>&1 &");
    } else if ($param(new_state) == 5 && $param(old_state) >= 3) {
        exec("/srv/consent/send end $param(callid) > /dev/null 2>&1 &");
    }
}

# consent: somebody pressed a key.
event_route[E_RTPENGINE_NOTIFICATION] {
    # rtpengine tells of every call. Only one that was reported has a line.
    if (!($param(callid) =~ "^[A-Za-z0-9@._-]+$")) exit;
    if (!cache_fetch("local", "line_$param(callid) $param(source_tag)", $var(line))) exit;
    if ($param(event) == 1 && cache_fetch("local", "asked_$param(callid)", $var(asked))) {
        exec("/srv/consent/send yes $param(callid) $var(line) > /dev/null 2>&1 &");
    } else if ($param(event) == 2) {
        # At once, also if consent-server does not answer.
        rtpengine_stop_recording("call-id=$param(callid)");
        exec("/srv/consent/send no $param(callid) $var(line) > /dev/null 2>&1 &");
    }
}
```

- **`block-egress` keeps the other voice away** while the text plays. Without it, a telephone gets the text and the other person at the same time.
- **A 1 counts only for 30 seconds after the question.** Later it can be meant for the voice menu of a bank.
- **A 2 counts for the whole call.** It is a no, so a mistake does no harm.
- **Keep the `&` at the end.** Without it, one of the few processes of OpenSIPS waits until the script has ended.

Check your file before you start OpenSIPS with it:

<!-- docs-test: skip it needs an OpenSIPS -->
```sh
opensips -C -f /etc/opensips/opensips.cfg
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
11:29:09 begin 1-127@127.0.0.1
11:29:13 yes 1-127@127.0.0.1 0
{"records":[{"handle":"rec_…","purpose":"record"}],"reference":"3226568191","second_copy":true}
11:29:15 yes 1-127@127.0.0.1 1
{"records":[{"handle":"rec_…","purpose":"record"}],"reference":"2347079386","second_copy":true}
11:29:19 no 1-127@127.0.0.1 1
{"records":[{"handle":"rec_…","purpose":"record"}],"second_copy":true}
```

Behind each `…` is the rest of a long name. The gate says when it records:

```text
consent-client: gate: ses_…: is recorded
consent-client: gate: ses_…: stops: refused
```

The recording is in the folder of `--out`, one file for each stretch. Each file has the packets of the voices, in the format `pcap`, which
Wireshark reads.

## What we saw {#tried}

On 30 December 2026 we took the newest state of the branch `master` of each project, and built it from source on Debian 13, on a machine with
an ARM processor. consent-server and `consent-client` were version 0.4.0.

| Program | Calls itself | Commit |
|---|---|---|
| OpenSIPS | 4.1.0-dev | [`5ab2d23`](https://github.com/OpenSIPS/opensips/commit/5ab2d233306b0e0456b98c246058f9ea42d83a1e) |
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

OpenSIPS passes a call on from one telephone to another. It does not see who joins in a conference, because that happens in another
program. **That program has to report it,** with `./send joins CALL-ID`. If it cannot, do not record calls that can become a conference.

A transfer can be a new call with a new Call-ID. Then both people are asked again in that call.

## What nobody has tried {#not-tried}

- Real telephones, a telephone company, and more than one call at the same time.
- Encrypted voice (SRTP), and telephones behind a router (NAT).
- The kernel module of rtpengine. We ran it without, with `table = -1`.
- The programs as services with their own users. We ran all of them as one normal user.
- A transfer, a call that rings at several telephones, and two machines for OpenSIPS and rtpengine.
- The module `rtp_relay`, and calls that go through the B2B modules of OpenSIPS.
- Other versions of OpenSIPS or rtpengine, and so no released version.

**Three limits that we know:**

- **OpenSIPS forgets the lines when it starts again.** Then a 2 in a call from before is not heard. So restart it only when no call is
  up, or stop the gate first and start it when these calls are over.
- **After a time without the server, the recording can begin again for a moment.** Somebody pressed 2 while the server was down. When it is
  back, the gate can ask before the no has arrived. That does no harm: the no says when the key was pressed, and the gate hands on nothing from
  after that time. We tried it with a no that arrived seven seconds late. Only what was handed on before the no arrived cannot be taken back, for
  example if the call was over by then.
- **A no that still waits for the server is lost if the machine stops.** Such calls are over then too, if rtpengine runs on it.

## If it does not work

| What you see | Look here |
|---|---|
| `could not open module` | `mpath` is not the folder where the modules of your OpenSIPS are |
| Nobody hears a text | Can rtpengine read the file? Look into its log |
| `reports.log` has no `yes` | The telephone does not send the key as an event, or it was pressed after 30 seconds. The log of OpenSIPS has a line with `"type":"DTMF"` for each key that arrived |
| `No such file or directory` with `calls/`, again and again | The report `begin` did not arrive. Look at the lines above it. Once or twice is harmless: `send` tries again |
| `proxy … does not respond, disable it` | rtpengine did not answer in time. OpenSIPS leaves it out for a while: then nobody hears a text, and nobody is recorded |
| `begin` and `yes` are there, and no recording | Does the gate have the same name as `recorder` in `report`? Did both press 1? |

After that, go through [before the first real call](@/docs/connect.md#before-the-first-real-call).

## Next

- [Connect a telephone system](@/docs/connect.md): the reports, and the gate in detail.
- [Stop, delete, hold](@/docs/stop.md): what people can ask for after the call.
- The documentation of the development version of OpenSIPS: [rtpengine](https://docs.opensips.org/manual/devel/modules/rtpengine),
  [dialog](https://docs.opensips.org/manual/devel/modules/dialog) and [exec](https://docs.opensips.org/manual/devel/modules/exec).
  And of [rtpengine](https://rtpengine.readthedocs.io/en/latest/).
