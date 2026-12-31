+++
title = "What the script did"
description = "Each step of try.sh by hand: certificate, database, rules, tokens, server, and the call."
weight = 2

[extra]
group = "start"
+++

[Get started](@/docs/getting-started.md) uses a script, so that the first answer comes soon. This page does the
same by hand and says what each step is for. Read it before you set up a real server.

You need the two programs from [step 1](@/docs/getting-started.md#1-install-the-programs), in this terminal too, and `jq`. If the trial
still runs, stop it with Ctrl-C. Then go to the directory above its folder, the one with `try.sh`, and remove the
folder: `rm -r consent-try`.

## 1. Make a certificate and a database

```sh
mkdir consent-try
cd consent-try
```

```sh
consent-server cert create --name localhost --dir tls
consent-server init --data data --stop-log stop-log
```

This can take some seconds, and on a busy machine half a minute. You have three directories now:

| Directory | What is in it |
|---|---|
| `tls` | A certificate and its key. With `tls/ca.pem` the other programs check that they talk to your server |
| `data` | The database, and the keys of the server |
| `stop-log` | The [stop log](@/docs/glossary.md#stop-log): each no, a second time. If you ever restore an old backup of the database, the server still knows who said no after it. [Backup and restore](@/docs/restore.md) |

## 2. Write down what may be asked

The server says yes only to a use that has a rule. This file has one rule, for recording:

```sh
cat > rules.toml <<'END'
version = 1

[purpose.record]
about = "participant"
parties = "all"

[[prompt]]
id = "record-en"
version = 1
purposes = ["record"]

[keep]
call_days = 30
record_days = 365
END
consent-server check-rules rules.toml
```

```text
rules, version 1
record: about the participant, level 0, all parties, ask again within 60 s
text record-en, version 1: record
Call-IDs and codes of numbers end 30 days after the call
all else ends 365 days after the last yes or no of a call has ended
```

- **`about = "participant"`**: it is enough that whoever is on the line says yes. Nobody checks who that is.
  The output calls this [level 0](@/docs/glossary.md#level).
- **`parties = "all"`**: everybody in the call has to agree. In some places the consent of one person is
  enough. Then you can write `"one"`. Which it is where you are, you have to find out: the server does not
  know the law.
- **`[[prompt]]`** names the text that your telephone system plays, for example "May we record this call?
  Press 1 for yes, 2 for no". The server does not play it and cannot hear it. It writes down which text
  somebody agreed to.
- **`[keep]`** says after how many days the server deletes what it stored.

[Rules](@/docs/rules.md) has the other settings.

## 3. Give each program a token

A token is a password for a program. The telephone system may report what people pressed, and the
recorder may ask. Neither may do the work of the other:

```sh
umask 077
consent-server token create --tokens tokens.toml --name phone --right evidence > phone.token
consent-server token create --tokens tokens.toml --name recorder --right ask --right record > recorder.token
```

`ask` lets the recorder ask, and `record` lets it see afterwards [which part it may keep](@/docs/recorder.md#keep).
`umask 077` makes the new files readable for you alone. `consent-client` refuses a token that others can read.

## 4. Start the server

<!-- docs-test: background consent-server: ready -->
```sh
consent-server serve --data data --stop-log stop-log \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume
```

```text
warning: --allow-stop-log-on-same-volume: one restored volume undoes a stop
…
consent-server: https://127.0.0.1:8445
…
consent-server: ready
```

**The warning is harmless here.** It says that the stop log is on the same disk as the database. A real server
has it on another disk, and leaves that option out. The other lines say how records are signed, which
encryption connections use, and which certificates there are.

The server keeps this terminal. The script put it into the background, and its output into `server.log`. By hand,
**open a second terminal** and go to the same directory. All that follows is typed there.

## 5. Make three small scripts

They save you from typing the address and the token each time. The first one sends a request as the telephone
system:

```sh
cat > phone <<'END'
#!/bin/sh
# phone METHOD ADDRESS [JSON]: sends a request as the telephone system
exec consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file phone.token "$@"
END
chmod +x phone
./phone GET /health
```

```text
{"ready":true}
```

The second one reports that somebody pressed a key. `call` is a file with the name of the call. You make it in
the next step:

```sh
cat > press <<'END'
#!/bin/sh
# press LINE ANSWER: whoever is on this line pressed 1 (true) or 2 (false)
exec ./phone POST "/v1/sessions/$(cat call)/evidence" '{
  "party": '"$1"', "answers": {"record": '"$2"'}, "by": "key-press",
  "at": "'"$(date -u +%Y-%m-%dT%H:%M:%SZ)"'",
  "prompt": {"id": "record-en", "version": 1, "language": "en"}}'
END
chmod +x press
```

- `party` is the line, and `answers` has a yes or a no for each purpose.
- `by` says how they answered: `key-press`, or `speech` if they said it.
- `at` is when. The server takes a yes only within 10 seconds, so that nobody can send in an old one.
- `prompt` names the text that was played, as in `rules.toml`.

The third one asks as the recorder:

```sh
cat > may-i <<'END'
#!/bin/sh
# may-i: asks as the recorder whether this call may be recorded
exec consent-client ask --url https://localhost:8445 --ca tls/ca.pem \
  --token-file recorder.token --session "$(cat call)" --purpose record
END
chmod +x may-i
```

## 6. Report a call

The telephone system says who is there: two people. The server answers with a name for the call:

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "human"}]}' > call.json
cat call.json
jq -r .session call.json > call
```

```text
{"began":"<time>","session":"ses_<letters>"}
```

Now `./may-i` and `./press` work as in [get started](@/docs/getting-started.md#3-nobody-was-asked-yet-no):

```sh
./press 0 true > answers.json
./press 1 true >> answers.json
./may-i | jq -c '{allow, max_age_s}'
```

```text
{"allow":true,"max_age_s":60}
```

When you have finished, stop the server with Ctrl-C, go to the directory above with `cd ..`, and remove the folder:
`rm -r consent-try`.

## What is different on a real server

- **The stop log is on another disk** than the database, and `--allow-stop-log-on-same-volume` is left out.
- **The server has a user of its own,** and starts with the machine: [run it as a service](@/docs/service.md).
- **The certificate has the real name of the server,** and is renewed before it ends. The one here is good for 90
  days. [Certificates and keys](@/docs/tls.md).
- **Each program has its own token,** with only the rights that it needs, and nobody else can read it.
  [Tokens and rights](@/docs/tokens.md).
- **Your telephone system and your recorder send the requests,** and no script. You have to build the reports of the
  telephone system: [what you have to build](@/docs/about.md#what-you-have-to-build).

[Commands and options](@/docs/commands.md) has every option, and [all requests](@/docs/requests.md) has the rest.

## If it does not work

[When something goes wrong](@/docs/errors.md) has the messages of these steps:
[`the directory is not empty`](@/docs/errors.md#not-empty),
[`others can use this token`](@/docs/errors.md#token-mode),
[`Address already in use`](@/docs/errors.md#address-in-use) and more.

## Next

- [How it works](@/docs/how-it-works.md): a real call, from the first word to the last copy.
- [When something goes wrong](@/docs/errors.md#reasons): each reason of a no.
