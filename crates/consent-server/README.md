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

**State: new.** No independent audit has been made. It has levels 0, 1 and 2 of the
[design](https://github.com/NormB/consent-server/blob/main/docs/design.md#3-assurance-levels),
withdrawal, dispute, and protection against a restored backup. **The check of signed numbers
(STIR/SHAKEN) was verified against our own test authority, and not yet on a carrier's line.**

## Install

It needs Linux or another Unix, [Rust](https://rustup.rs/) 1.89 or later and a C compiler:

```bash
cargo install --locked consent-server consent-client
```

This installs the newest version on [crates.io](https://crates.io/crates/consent-server), and the page
there describes that version. This page is about the code beside it, which can be newer: `cargo install
--locked --git https://github.com/NormB/consent-server consent-server consent-client` installs that.

## Try it

With `consent-server` and [`consent-client`](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md)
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
from = "record"
text = "share this recording"

[recipient.acme]
name = "Acme Ltd"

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
share: about the person, level 2, all parties, ask before each act, made from record
text record-en, version 1: record
Call-IDs and codes of numbers end 30 days after the call
all else ends 365 days after the last yes or no of a call has ended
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
| `level` | 0, 1 or 2: how surely it was them. Level 1 needs [signed numbers](#signed-numbers) | 0 for a participant, 2 for a person |
| `parties` | `all`, or `one` if the consent of one person is enough. A no of any other still counts. You choose which: the server does not guess the law | `all` |
| `max_age_s` | For how many seconds a yes may be used, at most 900. 0: ask before each act | 60 for a participant, 0 for a person |
| `refuse_same_number` | `true` refuses a confirmation by the telephone that is calling | `false` |
| `allow_weak` | `true` lets a purpose about a person have level 0 or 1 | `false` |
| `from` | The purpose that this one is [made from](#what-is-made-from-a-recording) | `record` for `transcribe`, else none |

A purpose that is not in the file is never allowed. There is no setting for the
opposite. A name that is not in this table is refused.

A purpose about a person at level 0 lets anybody agree for that person, and one at level 1
whoever has their telephone. So it has to say that this is meant, and is named each time:

```sh
cat > weak.toml <<'END'
version = 2

[purpose.share]
about = "person"
level = 0
allow_weak = true

[[prompt]]
id = "share-en"
version = 1
purposes = ["share"]

[keep]
call_days = 30
record_days = 365
END
consent-server check-rules weak.toml 2>&1
```

```text
rules, version 2
share: about the person, level 0, all parties, ask before each act
text share-en, version 1: share
Call-IDs and codes of numbers end 30 days after the call
all else ends 365 days after the last yes or no of a call has ended
warning: share: whoever says a person's name can agree for them
```

| Name at the top | Meaning |
|---|---|
| `operator` | Who asks, as a message to a contact says it. Without it no contact is asked |
| `text`, for a purpose | What such a message says of this use. Without it, the name of the purpose |
| `[recipient.WORD]` with `name` | The name of a recipient in such a message. In the interface it is `WORD` |
| `[basis.NAME]` | What you keep of a call [without a yes](#call-data-without-a-yes) |

At a SIGHUP the server reads the rules, the tokens and the certificates again. Rules that
were changed need a higher `version`. They hold for old records too.

### A transcript is like the recording

What was said is one thing, as sound or as text. `transcribe` is the purpose for a transcript and
for all that is made from one: captions, summaries and notes. Its rule may be stricter than that of
`record`, and not weaker: otherwise the server does not start, and says what is weaker. A rule for
`transcribe` without one for `record` is refused too.

### What is made from a recording

Whoever says no to a recording also says no to its transcript, and to what is shared or trained with
it. So a rule can say what a purpose is made from:

```toml
[purpose.share]
about = "person"
from = "record"
```

- **A no to the source is a no here**, and so is a withdrawal. The reason is `source-refused` or
  `source-withdrawn`. It ends with a yes to this purpose in a later answer: somebody can choose the
  text and not the sound. In one answer the no wins.
- **A yes holds only while that to the source does.** A yes names both records, the source in `sources`.
- **Nobody has to be asked for the source.** For captions that are not stored, a yes to `transcribe`
  is enough.
- **The rule may not be weaker than that of the source**, as with a transcript.

`transcribe` is always made from `record`. For `share`, `train` and `analyze`, each start warns if the
rule has no `from` and there is a rule for what it could name. A `from` without a rule, or one that
leads back to the purpose, is refused.

A purpose `voiceprint` is refused: a yes in a call is not enough for a print of somebody's voice.

### Which text asks for what

Somebody can agree only to what they were asked. So list each text that you play, with the
purposes that it names:

```toml
[[prompt]]
id = "record-en"
version = 1
purposes = ["record", "transcribe"]
```

A yes for a purpose that its text does not name is refused with 409 and the code `not-in-text`, and
nothing of that request is filed as a yes. A no counts, whatever the text was. The server cannot
hear the text: you say what is in it. Give each change of the wording a new version. Messages to a
contact need no entry, because the server writes them.

If no text is listed, a yes counts for each purpose that the switchboard sends. Each start warns of
that.

### Call data without a yes

An invoice needs the numbers and the length of a call, whatever the caller said. That is no consent,
and this server never calls it one: the answer for the purpose `call-data` stays `"allow": false`. Beside
it stands what you keep for another reason, and for how long:

```toml
[purpose.call-data]
about = "participant"

[basis.billing]
lawful_basis = "legal_obligation"
fields = ["from", "to", "start", "duration"]
days = 180
document = "records of processing, section 2"
responsible = "role:billing"
review = 2027-06-30
```

```json
{"allow": false, "reasons": [{"code": "no-record", "party": 0}],
 "other_basis": [{"name": "billing", "lawful_basis": "legal_obligation", "days": 180,
                  "fields": ["from", "to", "start", "duration"]}]}
```

Everything in a basis is required:

| Name | Values |
|---|---|
| `lawful_basis` | `contract`, `legal_obligation` or `legitimate_interests`. `consent` is refused: that is a yes |
| `fields` | Of `from`, `to`, `start`, `duration`, `outcome`, `call_id` (only as a code with a key), `ip`, `user_agent`, `stir_result`, `account` |
| `days` | 1 to 3650. Above 400 each start warns |
| `document` | Where you wrote down why this basis is a good one |
| `responsible` | Who answers for it, as a role: `role:billing` |
| `review` | The last day on which it is offered. After it each start warns |

Keys that were pressed, a location, the `Identity` token, names, free text and anything that was said are
refused as a field. Each start names each basis, and the journal has it with a signature.

**The server checks the form, and not whether your reason is a good one.** It does not know what
your programs keep. They have to keep only these fields, and for no longer than `days`.

- `other_basis` stands beside every no to `call-data`, also for a deleted call, and beside `done` in the
  answer to an objection. It never stands beside
  `not-ready`: a server that is not sure of itself offers nothing.
- A yes to `call-data` has no `other_basis`. It says in `fields` what is covered of the call, and in
  `party_fields` what is covered of the parties that agreed. What is about somebody who did not agree
  is not covered, also with `parties = "one"`.
- Each answer to `call-data` says in `places` how many parties the call has, and in `programs` the places
  of those that are programs. If a place is neither there nor in `party_fields`, this one did not
  agree.
- A party has one number everywhere, its place in the call from 0: in `parties` of `POST /v1/sessions` by the order
  there, in `party` of the answer to somebody who joins, of each reason and of each `basis`, and in
  `party_fields.parties` and `programs`. `places` is one more than the last one. It never changes.

**An objection** ends each basis of `legitimate_interests`, and no other one. Somebody sends it with
their reference for one call, or from the line for all calls of the person it was taken for:
`POST /v1/objections`. The answer says in `other_basis` what may be kept all the same. A deletion counts as an
objection. A member of staff can overrule one, with the `reason` `compelling-grounds` or `legal-claims`. The
stop log has the objection and not that: after a restore, overrule it again. The line has an objection of
its own, which stays if a dispute finds that it was somebody else. It is overruled with the first one as long as the line has the name. Of a call that is gone there
is nothing left to object to, and the answer has `done` and no `objection`.

### How long it is kept

```toml
[keep]
call_days = 30
record_days = 365
```

| Name | What ends | Default |
|---|---|---|
| `call_days` | Call-IDs and the codes of numbers, so many days after the call. For such a call no contact is asked any more | It stays, and each start warns |
| `record_days` | Everything about a call, so many days after its last yes or no has ended. An answer for all calls of a person ends in the same way, when no older call needs it. After that a question about the call gets 404, which is no yes | It stays, and each start warns |

Both are 1 to 3650 days. Choose `record_days` longer than any recorder can be without this server, and
as long as you may have to show a yes. It is done once a day and at each start, for at most 1000 calls
at a time. The next checkpoints do the rest. Until then what is too old has no yes, and a call that
was to be deleted has `deleted` as its answer. What is left are empty entries of the journal, and the
random names of calls in acts of the stop log. A person's file ends with `DELETE
/v1/people/ID`, and not by age. Backups that you made are yours to remove.

**With `[keep]`, a clock that is wrong could end everything for good.** So if the last entry of the
database is more than 7 days old, the server is `not-ready`: nothing ends and no answer is yes, but a no, a
withdrawal and a dispute count as always. The message names the day of the last entry. If the clock is
right, a member of staff sends `POST /v1/release` once. A server that was off for more than a week needs that,
and so does a copy of the database that is older than a week. One that runs has an entry at each checkpoint.

### A deletion, and what is left of a yes

A withdrawal with `delete` removes what is stored here about the conversation: Call-IDs, codes of
numbers, who was on the line, answers and their signed records. Every later question gets a no with `deleted`,
which also tells a recorder to delete. The answer says in `own_data` what became of the data here:

| `state` | Meaning |
|---|---|
| `removed` | It is gone |
| `later` | `why` is `not-over`: the call goes on. It is removed at the first checkpoint after its end |
| `held` | It has to stay, and `why` is `legal-hold`, `dispute` or `billing`. No answer is yes in the meantime |

Whoever got a [message](#a-code-through-a-known-contact) in that call can still answer NO for a day. That opens a
dispute about all that is in their name. So until then it stays here that this person was asked, without the call.

This server knows only its own data. A store of recordings has its own holds and its own answer.

A member of staff sets a hold with `POST /v1/sessions/ID/hold`: `by`, `reason` (one of these three words)
and if wanted a `note`. `POST /v1/sessions/ID/hold/end` ends it, with `by` and `note`. A hold goes before
a deletion, before `[keep]`, and before the erasure of a person, which is refused with 409 and the code
`held`. An open dispute holds too, also against an erasure. What the call on hold rests on stays with it:
answers for all calls of a person in it, and closed disputes about them. Whoever asks for the deletion gets the word, and never the note.

Somebody can take a yes back, have it deleted, and say later that they never agreed. So of each yes
a signed receipt stays: the purpose, the id, version and language of the text, the day, and codes
with a salt over the references and the number of the line. Each answer of a line has given it another
reference, and any of them finds the receipts. It has no name, number or time of day.
`POST /v1/receipts` finds it for the `reference` or the `number` that somebody brings, with
`call_date`. An answer has at most 100, and `more` says whether there are others. A receipt ends when its yes would have, plus `record_days`. If the codes of numbers
have ended before the deletion, only the reference finds it.

## Tokens and rights

| Right | It lets a program | For |
|---|---|---|
| `evidence` | Report calls, who is there, and key presses. Ask for a code | The switchboard |
| `reply` | Deliver what a contact answered | The program that has the messages |
| `ask` | Ask "may I?" | Whatever uses a conversation |
| `record` | See which calls to record, and when the needed consent was there | The gate, together with `ask` |
| `stop` | Withdraw, object and dispute | Everything that talks to people |
| `contacts` | Change the contacts of a person, erase a person | The customer system |
| `resolve` | Close a dispute, overrule an objection, open the server after a restore, confirm its clock | Named staff |
| `audit` | Read the journal, objections, and who relied on a record | An auditor |

No token can have `evidence` together with `contacts` or `reply`: such a program could make
up somebody who agrees. A token made with `--agent` is for a program with AI. It can have
`ask` and `stop`, and nothing else.

## The interface

JSON over HTTPS, with `Authorization: Bearer TOKEN`. A field that is not known is refused, so
nobody can state a level. An error is a problem document with a fixed `code`.

| Request | Right | What it does |
|---|---|---|
| `POST /v1/sessions` | `evidence` | A call begins: `parties`, `call_ids`, `recorder` |
| `POST /v1/sessions/ID/parties` | `evidence` | Somebody joins. With `parties = "all"` the answer is no until they have agreed. With `"one"` it stays as it is. If something of it is refused, they are in the call all the same, without that, and the text of the error says under which number. A call has at most 64 parties here, also those who have left: with one more, each answer is no |
| `POST /v1/sessions/ID/parties/PLACE` | `evidence` | Something became known: `kind`, `taken_for`, `staff_login`, `child`. A child and the name of a person on file count also if the rest is refused |
| `POST /v1/sessions/ID/evidence` | `evidence` | Somebody answered: `party`, `answers`, `by`, `at`, `prompt`, and if wanted `recipient`, `detail`, `scope`, `days`. A no needs neither `at` nor `prompt`, and counts whatever else is wrong with the request. Without a good `recipient` it is one to all, and without a good `scope` it is for this call. With `"scope": "all"` it reaches what a withdrawal on this line reaches, and `reached` says so |
| `POST /v1/sessions/ID/signed-number` | `evidence` | The `identity` headers of the call as they came, with `party`, `from`, `to`, `request`, `at` |
| `POST /v1/sessions/ID/confirmations` | `evidence` | Asks a contact of the person: `party`, `items`, `link`. The answer has the code to speak |
| `GET /v1/sessions/ID/confirmations/ID` | `evidence` | Whether the contact has confirmed |
| `POST /v1/sessions/ID/end` | `evidence` | The call is over |
| `POST /v1/replies` | `reply` | `channel`, `from` and `text` of an answer |
| `POST /v1/decisions` | `ask` | May I? `purpose`, `session`, `used_by`, and if wanted `recipient`, `detail` |
| `POST /v1/decisions/ID/renew`, `/end` | `ask` | The same question again; the act is over |
| `POST /v1/sessions/ID/agreed` | `record` | The intervals in which the consent that the rule needs was there, without the time in which another call had the same Call-ID |
| `GET /v1/recordings?recorder=NAME` | `record` | The calls that a gate is to look after |
| `POST /v1/withdrawals` | `stop` | `session` and `party`, or `reference` and `call_date`, and then `delete` and `client` too if wanted; `purpose` for one use only, `recipient` for one recipient. After 64 for single recipients or for purposes that the rules do not name, the next one is for all |
| `POST /v1/objections` | `stop` | Ends each [legitimate interest](#call-data-without-a-yes) in the data of a call, or of all calls of a person: `session` and `party`, or `reference`, `call_date` and `client` |
| `GET /v1/objections/ID` | `audit` | Whose it is, and whether it was overruled |
| `POST /v1/objections/ID/overrule` | `resolve` | The data is kept all the same: `by`, `reason`, and if wanted a `note` |
| `POST /v1/sessions/ID/hold`, `/hold/end` | `resolve` | Nothing of this conversation is removed, or it can be again: `by`, `note`, and for a hold the `reason` |
| `POST /v1/receipts` | `audit` | What is left of a yes after a deletion: `call_date`, and `reference` or `number` |
| `POST /v1/disputes` | `stop` | "That was not me": `session`, `party`, and if wanted the call it is `about`. While it is open, each answer about this line or person is no, also if one party is enough and this one did not answer |
| `GET /v1/disputes/ID` | `audit` | The calls in which the name was claimed, the records, and who relied on them |
| `POST /v1/disputes/ID/close` | `resolve` | `by`, `reason`, `outcome` (`same-person` or `other-person`), `calls`. With `other-person`, `calls` are those in which it was somebody else, or the one that the dispute is about. A call in which nobody was taken for this person gives 404, and the dispute stays open. What was said on a line stays with it. A yes for all calls from a call that is deleted never counts again |
| `PUT /v1/people/ID`, `DELETE` | `contacts` | All `contacts` of a person, and `staff`; erases a person |
| `POST /v1/release` | `resolve` | Opens a server that is closed, or confirms its clock [after 7 days without an entry](#how-long-it-is-kept): `by`, `reason` |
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

### Two lines of one person

A yes of a person to one call does not say on which line they are. So if more than one line of a call
is taken for the same person, it counts only for a line with evidence of its own: ask for a
confirmation with that `party` and `"link": true`, for each of them. Without it the reason is `not-linked`.

This also holds for a line that has left, as when somebody was cut off and dialled in again, because the
server does not hear that a line has left. For its place too the code has to be heard in
the call, so ask while the person is still on the phone. Later the yes of this person no longer
counts in this call, if the rule has `parties = "all"`.

## Signed numbers

Telephone companies can sign the calling number of a call: STIR/SHAKEN
([RFC 8224](https://www.rfc-editor.org/rfc/rfc8224.html),
[RFC 8588](https://www.rfc-editor.org/rfc/rfc8588.html)). The server checks such a signature
itself. The switchboard passes on the `Identity` header as it came. What it thinks of it counts for
nothing.

Level 1 needs attestation A, every check passed, and a number that is on the file of this person
alone, for 7 days before the call. **It says that a telephone company vouches for the number.** It
does not say who is on the telephone. So a rule about a person with level 1 needs `allow_weak`.

**State: verified against our own test authority, not yet on a carrier's line.** Many carriers take
the header out before a call leaves their network. Ask yours: "Do you pass the Identity header?"

| Checked | A token is refused |
|---|---|
| Form | Unless it is one token of the type `shaken` with ES256, in its full form |
| Numbers | For another calling or called number, and for a call that was forwarded: `request`, the number in the Request-URI, is not that in `to` |
| Time | If it is more than 60 seconds from the time of the call, and if the call is reported more than 10 seconds later |
| Address of the certificate | Unless it is https, a host that you named with `--stir-cert-host`, port 443 or 8443, and a public address. A redirect is not followed. A host without ML-KEM needs `--allow-classical-tls-to-cert-hosts`: standard error says when a certificate could not be fetched |
| Certificate | Unless it is good now, is for telephone numbers (`TNAuthList`, RFC 8226), covers this one, has no limits on what it may sign, and leads to an authority on the trust list |
| Taken back | If this certificate, or one that vouches for it, is on the list of those that were taken back |
| Signature | If it does not fit |
| Second use | If it comes in a second call. Then it counts in neither. So report a call that reaches you on two trunks as one session |

The lists are not part of this program. You fetch them, about once a day, into the directory of
`--stir-trust`. The server reads them again when a file has changed. If one is missing, wrong or too
old, no number counts as signed.

| File | Content | For the United States, on 23 December 2026 |
|---|---|---|
| `ca-list.json` | The signed list of authorities | `https://authenticate-api.iconectiv.com/api/v1/ca-list/20311209` |
| `ca-list-signer.pem` | The certificates of whoever signed it | The address `x5u` in the first part of that list |
| `revoked.crl` | The certificates that were taken back | `https://authenticate-api.iconectiv.com/download/v1/crl/20311209` |
| `revoked-signer.pem` | The certificates of whoever signed that | The address "CA Issuers" in that list |
| `administrator.pem` | The certificate of the policy administrator, which vouches for both signers | The last one in `ca-list-signer.pem` |

`consent-server check-trust DIR` checks the files, and prints the SHA-256 of `administrator.pem`.
Everything rests on this one certificate: compare it with one that you got another way.

These signatures are ES256, which the standard fixes. They are classical, and not post-quantum. The
answer names the algorithm, and without `--stir-trust` none is taken.

### An emulation, for tests

`stir-test` makes an authority of our own, a service provider, and tokens for calls. It is for
trying out a switchboard without a carrier. **It says nothing about anybody**, so it cannot be taken
for the real thing:

- Its lists are loaded with `--stir-test-trust` only. `--stir-trust` refuses them, and
  `--stir-test-trust` refuses all others.
- Each start warns, and every answer and every record has `"test": true`.
- A yes from such a server is none for a server that runs without the option, and none for
  `consent-client` and its gate without `--allow-test`.

```sh
umask 077
consent-server stir-test create --dir stir-test > /dev/null
consent-server stir-test serve --dir stir-test > stir-test.log 2>&1 &
echo $! > stir-test.pid
consent-server init --data test-data --stop-log test-stop-log
consent-server serve --data test-data --stop-log test-stop-log --listen 127.0.0.1:8447 \
  --rules rules.toml --tokens tokens.toml --stir-test-trust stir-test \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume > test-server.log 2>&1 &
echo $! > test-server.pid
cat > switchboard <<'END'
#!/bin/sh
exec consent-client request --url https://localhost:8447 --ca tls/ca.pem --token-file switchboard.token "$@"
END
chmod +x switchboard
until ./switchboard GET /health 2> /dev/null; do sleep 0.1; done
```

```text
{"ready":true,"test":true}
```

Each case that a switchboard can meet, one call for each:

```sh
from=+12025550123 to=+12025550100
token() { consent-server stir-test identity --dir stir-test --from "$from" --to "$to" "$@"; }
call() { # what it is, then the Identity header if there is one
  ./switchboard POST /v1/sessions '{"parties": [{"kind": "human"}]}' | sed 's/.*"session":"\([^"]*\)".*/\1/' > call
  ./switchboard POST "/v1/sessions/$(cat call)/signed-number" '{"party": 0, "identity": ['"${2:+\"$2\"}"'],
    "from": "'$from'", "to": "'$to'", "request": "'$to'", "at": "'"$(date -u +%FT%TZ)"'"}' > checked
  echo "$1: $(grep -oE '"(attestation|reason)":"[^"]*"' checked)"
}
call "correct A" "$(token --attestation A)"
call "correct B" "$(token --attestation B)"
call "correct C" "$(token --attestation C)"
call "unsigned" ""
call "signed for another number" "$(from=+12025550199; token)"
again=$(token)
call "the first call with a token" "$again"
call "the same token in a second call" "$again"
call "an hour old" "$(token --case expired)"
call "unknown authority" "$(token --case unknown-authority)"
call "certificate taken back" "$(token --case revoked)"
call "broken signature" "$(token --case broken-signature)"
kill "$(cat test-server.pid)" "$(cat stir-test.pid)"
```

```text
correct A: "attestation":"A"
correct B: "attestation":"B"
correct C: "attestation":"C"
unsigned: "reason":"no-token"
signed for another number: "reason":"other-number"
the first call with a token: "attestation":"A"
the same token in a second call: "reason":"replayed"
an hour old: "reason":"stale"
unknown authority: "reason":"unknown-authority"
certificate taken back: "reason":"revoked"
broken signature: "reason":"bad-signature"
```

## Backups, and a restored database

An old copy of a database brings back what was withdrawn. So each act that ends a yes is also
in the stop log, before the server says that it is done.

- **Put `--stop-log` on another volume**, and do not restore it together with the database.
- To back up, stop the server and copy the directory of `--data`. Keep a copy of `store-key`
  apart from it: whoever has both can read the contacts.
- At each start the server compares both. If the database is behind, it does again what the
  stop log has, and begins a new epoch. A yes that was lost stays lost.
- An erasure blanks what named the person in both files, and a deletion what was about the call. While the
  server is closed, the stop log keeps it until the release. A
  copy that you keep of the stop log still has it.
- An erasure also removes the Call-IDs of the person's calls. Codes over them, made with a secret key, stay
  for a day after the end of each call, so that no recorder takes it for another one.
- Three kinds of acts stay after a deletion, because an older copy needs them: the end of a hold, the
  closing of a dispute, and a dispute about all that a person said. They have random names of calls,
  and the last one the id of the person until an erasure. The closing has a code over that id, made with a
  secret key, which stays. None has a contact or a number.
- With `record_days`, acts about calls that are older than that and a year are blank too. By then every
  yes in a backup from before them has ended. The end of a hold and the closing of a dispute stay.
- If the stop log is missing, older or changed, **every answer is no** until a member of staff
  has looked and sent `POST /v1/release`. That is in the journal.

Somebody who restores both together to one old moment is not noticed.

## Certificates

The certificate proves which server this is. With a key for ML-DSA
([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)) that proof is post-quantum too. As far as
we know no public authority issues such a certificate, so it is for a private network. A server can
have two: one with ML-DSA, and a classical one for clients that have no ML-DSA in TLS.

- `consent-server cert create` writes both into `cert.pem`, their keys into `key.pem` and both
  authorities into `ca.pem`, the classical one first. `--algorithm es256`, `ml-dsa-65` or
  `ml-dsa-87` makes one alone. It never overwrites a file. vcon-server and sipnab have the same
  command, and the files fit.
- The server takes the certificates of a file in any order, with those that vouch for them. Other
  programs mostly read the first: put one pair after the other, each certificate before those that
  vouch for it.
- Certificates can also be in files of their own. Then `--tls-cert` and `--tls-key` are there twice.
- A client that says it checks ML-DSA gets that certificate. Every other client gets the classical
  one, and so does one that offers cipher suites of TLS 1.2 alone, which has none for ML-DSA. Such
  a client needs `--allow-classical-tls`.
- So a client with ML-DSA has to trust the authority of that certificate. `ca.pem` has both. If
  yours are two, give the clients both before you start the server with two certificates.
- Two certificates of one kind, a key without its certificate, or a certificate that has no key and
  is in the chain of no other stop the start. The message has the file, the place in it and the reason. At a SIGHUP the same
  is refused, and the old certificates stay.

A client that trusts both authorities still trusts the classical one: whoever breaks ECDSA can
pretend to be the server. To close that, give clients the authority with ML-DSA alone, or
`--require-post-quantum-certificate`.

## What is protected, and how

| What | How |
|---|---|
| Connections | TLS 1.3 with ML-KEM ([FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)) only. `--allow-classical-tls` lets others in, and each start warns |
| Certificates | ML-DSA ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)) for clients that can check it, and a [classical one](#certificates) for others. A client can demand the first with `--require-post-quantum-certificate` |
| Records and checkpoints | Signed with ML-DSA-65, or ML-DSA-87 with `init --algorithm ml-dsa-87`. There is no classical choice. `alg` is in each signature |
| Contacts, Call-IDs, names of staff | AES-256-GCM, contacts under a key for each person, which an erasure destroys |
| Finding a number | HMAC-SHA-384 with a secret key |

**The database file as a whole is not encrypted.** Whoever reads it sees the ids of people as
your customer system chose them, times and purposes. Give people ids that say nothing, and
encrypt the disk.

The signatures of [signed numbers](#signed-numbers) are classical: the standard fixes that. A
classical certificate and its authority stay classical, and as far as we know no public
authority issues certificates with ML-DSA.

| Exit status | Meaning |
|---|---|
| 0 | It is done |
| 1 | It is refused or failed, and the message says why |
| 2 | The command line is wrong |

## License

MIT or Apache-2.0, at your option.
