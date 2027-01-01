+++
title = "Get started"
description = "Play a call with two people on your own machine: a question, a yes, a no, and what the recorder is told each time. No telephone system needed."
weight = 1

[extra]
group = "start"
+++

On this page you run consent-server on your own machine, and play both sides: the telephone system, which
reports who pressed which key, and the recorder, which asks "may I record?". You see a no, a yes, and what
happens when somebody changes their mind.

Nothing is recorded here, and no telephone rings. For real calls you have to build the part that you play here as the
telephone system: [what you have to build](@/docs/about.md#what-you-have-to-build).

**You need** Linux on x86_64 or aarch64, two terminals, `curl`, and `jq`, which reads JSON. On Debian and Ubuntu,
`sudo apt install curl jq` gets both. On another Unix, [build the programs with cargo](@/docs/install.md#cargo).

A box with the label **Run** has a command to type or to copy. The box **Output** below it shows what the command
prints. `<words>` stands for text that is different for you, and `…` for lines that you do not need now. If there
is no box **Output**, the command prints nothing.

## 1. Install the programs

<!-- docs-test: skip it installs the published programs, and the test runs those of this tree -->
```sh
url=https://github.com/NormB/consent-server/releases/download
cpu=$(uname -m)-unknown-linux-musl
curl -fsSL $url/consent-server-v0.4.2/consent-server-0.4.2-$cpu.tar.gz | tar -xz
curl -fsSL $url/consent-client-v0.4.2/consent-client-0.4.2-$cpu.tar.gz | tar -xz
export PATH="$PWD/consent-server-0.4.2-$cpu:$PWD/consent-client-0.4.2-$cpu:$PATH"
```

This puts them into the directory where you are, for this terminal only. It is enough for a try. [Install](@/docs/install.md) has the way for a machine that
stays, with checksums and packages. Now both programs answer:

```sh
consent-server --version
consent-client --version
```

```text
consent-server <version>
consent-client <version>
```

`consent-server` is the server. `consent-client` sends requests to it.

## 2. Start the trial

A small script makes a certificate, a database and rules, starts the server, and reports a call with two people.
Get it, and [read it first](https://github.com/NormB/consent-server/blob/main/website/static/try.sh) if you like:

<!-- docs-test: copy website/static/try.sh -->
```sh
curl -fsSO https://consent-server.com/try.sh
```

<!-- docs-test: background Ctrl-C here stops the server. -->
```sh
sh try.sh
```

```text
THIS IS A TRIAL, for this machine only and not for real calls.
All of it is in the folder consent-try. To remove it: rm -r consent-try
…
$ ./phone GET /health
{"ready":true}
…
READY. Two people are in a call. Open a second terminal:
  cd '<directory>'
…
Ctrl-C here stops the server.
```

It takes some seconds, and on a busy machine half a minute. The command `consent-server init` is the slow one.

The script prints each command before it runs it. Those are the lines that are left out here, and
[what the script did](@/docs/by-hand.md) explains them. You need no `sudo`, only programs on this machine can
reach the server, and all files are in the folder `consent-try`.

The server keeps this terminal. **Open a second one** and go to the same directory as before. The new terminal does not
know the programs yet:

<!-- docs-test: skip the test has the programs of this tree in its PATH -->
```sh
cpu=$(uname -m)-unknown-linux-musl
export PATH="$PWD/consent-server-0.4.2-$cpu:$PWD/consent-client-0.4.2-$cpu:$PATH"
```

Then go into the folder of the trial:

```sh
cd consent-try
```

All that follows is typed there.

## 3. Nobody was asked yet: no

Two people are in the call, and the server counts their lines from 0. The caller is line 0, and whoever answers is
line 1. If that is your colleague, they have to agree too: in this trial everybody in the call counts.

`./may-i` asks as the recorder:

<!-- docs-test: exit 1 -->
```sh
./may-i
```

```text
{"allow":false,"position":{"epoch":"<letters>","seq":<number>},"reasons":[{"code":"no-record","party":0},{"code":"no-record","party":1}],"rules":1}
```

`"allow":false` is the no. `reasons` says why: `no-record` means that there is no answer of line 0, and none
of line 1. You can ignore `position` and `rules`: they say how far the database was, and which version of your
rules was used.

A no is not an error. The exit status of the command is 0 for a yes and 1 for a no. `echo $?` right after it shows
the number. The status is also 1 if the server refused the question, for example because the name of the call is
wrong. For a recorder both mean: do not record. To find the fault, a script has to
[tell them apart](@/docs/errors.md#error-or-no).

## 4. One of two agrees: still no

Your telephone system would now play a text such as "May we record this call? Press 1 for yes, 2 for no".
The caller presses 1. `./press` reports it, `0` is the line and `true` the yes:

```sh
./press 0 true
```

```text
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"reference":"<digits>","second_copy":true}
```

The yes is on file. `reference` has ten digits. A real telephone system reads them to the caller, who can use
them later to [take the yes back](@/docs/how-it-works.md#after-the-call). Each line gets its own, and each new yes
gives another one. Read out the one that came last. If somebody wrote down an earlier one of the same line, it works
too.

`second_copy` says that the second list of all noes, on another disk in a real installation, is up to date.

<!-- docs-test: exit 1 -->
```sh
./may-i
```

```text
{"allow":false,"position":{"epoch":"<letters>","seq":<number>},"reasons":[{"code":"no-record","party":1}],"rules":1}
```

Only line 1 is missing now.

## 5. Both agree: yes

```sh
./press 1 true
./may-i | jq .
```

```text
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"reference":"<digits>","second_copy":true}
{
  "agreed_since": "<time>",
  "allow": true,
  "basis": [
    {
      "level": 0,
      "method": "claim",
      "party": 0,
      "record": "rec_<letters>"
    },
    {
      "level": 0,
      "method": "claim",
      "party": 1,
      "record": "rec_<letters>"
    }
  ],
  "decision": "dec_<letters>",
  "max_age_s": 60,
  "position": {
    "epoch": "<letters>",
    "seq": <number>
  },
  "rules": 1
}
```

| Name | What it says |
|---|---|
| `allow` | Yes, this call may be recorded |
| `max_age_s` | For 60 seconds, counted from when the question was sent. The recorder has to ask again before they are over |
| `agreed_since` | From when on everybody had agreed. The yes does not cover what was recorded before that |
| `basis` | What the yes rests on: one reported answer for each line. [Level 0](@/docs/glossary.md#level) and `claim` mean that nobody checked who it was |
| `decision` | The name of this answer. The server keeps a list of who was told yes |

You can leave the rest alone for now.

**When to ask again?** After about half of the time, so after 30 seconds. `consent-client run` does it like that. Then
there is time to try once more if an answer is slow. If none comes, the yes that you have is good until its 60
seconds are over. Then the recorder has to stop.

## 6. Somebody changes their mind: no

The caller presses 2:

```sh
./press 0 false
```

```text
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"second_copy":true}
```

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"refused","party":0}]}
```

The part `| jq -c ...` shows only what matters here. One no is enough, although line 1 still agrees.

**The recorder has to stop now.** It hears of the no when it asks the next time, so up to 60 seconds can be
recorded after the no. If that is too long for you, let your telephone system stop the recorder itself when
somebody presses 2.

### And what was recorded before the no? {#before-the-no}

**The server does not decide that.** `refused` says that there is no yes from now on. It says nothing about the
minutes before. Whether you may keep them or have to delete them, the law and your own rules decide. Settle it
before your first real call.

What the recorder should do in any case: stop, close the file, and write down beside it the name of the call, when it
got its last yes, and when it got the no. The no came between the two. Your telephone
system knows the exact time: it sends it as `at`.

It is different if the reason is `deleted`. Then somebody has asked for the deletion of the call, and
[the table of reasons](@/docs/errors.md#reasons) says what to do.

## 7. A new yes

To get back to a yes, the same line has to say yes again, **after** its no. The script writes down the time in
whole seconds, so let one pass:

```sh
sleep 1
./press 0 true
```

```text
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"reference":"<digits>","second_copy":true}
```

```sh
./may-i | jq -c '{allow, max_age_s}'
```

```text
{"allow":true,"max_age_s":60}
```

## What you have now

You have seen each kind of answer that a recorder gets, and why. In a real installation:

- **Your telephone system** plays the text, and reports the call and the keys, as `phone` and `press` did. You have to
  build this part: [ask people, and report the answer](@/docs/asking.md).
- **Your recorder** asks what `may-i` asked, before it begins and then every 30 seconds:
  [what a recorder does](@/docs/recorder.md). For the media relay rtpengine there is a
  [ready program](@/docs/connect.md#rtpengine).

**A yes does not make a recording lawful.** It says that a yes was reported for everybody who had to agree. In
this trial nobody checked who pressed the key, and you pressed all of them.
[What a yes means](@/docs/what-a-yes-means.md) says what stays your responsibility.

When you have finished, stop the server with Ctrl-C in the first terminal, and remove everything with
`rm -r consent-try` in the directory where `try.sh` is.

To see the whole call once more without typing, run `sh try.sh --play`. It plays it by itself, prints each
command and each answer, and removes its files at the end.

## If it does not work

Look for your message here, or in [when something goes wrong](@/docs/errors.md):

- [`command not found`](@/docs/errors.md#command-not-found)
- [`the body: expected value`](@/docs/errors.md#bad-request): `press` takes only `true` or `false`
- [`consent-try is there already`](@/docs/errors.md#not-empty)
- [`the server did not start`](@/docs/errors.md#address-in-use): most often the port is taken
- [`Connection refused`](@/docs/errors.md#connection-refused): the server does not run
- [`No such file or directory`](@/docs/errors.md#wrong-directory): you are not in `consent-try`
- [`409 late`](@/docs/errors.md#late): the clock is wrong, or the answer came too late
- [`409 said-before`](@/docs/errors.md#said-before): the yes was not after the no

## Next

- [What the script did](@/docs/by-hand.md): the same by hand, and the way to a real server.
- [Ask people, and report the answer](@/docs/asking.md): the next step on the way to real calls.
- [Stop, delete, hold](@/docs/stop.md): somebody takes back their yes after the call.
- [How it works](@/docs/how-it-works.md): a real call, from the first word to the last copy.
- [Glossary](@/docs/glossary.md): each word of these pages in two or three sentences.
