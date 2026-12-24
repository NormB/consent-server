# consent-server

Answers "may I?" before a conversation is recorded, used, shared or kept.

One program and one SQLite file. A switchboard reports who is in a call and what they
answered. A recorder, or whatever uses the conversation, asks before it acts, and asks
again while it goes on. The answer is yes only if enough of the people in the call
have agreed: all of them, or just one where the law asks for no more and you have set
it so. It must also have been checked well enough who they are, and nobody may have
said no or taken it back. If it does not know, the answer is no.

How many have to agree is a setting for each purpose. `parties = "all"` is the
default. `parties = "one"` is for places where the consent of one person is enough.
You choose: the server does not guess the law.

> **A yes does not make a recording lawful.** It says that consent of the quality you
> asked for is on file. Which consent the law asks for depends on where you and the other
> people are. This is not legal advice.

**State: first version.** No independent audit has been made. It has levels 0 and 2 of the
[design](https://github.com/NormB/consent-server/blob/main/docs/design.md#3-assurance-levels),
withdrawal, dispute, and protection against a restored backup. Signed numbers
(STIR/SHAKEN) come next.

## Try it

It needs Linux or another Unix, and a C compiler to build it. With
`consent-server` and [`consent-client`](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md)
on the `PATH`, make a certificate, the database and a file of rules:

```sh
consent-server cert create --name localhost --dir tls
consent-server init --data data --stop-log stop-log
cat > rules.toml <<'END'
version = 1
operator = "Example Bank"

[purpose.record]
about = "participant"

[purpose.share]
about = "person"
text = "share this recording"

[recipient.acme]
name = "Acme Ltd"
END
consent-server check-rules rules.toml
```

```text
rules, version 1
record: about the participant, level 0, all parties, ask again within 60 s
share: about the person, level 2, all parties, ask before each act
```

Each program that talks to the server gets a token of its own, and only the rights that
it needs. The file of tokens has their hashes:

```sh
umask 077
token() { name=$1; shift; consent-server token create --tokens tokens.toml --name "$name" "$@" > "$name.token"; }
token switchboard --right evidence
token recorder --right ask --right record
token website --right stop
token customers --right contacts
token staff --right resolve --right audit
```

Start the server. In a real installation the stop log is on another volume, and the
option for the same one is left out:

```sh
consent-server serve --data data --stop-log stop-log --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/ml-dsa-cert.pem --tls-key tls/ml-dsa-key.pem \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume > server.log 2>&1 &
echo $! > server.pid
cat > as <<'END'
#!/bin/sh
# as WHO METHOD ADDRESS [BODY]
who=$1; shift
exec consent-client request --url https://localhost:8445 --ca tls/ca.pem --token-file "$who.token" "$@"
END
chmod +x as
until ./as recorder GET /health 2> /dev/null; do sleep 0.1; done
```

```text
{"ready":true}
```

Somebody calls. The switchboard says who is there: a person, and a program that answers.
Nobody has agreed yet, so the recorder gets a no:

```sh
./as switchboard POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "machine"}]}' > call.json
sed 's/.*"session":"\([^"]*\)".*/\1/' call.json > call
may_i() { consent-client ask --url https://localhost:8445 --ca tls/ca.pem --token-file recorder.token --session "$(cat call)" --purpose "$1"; }
may_i record | grep -o '"code":"[^"]*"' || true
```

```text
"code":"no-record"
```

The text is played, and the caller presses 1. Now the line may be recorded, for 60
seconds, and then the recorder has to ask again. Sharing needs the person, and nobody has
said who this is:

```sh
./as switchboard POST "/v1/sessions/$(cat call)/evidence" '{
  "party": 0, "answers": {"record": true}, "by": "key-press", "at": "'"$(date -u +%FT%TZ)"'",
  "prompt": {"id": "record-en", "version": 1, "language": "en"}}' > answer.json
sed 's/.*"reference":"\([0-9]*\)".*/\1/' answer.json > reference
may_i() { consent-client ask --url https://localhost:8445 --ca tls/ca.pem --token-file recorder.token --session "$(cat call)" --purpose "$1"; }
may_i record | grep -o '"max_age_s":[0-9]*'
may_i share | grep -o '"code":"[^"]*"' || true
```

```text
"max_age_s":60
"code":"no-person"
```

The caller was given a reference, ten digits. With it and the day of the call, they can
stop the use of this conversation later, without saying who they are:

```sh
consent-client withdraw --url https://localhost:8445 --ca tls/ca.pem --token-file website.token \
  --reference "$(cat reference)" --date "$(date -u +%F)"
may_i() { consent-client ask --url https://localhost:8445 --ca tls/ca.pem --token-file recorder.token --session "$(cat call)" --purpose "$1"; }
may_i record | grep -o '"code":"[^"]*"' || true
```

```text
{"done":true,"reached":"conversation","second_copy":true}
"code":"withdrawn"
```

Every record of an answer is a signed entry of a journal, and a signed checkpoint covers the
other entries. Both can be checked without a network. `--public-key` takes the key from another
place than beside the database:

```sh
kill "$(cat server.pid)"
while kill -0 "$(cat server.pid)" 2> /dev/null; do sleep 0.1; done
consent-server verify --data data --stop-log stop-log | head -1
```

```text
ok: 6 entries, 6 of them with their text, 3 signed records
```

## The file of rules

| Name | Values | Default |
|---|---|---|
| `version` | A number that you raise with each change. It is required | |
| `about` | `participant`: whoever is on the line. `person`: somebody you knew before the call. It is required | |
| `level` | 0 or 2: how surely it was them. Level 1 comes with the next version | 0 for a participant, 2 for a person |
| `parties` | `all`, or `one` if the consent of one person is enough. A no of any other still counts. You choose which: the server does not guess the law | `all` |
| `max_age_s` | For how many seconds a yes may be used, at most 900. 0: ask before each act | 60 for a participant, 0 for a person |
| `refuse_same_number` | `true` refuses a confirmation by the telephone that is calling | `false` |
| `allow_weak` | `true` lets a purpose about a person have level 0 | `false` |

A purpose that is not in the file is never allowed. There is no setting for the
opposite. A name that is not in this table is refused.

A purpose about a person at level 0 lets anybody agree for that person. So it has to
say that this is meant, and is named each time:

```sh
cat > weak.toml <<'END'
version = 2

[purpose.share]
about = "person"
level = 0
allow_weak = true
END
consent-server check-rules weak.toml 2>&1
```

```text
rules, version 2
share: about the person, level 0, all parties, ask before each act
warning: share: whoever says a person's name can agree for them
```

| Name at the top | Meaning |
|---|---|
| `operator` | Who asks, as a message to a contact says it. Without it no contact is asked |
| `text`, for a purpose | What such a message says of this use. Without it, the name of the purpose |
| `[recipient.WORD]` with `name` | The name of a recipient in such a message. In the interface it is `WORD` |

At a SIGHUP the server reads the rules, the tokens and the certificates again. Rules that
were changed need a higher `version`. They hold for old records too.

## Tokens and rights

| Right | It lets a program | For |
|---|---|---|
| `evidence` | Report calls, who is there, and key presses. Ask for a code | The switchboard |
| `reply` | Deliver what a contact answered | The program that has the messages |
| `ask` | Ask "may I?" | Whatever uses a conversation |
| `record` | See which calls to record, and when the needed consent was there | The gate, together with `ask` |
| `stop` | Withdraw and dispute | Everything that talks to people |
| `contacts` | Change the contacts of a person, erase a person | The customer system |
| `resolve` | Close a dispute, open the server after a restore | Named staff |
| `audit` | Read the journal, and who relied on a record | An auditor |

No token can have `evidence` together with `contacts` or `reply`: such a program could make
up somebody who agrees. A token made with `--agent` is for a program with AI. It can have
`ask` and `stop`, and nothing else.

## The interface

JSON over HTTPS, with `Authorization: Bearer TOKEN`. A field that is not known is refused, so
nobody can state a level. An error is a problem document with a fixed `code`.

| Request | Right | What it does |
|---|---|---|
| `POST /v1/sessions` | `evidence` | A call begins: `parties`, `call_ids`, `recorder` |
| `POST /v1/sessions/ID/parties` | `evidence` | Somebody joins. With `parties = "all"` the answer is no until they have agreed. With `"one"` it stays as it is |
| `POST /v1/sessions/ID/parties/PLACE` | `evidence` | Something became known: `kind`, `taken_for`, `staff_login`, `child` |
| `POST /v1/sessions/ID/evidence` | `evidence` | Somebody answered: `party`, `answers`, `by`, `at`, `prompt`, and if wanted `recipient`, `detail`, `scope`, `days` |
| `POST /v1/sessions/ID/confirmations` | `evidence` | Asks a contact of the person: `party`, `items`, `link`. The answer has the code to speak |
| `GET /v1/sessions/ID/confirmations/ID` | `evidence` | Whether the contact has confirmed |
| `POST /v1/sessions/ID/end` | `evidence` | The call is over |
| `POST /v1/replies` | `reply` | `channel`, `from` and `text` of an answer |
| `POST /v1/decisions` | `ask` | May I? `purpose`, `session`, `used_by`, and if wanted `recipient`, `detail` |
| `POST /v1/decisions/ID/renew`, `/end` | `ask` | The same question again; the act is over |
| `POST /v1/sessions/ID/agreed` | `record` | The intervals in which the consent that the rule needs was there |
| `GET /v1/recordings?recorder=NAME` | `record` | The calls that a gate is to look after |
| `POST /v1/withdrawals` | `stop` | `session` and `party`, or `reference` and `call_date`, and then `delete` and `client` too if wanted; `purpose` for one use only |
| `POST /v1/disputes` | `stop` | "That was not me": `session`, `party`, and if wanted the call it is `about` |
| `GET /v1/disputes/ID` | `audit` | The calls in which the name was claimed, the records, and who relied on them |
| `POST /v1/disputes/ID/close` | `resolve` | `by`, `reason`, `outcome` (`same-person` or `other-person`), `calls` |
| `PUT /v1/people/ID`, `DELETE` | `contacts` | All `contacts` of a person, and `staff`; erases a person |
| `POST /v1/release` | `resolve` | Opens a server that is closed: `by`, `reason` |
| `GET /v1/journal?from=N` | `audit` | The entries, which name nobody |
| `GET /v1/records/HANDLE/decisions` | `audit` | Every program that was told yes because of a record |
| `GET /v1/keys`, `GET /health` | none | The public key of the records; whether the server is ready |

A reference can be guessed only slowly: after 10 wrong ones in a minute from one `client`, and 30
from one token, the answer is 429. **A web page has to send `client`,** something that differs for
each visitor, such as a hash of the address. Without it one visitor can use up the tries of all.

## A code through a known contact

For level 2 the switchboard asks for a confirmation. The server chooses a contact of the
person itself, sends it the request with a word, and gives the switchboard six digits to
speak in the call. Both have to come back from that contact within 10 minutes.

The server sends nothing by itself. `--message-command PROGRAM` names a program of yours,
which is started for each message without a shell and gets one JSON object on standard input:

```json
{"channel": "text-message", "contact": "+12025550123", "text": "Example Bank: somebody on the phone with us wants this, as you: share this recording with Acme Ltd, for this conversation. If this is you, reply K7QX and the six digits you hear in the call. If not, reply NO."}
```

Exit status 0 means that it took the message. What people answer, your program sends to
`POST /v1/replies`. The texts are in English in this version.

A contact counts only if it is one person's alone (`app` or `personal-mobile`, and on no
other file), had been on file for 7 days when the call began, and was confirmed in the last
year. **The 7 days begin when the server gets the contact**, so after the first import nobody
reaches level 2 for a week.

