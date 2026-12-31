+++
title = "When something goes wrong"
description = "Your message, what happened, why, and what to do. Then each reason of a no."
weight = 7

[extra]
group = "start"
+++

Look for your message on this page. Each part says what happened and what to do, and most have a command that
causes the error on purpose. These commands use the directory, the scripts and the running server of
[get started](@/docs/getting-started.md).

## Is it an error, or a no? {#error-or-no}

- **A no is not an error.** The answer has `"allow":false`, and the exit status of `consent-client ask` is 1.
  Look at the [reasons of a no](#reasons).
- **An error of the program** is one line that begins with `consent-server:` or `consent-client:`.
- **An error of a request** has a number and a word, such as `403 no-right`. The number is the status of HTTP.
  The word is fixed, so a program can look for it.

`echo $?` right after a command shows its exit status. Those of `consent-client` are:

| Exit status | What it means |
|---|---|
| 0 | Yes, or done |
| 1 | A no, **or** the server refused the request. See below |
| 2 | The command line, a file or a setting is wrong. Nothing was sent |
| 3 | There was no answer. **Treat it as a no.** A yes that you have already is good until its time is over |

**How a script tells a no from a refused question.** Both have the status 1, and with both you must not record. The
difference is on standard output: a no prints the answer with `"allow":false` there, and a refused question prints
nothing there. Its message is on standard error. Here the name of the call is wrong:

<!-- docs-test: stderr; exit 1 -->
```sh
consent-client ask --url https://localhost:8445 --ca tls/ca.pem \
  --token-file recorder.token --session ses_wrong --purpose record > answer.json
```

```text
consent-client: 404 unknown-session: there is no such session
```

`answer.json` is empty now. `test -s answer.json` says so: its status is 1 for an empty file.

<!-- docs-test: exit 1 -->
```sh
test -s answer.json
```

So let your script send a message to you if the status is 1 and the output is empty. That is a fault, and no answer of
a caller.

`consent-server` ends with 0 if all went well, with 1 if something failed, and with 2 if the command line is
wrong.

## Before the server runs

### `command not found` {#command-not-found}

Your shell does not find the program. If you unpacked it as in [get started](@/docs/getting-started.md#1-install-the-programs), it is known in that terminal
only: type the line with `export PATH` again in each new one, in the same directory. `cargo` puts programs into `~/.cargo/bin`. Look whether they are there:
`ls ~/.cargo/bin/consent-*`. If they are, that directory is missing in your `PATH`:
`export PATH="$HOME/.cargo/bin:$PATH"` adds it for this terminal. If they are not, the installation did not
end well: run it again and read its last lines.

- `linker cc not found` means that there is no C compiler. `sudo apt install build-essential` installs one
  on Debian and Ubuntu.
- `requires rustc 1.89 or newer` means that Rust is too old. `rustup update` gets a new one.

`./may-i: exec: consent-client: not found` is the same. It comes in a second terminal, if you changed `PATH` only in
the first one.

### `the directory is not empty`, `the file is there already` {#not-empty}

<!-- docs-test: stderr; exit 1 -->
```sh
consent-server init --data data --stop-log stop-log
```

```text
consent-server: data: the directory is not empty
```

You ran this command before. The programs never write over a database, a key or a certificate. If you have
these files already, go on with the next step. To begin from the start, stop the server and take a new
directory.

`try.sh: consent-try is there already` is the same for the script of [get started](@/docs/getting-started.md). If you do
not need that trial any more, stop its server with Ctrl-C, and then remove the folder with `rm -r consent-try`.

### `there is no certificate for TLS` {#no-certificate}

<!-- docs-test: stderr; exit 1 -->
```sh
consent-server serve --data data --stop-log stop-log --rules rules.toml --tokens tokens.toml
```

```text
consent-server: there is no certificate for TLS. For a first try, make one, and add it to this command:
…
```

The command needs `--tls-cert` and `--tls-key`. [What the script did](@/docs/by-hand.md#1-make-a-certificate-and-a-database)
makes both files.

### `the stop log is on the volume of the database` {#same-volume}

<!-- docs-test: stderr; exit 1 -->
```sh
consent-server init --data other-data --stop-log other-stop-log
consent-server serve --data other-data --stop-log other-stop-log --listen 127.0.0.1:8446 \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem
```

```text
consent-server: the stop log is on the volume of the database: a restored backup of that volume can bring back what was withdrawn. Put it on another one, or add --allow-stop-log-on-same-volume
```

The [stop log](@/docs/glossary.md#stop-log) protects against an old backup, so it does not help on the same
disk. For a try, add `--allow-stop-log-on-same-volume`. For a real server, put it on another disk.

### `another process uses it` {#in-use}

<!-- docs-test: stderr; exit 1 -->
```sh
consent-server verify --data data --stop-log stop-log
```

```text
consent-server: data: another process uses it
```

A server is running with this database. Only one program at a time can use it. Stop that server with Ctrl-C in
its terminal, or use it.

### `Address already in use` {#address-in-use}

<!-- docs-test: stderr; exit 1 -->
```sh
consent-server serve --data other-data --stop-log other-stop-log \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume
```

```text
…
consent-server: 127.0.0.1:8445: Address already in use (os error 98)
```

Another program has port 8445. Perhaps it is a server that you started before: `ss -ltnp | grep 8445` shows it.
Stop it, or take another port with `--listen 127.0.0.1:8446`. Then change the address in `phone` and `may-i` too.

`try.sh: the server did not start` prints the message of the server below it. Most often it is this one. `try.sh`
always takes port 8445. If you cannot stop the other program, do the steps
[by hand](@/docs/by-hand.md#4-start-the-server), where you can choose the port.

### `unknown field`, `missing field` {#rules}

<!-- docs-test: stderr; exit 1 -->
```sh
sed 's/parties/partys/' rules.toml > wrong.toml
consent-server check-rules wrong.toml
```

```text
consent-server: wrong.toml: line 5: unknown field `partys`, expected one of <names>
```

The file of rules has a word that the server does not know. It takes no such file, because a rule with a typing
error could allow more than you meant. The message has the line, and the words that are possible.
`check-rules` checks a file without starting anything.

### `the rules were changed, and their version is 1` {#rules-version}

The server knows each version of your rules, so that it can say later which rules an answer came from. If you
change the file, make the number in its first line, `version = 1`, larger. Then start the server again, or
send it the signal SIGHUP.

## When you send a request

### `others can use this token` {#token-mode}

<!-- docs-test: stderr; exit 2 -->
```sh
chmod 644 phone.token
./phone GET /health
```

```text
consent-client: phone.token: others can use this token: chmod 600 phone.token
```

Everybody on this machine can read the file. This puts it right:

```sh
chmod 600 phone.token
```

If somebody else uses this machine, make a new token too: remove the old entry from `tokens.toml`, make one
with another file, and start the server again.

### `No such file or directory` {#wrong-directory}

The names of the files are short, so the commands work only in the folder `consent-try`. `pwd` shows where you are.
`cd consent-try` goes there from the directory where you started. If you are there and `./may-i` says that there is
no `call`, no call was reported yet.

### `Connection refused` {#connection-refused}

<!-- docs-test: stderr; exit 3 -->
```sh
consent-client request --url https://localhost:9 --ca tls/ca.pem --token-file phone.token GET /health
```

```text
consent-client: no answer: io: Connection refused (os error 111)
```

No program listens at this address. Look into the terminal of the server, or for the script `try.sh` into
`server.log`. If the last line is not `consent-server: ready`, it did not start, and the line says why. If it is,
compare the port in `--url` with the line `consent-server: https://...`.

### `UnknownIssuer` {#unknown-issuer}

<!-- docs-test: stderr; exit 3 -->
```sh
consent-client request --url https://localhost:8445 --token-file phone.token GET /health
```

```text
consent-client: no answer: io: invalid peer certificate: UnknownIssuer
```

The program does not know who made the certificate of the server. You made it yourself, so name the file
that vouches for it: `--ca tls/ca.pem`. `curl` says `unable to get local issuer certificate`, and has the option
`--cacert tls/ca.pem`.

`invalid peer certificate: BadSignature` means that `ca.pem` belongs to another certificate. Take the one that was
made together with the `cert.pem` of the server.

### `certificate not valid for name` {#wrong-name}

The certificate is for another name than the one in `--url`. The message has both. Use the name that you gave to
`cert create`, or make a new certificate with all names: `--name` can be there more than once.

### `it begins with https://` {#url-form}

<!-- docs-test: stderr; exit 2 -->
```sh
consent-client request --url localhost:8445 --ca tls/ca.pem --token-file phone.token GET /health
```

```text
consent-client: the address of the server: it begins with https://
```

Write the whole address: `--url https://localhost:8445`.

### `failed to lookup address information` {#no-such-host}

<!-- docs-test: stderr; exit 3 -->
```sh
consent-client request --url https://consent.invalid:8445 --ca tls/ca.pem --token-file phone.token GET /health
```

```text
consent-client: no answer: io: failed to lookup address information: <reason>
```

There is no computer with this name. Look for a typing error in `--url`.

### An old curl, or another program without ML-KEM {#old-tls}

The server takes only connections whose key exchange has ML-KEM, which older programs do not have.
`curl` has it with OpenSSL 3.5 or later: `curl -V` shows which one it has. An older one ends with
`alert handshake failure` or `alert protocol version`. What to do, the best first:

1. Use `consent-client request`. It takes the same method, address and JSON, and needs no OpenSSL.
2. Take a newer system for this program. Debian 13 has OpenSSL 3.5.
3. Give the server the option `--allow-classical-tls`. It lets older programs in, but somebody who stores such a connection
   today may be able to read it one day.

The option `-k` of curl does not help: it only stops curl from checking who the server is.

### `401 no-token` {#no-token}

<!-- docs-test: stderr; exit 1 -->
```sh
echo "cst_wrong" > wrong.token
chmod 600 wrong.token
consent-client request --url https://localhost:8445 --ca tls/ca.pem --token-file wrong.token GET /v1/journal
```

```text
consent-client: 401 no-token: the request has no token, or one that this server does not know
```

The server does not know this token. It reads `tokens.toml` only when it starts and at the signal SIGHUP. If
you made the token later, start the server again, or send it the signal: in the trial
`kill -HUP "$(cat server.pid)"`.

### `403 no-right` {#no-right}

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST /v1/decisions '{"purpose": "record", "session": "'"$(cat call)"'", "used_by": "phone"}'
```

```text
consent-client: 403 no-right: the token does not have the right Ask
```

This program may not do that. Here the telephone system asked, and only the recorder has the right `ask`. Use
the token that has it. The
[table of rights](@/docs/tokens.md#which-rights-do-i-give) says which one each program needs.

### `404 unknown-session`, `404 unknown-party` {#unknown-session}

<!-- docs-test: stderr; exit 1 -->
```sh
./press 7 true
```

```text
consent-client: 404 unknown-party: the session has no such party
```

The call has no line 7. Lines are counted from 0, so two people are 0 and 1. `unknown-session` means that the
server has no call with this name: perhaps the file `call` is empty, or it is from another try.

### `400 bad-request` {#bad-request}

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST /v1/sessions '{"partys": [{"kind": "human"}]}'
```

```text
consent-client: 400 bad-request: a member has a name that is not known here: `partys`, expected one of `call_ids`, `recorder`, `key`, `parties` at line 1 column 9
```

The JSON has a wrong or a missing word. The message names it, and the words that can stand there. If a value has a wrong
form, the message begins with the name of its member. It never repeats a value, because that can be about a person. A word
that the server does not know is never passed over, because it could have been a no.

If the message is `the body: ...` and the exit status is 2, the text is no JSON at all, and nothing was sent. With
the scripts of get started, the answer is most often a word that JSON does not know:

<!-- docs-test: stderr; exit 2 -->
```sh
./press 0 yes
```

```text
consent-client: the body: expected value at line 2 column <number>
```

`press` takes only `true` for a yes and `false` for a no: `./press 0 true`. With `1` or `0` the server says
`a value has the wrong type or form`, for the same reason. If you wrote the JSON yourself, look for a missing
quotation mark, and put the whole text into single quotation marks.

### `400 purpose-not-configured`, `409 not-in-text` {#not-in-text}

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST "/v1/sessions/$(cat call)/evidence" '{
  "party": 0, "answers": {"share": true}, "by": "key-press",
  "at": "'"$(date -u +%Y-%m-%dT%H:%M:%SZ)"'",
  "prompt": {"id": "record-en", "version": 1, "language": "en"}}'
```

```text
consent-client: 400 purpose-not-configured: share: the rules do not name this purpose
```

Somebody said yes to something that `rules.toml` has no rule for. Add a rule for it, and name it in the
`purposes` of the text that asks for it.

`409 not-in-text` is similar: there is a rule, but the text that was played does not ask for this. Nobody can
agree to what they were not asked.

### `409 late` {#late}

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST "/v1/sessions/$(cat call)/evidence" '{
  "party": 0, "answers": {"record": true}, "by": "key-press",
  "at": "2026-01-01T12:00:00Z",
  "prompt": {"id": "record-en", "version": 1, "language": "en"}}'
```

```text
consent-client: 409 late: at is more than 10 seconds away from the clock of this server, so the yes is not filed. Ask again, and compare the clocks
```

`at` is the time at which somebody pressed the key. It must not be more than 10 seconds away from the clock of
the server. Send the answer at once, and let both machines get the time from the network. `date -u` on both
shows the difference. A no is never too late.

If somebody agreed to everything before, and now only to a summary or for fewer days, the refused report ends the
earlier yes: this call is a no until somebody agrees again. `records` in the answer names the noes. Ask again more than
10 seconds later.

### `409 said-before` {#said-before}

The yes was not said after the last no of the same line, so it does not end that no. In one call the times in `at` are
compared, and not which request came first. To see it, make a script that sends a time of your choice:

```sh
cat > press-at <<'END'
#!/bin/sh
# press-at LINE ANSWER TIME: as press, but with this time
exec ./phone POST "/v1/sessions/$(cat call)/evidence" '{
  "party": '"$1"', "answers": {"record": '"$2"'}, "by": "key-press", "at": "'"$3"'",
  "prompt": {"id": "record-en", "version": 1, "language": "en"}}'
END
chmod +x press-at
```

**A no and a yes in the same second: the no wins.** The no prints its usual line, and then the yes is refused:

<!-- docs-test: stderr; exit 1 -->
```sh
sleep 1
now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
./press-at 0 false "$now"
./press-at 0 true "$now"
```

```text
consent-client: 409 said-before: a no or another answer was said after this yes, or in another way less than 10 seconds before it, or 20 in another call, so the yes is not filed. Ask again: a later yes counts
```

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"refused","party":0}]}
```

**A yes that was said 3 seconds before the no, and comes after it.** First the line gets a new yes, so that there is
something to take back:

<!-- docs-test: stderr; exit 1 -->
```sh
sleep 1
./press 0 true
sleep 1
before=$(date -u +%Y-%m-%dT%H:%M:%SZ)
sleep 3
./press 0 false
./press-at 0 true "$before"
```

```text
consent-client: 409 said-before: a no or another answer was said after this yes, or in another way less than 10 seconds before it, or 20 in another call, so the yes is not filed. Ask again: a later yes counts
```

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"refused","party":0}]}
```

**To get back to a yes,** ask the caller again. If they say yes now, that is after the no, and it counts:

```sh
sleep 1
./press 0 true > answer.json
./may-i | jq -c '{allow, max_age_s}'
```

```text
{"allow":true,"max_age_s":60}
```

If the no came another way, for example from your website, the yes has to be more than 10 seconds later, because two
clocks can differ. If it came in another call, it is 20 seconds.

The same answer comes if the yes was said before somebody [opened a closed server](@/docs/restore.md) with a release. Ask again.

### `409 not-a-person`, `409 left`, `409 session-ended` {#no-yes-from-this-line}

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
./press 1 true
```

```text
consent-client: 409 not-a-person: only a person can agree. This line is a program, or nobody has reported yet that it is a person
```

This line can give no yes:

- **`not-a-person`**: it was reported as a program, or as `unknown`. If it is a person after all, report
  [who it is](@/docs/asking.md#7-a-person-or-a-program).
- **`left`**: this line has left the call. Whoever comes back is a new line with a new number.
- **`session-ended`**: the call was reported as over.

A no from such a line still counts.

## When somebody takes a yes back, or your staff decides

The page beside each message has the commands.

### `404 unknown-reference`, `429 too-many-tries` {#unknown-reference}

There is no call with these ten digits on this day. Look at the digits, and at the day: it is that of the call, in UTC,
so near midnight it can be the day before or after. [Stop the use](@/docs/stop.md#stop-the-use).

After 10 wrong references in a minute from one `client`, or 30 from one token, the answer is `429 too-many-tries`. Wait a
minute.

### `409 held` {#held}

- **When you set a hold:** the call is on hold already. Nothing was changed.
- **When you erase a person:** one of their calls is on hold, or there is an open dispute. Nothing was erased. End the
  [hold](@/docs/stop.md#hold) or close the [dispute](@/docs/disputes.md), and send it again.

### `400 no-calls`, `409 which-lines` {#no-calls}

You closed a dispute with `other-person`. Say in `calls` in which calls it was somebody else. `which-lines` means that
in one of them two lines had the same name: say in `lines` which one it was. The dispute stays open until then.
[The commands](@/docs/disputes.md#close-it).

### `409 closed` {#dispute-closed}

This dispute was closed before. Nothing was changed.

### `503 not-ready` {#not-ready}

The server is [closed](@/docs/glossary.md#closed), and does not take this request. A no and a stop are taken all the
same. One of your staff has to look at it: [backup and restore](@/docs/restore.md#stop-log-lost).

### `409 which-database`, `409 older-database`, `409 two-stories`, `409 not-closed` {#which-database}

These are answers to a release:

- **`which-database`**: the stop log is not good. Say whether the database is the one that was in use, or a backup.
  [The two words](@/docs/restore.md#the-two-words-once-more). If you are not sure, say `restored`.
- **`older-database`**: you said `current`, but the database is older than what is beside the stop log. It is a backup.
  Say `restored`.
- **`two-stories`**: the database and the stop log contradict each other. Nothing was done.
  [Copy the database, and send the numbers back](@/docs/two-stories.md).
- **`not-closed`**: the server is open, and there is nothing to release.

## The reasons of a no {#reasons}

`reasons` in the answer has one or more of these words. `party` beside it is the line, counted from 0. The usual
ones come first:

| Reason | What it means | What to do |
|---|---|---|
| `no-record` | This line was not asked, or has not answered | Play the text, and report the answer |
| `refused` | This line said no | Do not record, or stop. A later yes of the same line ends it. [What about the part before the no?](@/docs/getting-started.md#before-the-no) |
| `withdrawn` | A yes was taken back | The same |
| `parties-not-known` | Nobody said whether a party is a person or a program, or there is no person in the call | Report `kind` for each party. If that does not help, the call can be one of [two stories](@/docs/two-stories.md), and stays no |
| `purpose-not-configured` | `rules.toml` has no rule for this use | Add one, if you want to allow it |
| `deleted` | Somebody asked for the deletion of this call | Delete what you recorded of it, unless the answer has `"held":true`. [More](@/docs/stop.md#delete-the-call) |
| `not-ready` | The server is [closed](@/docs/glossary.md#closed), or is not sure of its clock. `detail` says which | One of your staff has to look at it: [backup and restore](@/docs/restore.md) |
| `disputed` | Somebody said "that was not me" | One of your staff has to look at it: [disputes](@/docs/disputes.md) |
| `expired` | The yes has ended. That of a line lasts 90 days | Ask again, if you still can |
| `no-person` | This use is about a [person](@/docs/glossary.md#participant-and-person), and nobody said who is on the line | Report `taken_for` |
| `level-too-low` | It is not sure enough who said yes. `has` and `needs` are the [levels](@/docs/glossary.md#level) | Have it confirmed by the person's own telephone or app |
| `not-covered` | There is a yes, but for less: for a summary, or for another recipient. The last yes says for how much. If two came within some seconds, the one for less counts | Ask for what you need |
| `not-linked` | A person agreed for all calls, but it is not sure that they are on this line | The same as for `level-too-low` |
| `stated-child` | Somebody said that a child is on the line | Do not record. No answer ends this |
| `not-yet-valid` | The yes begins later | Wait, or ask again |
| `source-missing` | They agreed to the transcript and not to the recording | Ask for both, with a text that names both |
| `source-refused`, `source-withdrawn`, `source-disputed`, `source-expired` | The same as above, for what this use is made from. A transcript, for example, is made from the recording | As above, for the recording |
| `ended` | Your program said itself that it does not use this yes any more | Ask a new question |
| `test` | The server runs with [made-up signed numbers](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#an-emulation-for-tests), for tests only | Do not use such a server for real calls |

## Next

- [Get started](@/docs/getting-started.md): the steps that these errors belong to.
- [All requests and their errors](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#the-interface).
- Nothing fits? [Open an issue](https://github.com/NormB/consent-server/issues) with the whole message and
  the command, and without tokens, numbers and names.
