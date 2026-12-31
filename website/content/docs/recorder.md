+++
title = "What a recorder does"
description = "After a yes, after a no, when somebody changes their mind in the middle, and when the server does not answer."
weight = 12

[extra]
group = "guides"
+++

This page is for whoever runs or writes the program that records. The server never starts or stops a recording. **Your
recorder asks, and does what the answer says.**

## In short

| What happens | What the recorder does |
|---|---|
| A call begins | It asks "may I?", and does not record yet |
| The answer is a no | It does not record. It asks again when something can have changed, for example every few seconds while the text is played |
| The answer is a yes | It records, for at most `max_age_s` seconds, counted from when it **sent** the question |
| Half of that time is over | It asks again. A new yes gives the full time again |
| The answer is a no while it records | It stops at once and closes the file |
| No answer comes | It records on with the yes that it has, to the end of its time, and asks again meanwhile. Then it stops |
| A yes comes after a no | It begins a new file |
| The call is over | It stops, and asks which part of the file it may keep |

An error is never a yes. That holds for a wrong token, for a server that is `not-ready`, and for an answer that your
program does not understand.

The easy way is to let `consent-client` do all this. You only name the command that records.

## Let a program do it

The commands use the trial of [get started](@/docs/getting-started.md). Leave it running, and type them in the
folder `consent-try`. First a new call with one person and a voice menu:

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
```

Then two small scripts. `stand-in` takes the place of a real recorder: it writes the time into a file, once a
second. `if-yes` starts any command only after a yes:

```sh
cat > stand-in <<'END'
#!/bin/sh
# stand-in: "records" the time, once a second, until it is told to stop
while date -u +%Y-%m-%dT%H:%M:%SZ; do sleep 1; done >> recording.txt
END
cat > if-yes <<'END'
#!/bin/sh
# if-yes COMMAND: runs this command only while the call may be recorded
exec consent-client run --url https://localhost:8445 --ca tls/ca.pem \
  --token-file recorder.token --session "$(cat call)" --purpose record -- "$@"
END
chmod +x stand-in if-yes
```

### Before the yes

<!-- docs-test: stderr; exit 1 -->
```sh
./if-yes ./stand-in
```

```text
consent-client: no: no-record
```

Nobody has answered, so the command was not started. There is no file `recording.txt`.

### After a yes, and a no in the middle

The caller presses 1, and the recording begins. After 5 seconds they change their mind. The first line of the second
box does that, so that you need no third terminal. **It takes about half a minute:**

```sh
./press 0 true > yes.json
```

<!-- docs-test: stderr; exit 1 -->
```sh
(sleep 5; ./press 0 false > no.json) &
./if-yes ./stand-in
```

```text
consent-client: the yes has ended, and the command was ended
```

`consent-client` asked again after 30 seconds, got the no, and ended the command. The file has one line for each second:

```sh
wc -l < recording.txt
```

```text
<number>
```

It is about 30, and not 5. So about 25 seconds were recorded after the no. [Which part may be kept](#keep) says how to find them. If you want to stop
sooner, let your telephone system end the recorder at the moment of the no.

### How the command ends

| What happens | What `consent-client run` does |
|---|---|
| The server says no | It tells the command to end (SIGTERM). What still runs after 5 seconds is killed |
| The server does not answer | The yes that it has goes on. About 5 seconds before its time is over, it tells the command to end. What still runs at the end of the time is killed |
| The command ends by itself, because the call is over | It tells the server that the use has ended. Exit status 0 if that of the command was 0, else 1 |
| `consent-client` itself is ended or killed | The command is ended too |

The exit status is also 1 if there was no yes. The message says which it was. So put a real recorder in the
place of `stand-in` only if it closes its file well when it gets SIGTERM. Try that first.

`run` does not begin again after a new yes. Your telephone system has to start it again, with a new file.

## Which part may be kept {#keep}

A recorder always hears of a no a little late. So after the call, ask in which times the consent was there. The token
needs the right `record` for that:

```sh
cat > recorder <<'END'
#!/bin/sh
# recorder METHOD ADDRESS [JSON]: sends a request as the recorder
exec consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file recorder.token "$@"
END
chmod +x recorder
./recorder POST "/v1/sessions/$(cat call)/agreed" '{"purpose": "record"}' | jq '{state, intervals}'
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

There is one interval: from the yes to the no. If a no arrives late, its interval ends when it was said, not when it arrived. What an answer gave you
before that, nobody can take back. So ask again just before you hand the recording on. **What was recorded outside of the intervals had no consent.** Cut it
away. `"until": null` means that the consent has not ended.