## Backups, and a restored database

An old copy of a database brings back what was withdrawn. So each act that ends a yes is also
in the stop log, before the server says that it is done.

- **Put `--stop-log` on another volume**, and do not restore it together with the database.
- To back up, stop the server and copy the directory of `--data`. Keep a copy of `store-key`
  apart from it: whoever has both can read the contacts.
- At each start the server compares both. If the database is behind, it does again what the
  stop log has, and begins a new epoch. A yes that was lost stays lost.
- An erasure blanks what named the person in both files. A copy that you keep of the stop log
  still has it.
- If the stop log is missing, older or changed, **every answer is no** until a member of staff
  has looked and sent `POST /v1/release`. That is in the journal.

Somebody who restores both together to one old moment is not noticed.

## What is protected, and how

| What | How |
|---|---|
| Connections | TLS 1.3 with ML-KEM ([FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)) only. `--allow-classical-tls` lets others in, and each start warns |
| Certificates | ML-DSA ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)) for clients that can check it, and a classical one for others. A client can demand the first with `--require-post-quantum-certificate` |
| Records and checkpoints | Signed with ML-DSA-65, or ML-DSA-87 with `init --algorithm ml-dsa-87`. There is no classical choice. `alg` is in each signature |
| Contacts, Call-IDs, names of staff | AES-256-GCM, contacts under a key for each person, which an erasure destroys |
| Finding a number | HMAC-SHA-384 with a secret key |

**The database file as a whole is not encrypted.** Whoever reads it sees the ids of people as
your customer system chose them, times and purposes. Give people ids that say nothing, and
encrypt the disk.

A classical certificate and its authority stay classical, and as far as we know no public
authority issues certificates with ML-DSA.

| Exit status | Meaning |
|---|---|
| 0 | It is done |
| 1 | It is refused or failed, and the message says why |
| 2 | The command line is wrong |

## License

MIT or Apache-2.0, at your option.