The times are those of the server's clock. Compare it with that of the recorder: `now` in the full answer is the
time at which the server answered.

| `state` | What to do |
|---|---|
| `ok` | Keep what lies in the intervals. If there are none, keep nothing |
| `deleted` | Somebody asked for the deletion of the call. Delete all that you have of it. [A program can do it](@/docs/files.md) |
| `disputed` | Somebody said "that was not me". Hand on nothing, delete nothing, and ask again when your staff has decided |
| `not-ready` | The server is not sure. Hand on nothing, delete nothing, and ask again later |

**If `"held": true` stands in any answer, delete nothing of this call yet,** whatever else the answer says. Somebody of
your staff has put it [on hold](@/docs/stop.md#hold), or there is a [dispute](@/docs/disputes.md). Hand nothing of it on
either. Ask again until `held` is gone.

**Is a yes to the end of the interval a permission to keep the file?** It says that the consent was there while you
recorded. Whether you have to delete the part before a no as well, the law and your own rules decide.
[More about that](@/docs/getting-started.md#before-the-no).

## Write your own

If `run` does not fit, send the requests yourself. First back to a yes, then the question:

```sh
sleep 1
./press 0 true > yes.json
./recorder POST /v1/decisions '{
  "purpose": "record", "session": "'"$(cat call)"'", "used_by": "recorder-1"}' > answer.json
jq -c '{allow, max_age_s}' answer.json
jq -r .decision answer.json > decision
```

```text
{"allow":true,"max_age_s":60}
```

`used_by` is the name of your program. It is in the list of who was told yes, so give each recorder its own.

After 30 seconds ask again, with the name of the first answer. It is the same question, so the server does not need the
rest:

```sh
./recorder POST "/v1/decisions/$(cat decision)/renew" | jq -c '{allow, max_age_s}'
```

```text
{"allow":true,"max_age_s":60}
```

When you have stopped, say so:

```sh
./recorder POST "/v1/decisions/$(cat decision)/end"
```

```text
{}
```

That decision is over now. For the next recording ask a new question:

```sh
./recorder POST "/v1/decisions/$(cat decision)/renew" | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"ended","detail":"this decision has ended: ask anew"}]}
```

Four things that are easy to get wrong:

- **The HTTP status is 200 for a no too.** Look at `allow`, and take only `true` for a yes.
- **Count from when you sent the question,** and not from when the answer came. Use a clock that nobody can set, such as
  the time since the machine was started.
- **`position.epoch` in the answer changes when the database was [restored](@/docs/restore.md).** Then drop every yes that you
  have, and ask new questions.
- **Do not wait for a message.** The server sends none. If your recorder does not ask, it hears nothing of a no. For what comes after the call there is
  [a list](@/docs/files.md).

In Python, [`examples/ask.py`](https://github.com/NormB/consent-server/blob/main/examples/ask.py) does all of the table
[above](#in-short) but the last row, in some hundred lines to copy from. It needs no package, but a Python with OpenSSL
3.5 or later, as Debian 13 has it: `python3 -c "import ssl; print(ssl.OPENSSL_VERSION)"` shows it. In the folder of the trial:

<!-- docs-test: skip an older Python cannot connect, and check-docs.sh runs it over plain HTTP -->
```sh
python3 ask.py record --token-file recorder.token "$(cat call)"
```

For another language, [`contract/openapi.json`](https://github.com/NormB/consent-server/blob/main/contract/openapi.json)
describes every request and answer for tools that make a client. **Look at what such a client does with a member that it does
not know:** it has to go on without it, because a later version can have more.

In Rust, the [library](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md#the-library)
does the counting and the change of the epoch for you.

## Sharing, and other uses

Each other use has a question of its own: `"purpose": "share"`, `"train"` or `"transcribe"`. If `max_age_s` is 0, the yes
is good for one act that begins within 10 seconds. Ask again before the next one.

## If it does not work

- `consent-client: no: ...`: these are the [reasons of a no](@/docs/errors.md#reasons).
- [`Connection refused`](@/docs/errors.md#connection-refused): the server does not run. Do not record.
- [`403 no-right`](@/docs/errors.md#no-right): the token needs the right `ask`, and for the intervals `record`.

## Next

- [Delete the files afterwards](@/docs/files.md): what comes after the call.
- [Connect a telephone system](@/docs/connect.md): who starts the recorder, and the ready program for rtpengine.
- [Ask people, and report the answer](@/docs/asking.md): where the yes comes from.
- [All requests](@/docs/requests.md): every member of each request.
