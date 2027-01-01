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

[Without a compiler](#without-a-compiler) has ready programs for Linux. To build it, you need Linux or
another Unix, [Rust](https://rustup.rs/) 1.89 or later and a C compiler:

```bash
cargo install --locked consent-server
cargo install --locked consent-client
```

This installs the newest version on [crates.io](https://crates.io/crates/consent-server), and the page
there describes that version. This page is about the code beside it, which can be newer: `cargo install
--locked --git https://github.com/NormB/consent-server consent-server consent-client` installs that.

### Without a compiler

From 0.4.2 on, each [release on GitHub](https://github.com/NormB/consent-server/releases) has the
program for Linux on x86_64 and aarch64, as an archive and as a Debian package, and there is a container
image for both. The program is static: it needs no library of the system, and so runs on any
distribution. `consent-client` has releases of its own, for a machine that only asks.

**The Debian package** is for Debian and Ubuntu. It makes the user `consent`, the directories
`/etc/consent-server` and `/var/lib/consent-server`, and a unit for systemd. It starts nothing:
[run it as a service](https://consent-server.com/docs/service/) has what comes next. An update does not
restart a server that runs. Make a backup first, then restart it yourself. A program in `/usr/local/bin` and
a unit in `/etc/systemd/system`, from an installation by hand, go before those of the package:
[remove them](https://consent-server.com/docs/install/#from-by-hand), and look at the version afterwards:

```bash
arch=$(dpkg --print-architecture)
gh release download consent-server-v0.4.3 --repo NormB/consent-server
sha256sum -c --ignore-missing SHA256SUMS
sudo apt install "./consent-server_0.4.3-1_$arch.deb"
```

**The archive** also has the unit, the licenses of everything in the program, and beside it a
list of its crates (SBOM, CycloneDX):

```bash
name=consent-server-0.4.3-$(uname -m)-unknown-linux-musl
tar -xzf "$name.tar.gz"
sudo install "$name/consent-server" /usr/local/bin/
```

[Checking a release](https://github.com/NormB/consent-server/blob/main/RELEASING.md#checking-a-release)
shows which commit and which workflow the files and the image came from.

**The container image** has the server, its health check and the certificates of public
authorities, but no shell. It runs as the user 65532, or as the one that you name.
[Run it in a container](https://consent-server.com/docs/container/) has every command.

- The stop log is in a volume of its own, `/var/lib/consent-stop-log`. Take a directory on another disk
  for it. Without a volume, it is gone with the container, and then every answer is no.
- The health check asks `/alive` at the address of the metrics, so the container is unhealthy without
  `--metrics 127.0.0.1:9095`. It says that the server answers, and not that it is ready: a closed
  server needs a person, and a new start does not open it. Kubernetes ignores the health check of an
  image: give it `/usr/local/bin/consent-health` as an `exec` probe.
- The private key of the certificate has to belong to the user of the container, with the mode 0600.
- `--message-command` needs a program in the image. There is none, so build an image of your own on
  this one.
- There is no tag `latest`: choose a version.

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

`"second_copy":false` means that this stop is in the database alone until the server is
[released](#without-a-good-stop-log): do not put that off, and do not lose this database before it.

Every record of an answer is a signed entry of a journal, and a signed checkpoint covers the
other entries. Both can be checked without a network. `--public-key` takes the key from another
place than beside the database:

```sh
kill "$(cat server.pid)"
while kill -0 "$(cat server.pid)" 2> /dev/null; do sleep 0.1; done
consent-server verify --data data --stop-log stop-log | sed -n 1p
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

**A transcript needs both yeses,** one to `transcribe` and one to `record` that holds, of each party who has to agree. This
is so for captions that nobody stores too, and for what is made from a transcript. Without the yes to the recording
the reason is `source-missing`, and if it is over, `source-expired`. The two can come in any order, and the transcript is agreed from
the later one on. Each start names a text that asks for `transcribe` and not for `record`. For a call from
[before the update to 0.5](#before-an-update-to-05), a yes of then to `transcribe` alone stays enough.

### What is made from a recording

Whoever says no to a recording also says no to its transcript, and to what is shared or trained with
it. So a rule can say what a purpose is made from:

```toml
[purpose.share]
about = "person"
from = "record"
```

- **A no to the source is a no here**, and so is a withdrawal. The reason is `source-refused` or
  `source-withdrawn`. It ends with a yes to this purpose in a later answer, and for a transcript it takes a new yes to
  the recording too. In one answer the no wins.
- **A yes holds only while that to the source does.** A yes names both records, the source in `sources`.
- **A yes to the source for less limits this one.** After "a summary only" of the recording, or a yes to it for
  fewer days, this one is for no more, whichever of the two came first. It reaches as far as a no to the source
  would, and it needs no level.
- **Nobody has to be asked for the source, except for a transcript.** A yes to `share` is enough without one to
  `record`. So is one that somebody gives when their yes to the source is over.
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
| `record_days` | Everything about a call, so many days after its last yes or no has ended. From that moment each question about the call, about now or about the past, gets 404, which is no yes, also if its data is only removed later. A call on hold or in an open dispute keeps its data and its answers. The answers for all calls of a person go together, so many days after the last of them has ended and when no older call needs one. Until then one that has ended stays too, so that no earlier one counts again. If a no is among them, all of them stay as long as the person is on file. | It stays, and each start warns |

**A no for all calls has no end, because it must not be forgotten.** Only a later yes to that purpose
ends it, or an erasure. A later yes counts only on a line that is surely theirs, so the no stays on file beside it.
What stays of the no is the purpose, the day and the id of the person: no words and no recording. The yeses for all
calls that have ended stay beside it, with what was filed with them.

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
and so does a copy of the database that is older than a week. One that runs has an entry at each checkpoint. A no that was
said while the clock was wrong counts at once. For what was recorded before, it counts from the moment at which staff
confirm the clock, so confirm it soon.

**The server trusts its clock.** Keep it right, for example with NTP, and watch `/ready`: the status 503 means `not-ready`.
While the clock is earlier than the last entry, every answer is no. If it was wrong, confirm it at once with
`POST /v1/release`, and do not wait until it has reached that entry. If it had been ahead, some times are
later than the one that you confirm. The release then does this:

- A call that began at such a time, or in which somebody joined, left or said yes at one, is in doubt. So is one
  with the same Call-ID, unless it was over before. A call in doubt has no yes. Each call that the release puts
  in doubt is named in `in_doubt`, and is on hold with `two-stories` until staff [end that](#without-a-good-stop-log).
- A yes for all calls from then ends, with each earlier one that it replaced. Ask again.
- A question to a contact that has no answer yet ends. Its code gets `not-confirmed`, so ask again. If three
  messages went out then, wait an hour from the release.
- A contact that was confirmed then counts as confirmed at the release.

A release does not find what a clock did that was behind, that was wrong for longer than it was ahead, or that
nobody confirmed. Treat the calls of that time as calls without a yes. With `[keep]`, what a clock ahead by up
to 7 days removed as too old is gone. What the switchboard sends in `at` and `since` comes from its own clock
and not from this one, so send both.

### A deletion, and what is left of a yes

A withdrawal with `delete` removes what is stored here about the conversation: Call-IDs, codes of
numbers, who was on the line, answers and their signed records. Every later question gets a no with `deleted`,
which also tells a recorder to delete. The answer says in `own_data` what became of the data here:

| `state` | Meaning |
|---|---|
| `removed` | It is gone |
| `later` | `why` is `not-over`: the call goes on. It is removed at the first checkpoint after its end. With `closed` the server is closed, and it is removed after the release |
| `held` | It has to stay, and `why` is `legal-hold`, `dispute` or `billing`. No answer is yes in the meantime |

**A yes for all calls stays,** also if it was given in this one: it is theirs, and not of the call. Then `own_data`
has `all_calls` with `still-agreed`, and in `withdraw` how to take it back. A no for all calls stays too.

Whoever got a [message](#a-code-through-a-known-contact) in that call can still answer NO for a day. That opens a
dispute about all that is in their name. So until then it stays here that this person was asked, without the call.

A stop that the database cannot read is read from the stop log. If neither copy can be read, the deletion is done
for the rest, `unread_acts` in the answer says how many there are, and every answer is no until a release.
**A release gives these stops up.** So look for a good copy first. The same holds when a person is erased.

This server knows only its own data. A recorder that asks hears of the hold: beside each yes and each no,
and in the answer of `/agreed`, stands `held` with `true`. **Then it must remove nothing of the call
yet,** also if the no says `deleted`, or if the call has another session with a no. A hold allows no use:
what the answer refuses stays refused. When the hold has ended, `held` is
gone from the next answer. Why it is on hold is not said there, because that can be about a person: it is
in `GET /v1/holds`, for the right `audit`. Read any value but `null` and `false` as a hold.

**An open dispute keeps the whole call, for everybody in it.** If somebody else on the line takes their yes back
or asks for the deletion, all use ends at once, and the data and the recording go only when the dispute
is closed. The answer then has `held` with `true`, also if its own reason is `withdrawn`.

**Write no name of a person into `reason` and `note`.** An erasure removes this text from what staff did about the person
and about their calls. `by` and the outcome stay, and `GET /v1/disputes/ID` shows them. The `reason` of a release and
that of a deletion stay too.

**No dispute and no hold ends by itself.** So let somebody of the staff look at `GET /v1/holds` each day. It
has the number of both in `count`, and in `holds` the oldest first: `kind` (`dispute` or `hold`), `since`,
`session`, and the name of the `dispute` or the `reason` of the hold, with who set it: `by` and `note`. A dispute about all calls of a person has no
`session`. Each start of the server names the numbers too. If nobody knows since when a call is on hold, as
after an update of a restored 0.3, `since` is the begin of the call.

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
| `POST /v1/sessions` | `evidence` | A call begins: `parties`, `call_ids`, `recorder`, and a random `key` if you can send it twice. The same report with the same key within a minute is the same call |
| `POST /v1/sessions/ID/parties` | `evidence` | Somebody joins. With `parties = "all"` the answer is no until they have agreed. With `"one"` it stays as it is. If something of it is refused, they are in the call all the same, without that, and the text of the error says under which number. If the report comes late, send `since`, the time at which they joined: that time is not agreed either. Without it they are in the call from the report on. In `leg` you can give your own name for the line: the same one again is `already` there, until it has left. Without it, each report is one more party. A call has at most 64 parties here, also those who have left: with one more, each answer is no |
| `POST /v1/sessions/ID/parties/PLACE` | `evidence` | Something became known: `kind`, `taken_for`, `staff_login`, `child`. A child and the name of a person on file count also if the rest is refused |
| `POST /v1/sessions/ID/parties/PLACE/left` | `evidence` | [Somebody left](#somebody-leaves-the-call), and the call goes on. If the report is late, `at` says when that was. Said again, it has `already` and changes nothing |
| `POST /v1/sessions/ID/evidence` | `evidence` | Somebody answered: `party`, `answers`, `by`, `at`, `prompt`, and if wanted `recipient`, `detail`, `scope`, `days`. A no needs neither `at` nor `prompt`, and counts whatever else is wrong with the request. Without a good `recipient` it is one to all. Without `scope` it is for this call, and with one that cannot be read or is there twice it is for all calls. With `"scope": "all"` it reaches what a withdrawal on this line reaches, and `reached` says so. A yes has to be [said after each no](#which-came-first-a-yes-or-a-no). The same answer with the same `at` is one answer, and has the same `records`. Two different ones with the same `at` for the same calls count only for what both allow |
| `POST /v1/sessions/ID/signed-number` | `evidence` | The `identity` headers of the call as they came, with `party`, `from`, `to`, `request`, `at` |
| `POST /v1/sessions/ID/confirmations` | `evidence` | Asks a contact of the person: `party`, `items`, `link`. The answer has the code to speak |
| `GET /v1/sessions/ID/confirmations/ID` | `evidence` | Whether the contact has confirmed |
| `POST /v1/sessions/ID/end` | `evidence` | The call is over |
| `POST /v1/replies` | `reply` | `channel`, `from` and `text` of an answer. A NO counts for each question of the last day to somebody with this contact, whichever way the question went. A STOP ends the messages to this number, and START allows them again: `started`, or `not-stopped` if there was no STOP. For a day after a restore, a NO is one to all that is in this person's name, and `reached` is `person` |
| `POST /v1/decisions` | `ask` | May I? `purpose`, `session`, `used_by`, and if wanted `recipient`, `detail` |
| `POST /v1/decisions/ID/renew`, `/end` | `ask` | The same question again; the act is over |
| `POST /v1/sessions/ID/agreed` | `record` | The intervals in which the consent that the rule needs was there, without the time in which another call had the same Call-ID, as long as both began within a day. A no ends one when it was said, if its `at` is earlier than the request. A yes for less does the same to [each one that it reaches](#for-how-much). The times are as exact as the clocks: to within 10 seconds. **What an answer gave you before a late no came, nobody can take back:** ask again before you hand the recording on |
| `GET /v1/recordings?recorder=NAME` | `record` | The calls that a gate is to look after |
| `GET /v1/recordings/changes?recorder=NAME&after=PLACE` | `record` | [Which files have to go](https://consent-server.com/docs/files/), stay or be looked at, in the order of the last change. The server needs `--name` |
| `POST /v1/recordings/ID/done` | `record` | The files are gone: `what`, `place`. The token has to be for this recorder |
| `POST /v1/recordings/ID/looked-at` | `resolve` | The same, said by staff: `what`, `place`, `by` |
| `POST /v1/withdrawals` | `stop` | `session` and `party`, or `reference` and `call_date`, and then `delete` and `client` too if wanted; `purpose` for one use only, `recipient` for one recipient. If one of these is wrong, the answer is 400 and the stop counts all the same, for everything if need be. Beside `code` and `detail` it has the members of a good answer, so `reached` says whether it was for this call only. The same holds for an objection, a dispute and a no in an answer. After 64 for single recipients or for purposes that the rules do not name, the next one is for all |
| `POST /v1/objections` | `stop` | Ends each [legitimate interest](#call-data-without-a-yes) in the data of a call, or of all calls of a person: `session` and `party`, or `reference`, `call_date` and `client` |
| `GET /v1/objections/ID` | `audit` | Whose it is, and whether it was overruled |
| `POST /v1/objections/ID/overrule` | `resolve` | The data is kept all the same: `by`, `reason`, and if wanted a `note` |
| `POST /v1/sessions/ID/hold`, `/hold/end` | `resolve` | Nothing of this conversation is removed, or it can be again: `by`, `note`, and for a hold the `reason` |
| `POST /v1/sessions/ID/delete` | `resolve` | Deletes a call without its reference: `by`, `reason`. It waits for the same as with one |
| `GET /v1/holds` | `audit` | [What the staff has to end](#a-deletion-and-what-is-left-of-a-yes): the number of open disputes and holds, and the oldest 1000. `unconfirmed` has the deletions that no recorder has confirmed |
| `POST /v1/receipts` | `audit` | What is left of a yes after a deletion: `call_date`, and `reference` or `number` |
| `POST /v1/disputes` | `stop` | "That was not me": `session`, `party`, and if wanted the call it is `about`. While it is open, each answer about this line or person is no, also if one party is enough and this one did not answer. The same one again has `already` and the same `dispute` |
| `GET /v1/disputes/ID` | `audit` | The calls in which the name was claimed, the records, who relied on them, and who closed it: `by`, `reason`, `outcome` |
| `POST /v1/disputes/ID/close` | `resolve` | `by`, `reason`, `outcome` (`same-person` or `other-person`), `calls`. With `other-person`, `calls` are those in which it was somebody else, or the one that the dispute is about. A call in which nobody was taken for this person gives 404, and the dispute stays open. If a call has the name on more than one line, the answer is 409 `which-lines` with their places: say in `lines` which it was, each as `session` and `party`. What was said on a line stays with it, and what was said there for all calls stays with each line that is named. A yes for all calls from a call that is deleted never counts again |
| `PUT /v1/people/ID`, `DELETE` | `contacts` | All `contacts` of a person, and `staff`; a STOP holds for the number, whoever has it, until START or UNSTOP comes from it or the last person who had it is erased, and `stopped` says at which places in `contacts` such numbers are; erases a person |
| `POST /v1/release` | `resolve` | Opens a server that is closed, or confirms its clock [after 7 days without an entry](#how-long-it-is-kept): `by`, `reason`. If no copy of a stop can be read, the answer is 409 `unread-acts` with the numbers. Name them in `give_up` if there is no better copy. Without a good stop log it is 409 `which-database`: say in [`database`](#without-a-good-stop-log) which one this is |
| `GET /v1/journal?from=N` | `audit` | The entries, which name nobody |
| `GET /v1/records/HANDLE/decisions` | `audit` | Every program that was told yes because of a record |
| `GET /v1/keys` | none | The public key of the records |
| `GET /ready` | none | Whether an answer can be yes: 200, or 503 with the `reason` while every answer is no. For a monitor |
| `GET /health` | none | 200 as long as the server takes requests, with the same in `ready`. For a load balancer: a closed server still takes each no and each stop |

A reference can be guessed only slowly: after 10 wrong ones in a minute from one `client`, and 30
from one token, the answer is 429. **A web page has to send `client`,** something that differs for
each visitor, such as a hash of the address. Without it one visitor can use up the tries of all.

For tools, [`contract/openapi.json`](https://github.com/NormB/consent-server/blob/main/contract/openapi.json) describes
each request and answer. [`examples/ask.py`](https://github.com/NormB/consent-server/blob/main/examples/ask.py) is a
recorder in Python to copy from. A curl or a Python needs OpenSSL 3.5 or later for ML-KEM.

### Monitoring

`consent-client ready` ends with 0 while the server can say yes, and with 1 while every answer is no. It asks `GET /ready`,
which has the status 200 or 503. A load balancer asks `GET /health` instead: it has 200 also while every answer is no,
because a no and a stop count then too. `serve --metrics
127.0.0.1:9095` gives numbers in the text format of Prometheus at `/metrics`, on a loopback address only: whether it is
ready, answers and refusals, open disputes and holds, stops that are not in the stop log, and when the certificates end.
No person, no call and no token is in them, but each program on the machine can read them. `/alive` there says only that
the process answers, and never waits for the database. From 30 days before a certificate ends, the log has a line with
`CERTIFICATE ENDS:` each day. [The page about it](https://consent-server.com/docs/monitoring/) has alarms to begin with.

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

### Which came first, a yes or a no

Requests can come late, twice, or in another order than people spoke. So `at` says when a yes was said,
and it ends a no only if it was filed later **and** said later:

- **In one call** the switchboard's own times are compared. At the same moment, the no wins.
- **Against a no from elsewhere,** such as a website or a message, the yes has to be more than 10 seconds
  later, because the clock of a switchboard can differ from the server's by that. If the no was seen in another
  call, it is 20: that switchboard can be wrong the other way.
- A no without a time that can be used has the one at which the server filed it, and a code the one at which
  the question was asked. That is the clock of the server, so here too it takes more than 10 seconds.

Otherwise the answer is 409 `said-before`, and to a code it is `not-confirmed`. Ask again: the same yes
counts if it is said again. A yes that was seen more than 10 seconds before or after it came is `late` for each
purpose, and is not filed. A late no counts.

**A yes for less that is refused ends the yes for more.** Whoever said "a summary only", or named fewer days, does
not want the rest any more, whatever was wrong with the report: it came late or after the call, had no text or no time,
or the server was closed. A `detail` or `days` that cannot be read counts as less. To a closed server a right code for
a summary does the same; a wrong, used or old code is nobody's word. So this call is a no until somebody agrees again, and for `"scope": "all"` each later call
too. The answer is the refusal, and `records` names the noes, which say `refused-yes` in `by`. The same report with
the same `at` counts once. Nothing ends if nobody had agreed to more, with `said-before`, and for a purpose that the text does not
name.

### For how much

The last answer says for how much and for how long, wherever a no in its place would count:

- After "a summary only" in this call, the whole of this call is a no, also if there is an earlier yes for all
  calls. Other calls go on. After "a summary only" for all calls it is so in each call from this one on.
- Without a `recipient` it is about each of them. A summary for Acme says nothing about Globex. A question that
  names no recipient is reached by each one.
- It counts for each line with the name of the person, also if nobody has shown that it is them, and for
  whoever gets the name of the line later. What another line of theirs agreed to for itself goes on. As a
  yes it counts only where a yes does.
- A yes for fewer days ends each earlier one that it reaches no later than itself. Without `days` a yes of a
  line is for 90 days, so it ends an earlier one for 365 days in this call then too.
- After a no, a yes to "a summary only" ends that no for a summary. For the whole the no stays, also with
  `parties = "one"`. A yes whose days are over has ended the no all the same: the reason is then `expired`, and with
  `parties = "one"` the yes of somebody else is enough.
- A later yes for more brings it back. If it came less than 10 seconds after the one for less, from another
  call 20, nobody can tell which was the last one, and the one for less holds. The answer is still 200: it is
  filed. **What counts now, only `POST /v1/decisions` says.** If it is a no, ask again.

### Two lines of one person

A yes of a person to one call counts for the line on which they were asked. If another line of the call
is taken for the same person, it counts there only with evidence of its own: ask for a confirmation
with that `party` and `"link": true`. Without it the reason is `not-linked`. A yes from before 0.4 does
not say on which line it was, so then each of the lines needs that evidence.

### Somebody leaves the call

When somebody hangs up or is put through, and the call goes on, send
`POST /v1/sessions/ID/parties/PLACE/left`. If nobody says so, the server takes them for one who is still
there. Whoever comes back is a new party.

- **What is recorded from then on needs no yes of theirs.** With `parties = "one"`, their yes is no
  longer the one that is enough.
- **Every other use still needs it,** because they can be heard in what was recorded before. With
  `parties = "all"` a transcript of the call needs the yes of everybody who was ever in it.
- **Their no stays a no.** Somebody who said no, was cut off, dialled in again and says yes is not
  recorded in this call, unless a contact of theirs confirms both lines: one confirmation with
  `"link": true` for each `party`. That also works for the line that has left, while the person is on the
  phone to hear the code. Without it, begin a new session if it is a new call.
- **A no on the line of a program stays too,** until the call ends. A program cannot agree, so nothing on
  its line can take the place of that no, and a dispute ends only what was agreed to. If it was a person
  after all, let them in as a new party: that does not end it either, so begin the next call with the right
  kind.
- **They can agree to nothing any more** on that line: a yes gives 409 with `left`. A no still counts.
- **The 65th party cannot leave,** because it stands for all who came after it: 409 with `too-many`.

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
- A stop that is said again on the same line gets no new record. It is a line with its time in the file `repeated.log` of the stop log, which
  is written anew at each start and when it gets long. If you copy the stop log, copy the whole directory: from
  the first start of 0.4 on, a stop log without this file is a damaged one, and every answer is no. A single line
  that somebody took out is not noticed. It is written again from the database, unless that is an older copy.
- To back up, stop the server and copy the directory of `--data`. Keep a copy of `store-key`
  apart from it: whoever has both can read the contacts.
- At each start the server compares both. If the database is behind, it does again what the
  stop log has, and begins a new epoch. A yes that was lost stays lost. If it was for less than an earlier
  one, for fewer days or only for a summary, the earlier one ends too: for all calls from the call of the
  lost one on, or for this call alone. In that call the line then is `withdrawn` until it says a yes again, and
  with `parties = "one"` that is a no for the whole call. What it said here before a release, when two
  stop logs came together, has to be said again too.
- For a day after that, a NO from a known contact opens a dispute about all that is in this person's name,
  because nobody can tell any more what was asked. It is no until staff have closed it. The answer names it
  in `disputes`.
- A restore is found by the last number of the journal, which the stop log has too. If the machine lost its
  power, what came since the last checkpoint can be missing: up to ten minutes, or your
  `--checkpoint-interval`. A copy from that time is then not known for one.
- An erasure blanks what named the person in both files, and a deletion what was about the call. If the
  server is closed by that, the stop log keeps it until the release. A
  copy that you keep of the stop log still has it.
- An erasure does not stop or delete calls. Whoever wants that too withdraws or deletes the call first. Its answer has the
  first 1000 calls of the person in `calls`: `session`, `recorder`, and in `used_by` who was told yes. Look there for files.
- An erasure also removes the Call-IDs of the person's calls. Codes over them, made with a secret key, stay
  for a day after the end of each call, so that no recorder takes it for another one.
- Three kinds of acts stay after a deletion, because an older copy needs them: the end of a hold, the
  closing of a dispute, and a dispute about all that a person said. They have random names of calls,
  and the last one the id of the person until an erasure. The closing has a code over that id, made with a
  secret key, which stays. None has a contact or a number.
- With `record_days`, acts about calls that are older than that and a year are blank too. By then every
  yes in a backup from before them has ended. An act counts as old from when it was filed, whatever time it
  says. One that came with a restore, a release or an update waits for an act that was filed after it and is as
  old. The end of a hold and the closing of a dispute stay.
  So do a hold and an open dispute, with all acts about that call, until the stop log has their end.
  While any of them is open, an act about a person that names no call stays too. A dispute about all
  that a person said can reach every call, so while one is open no act about any call goes blank. Close
  the disputes that are settled. A hold of a call that this database does not have can end only after a
  copy with the call is put back.
- A copy from before a deletion has the call again if the deletion is older than `record_days` and a year. If
  somebody disputes that call before the server removes it, or a NO by text message opens a dispute about all
  that they said, its data stays until staff close the dispute. Nothing is allowed meanwhile.
  A hold on a call that such an old copy brought back keeps it as that copy had it: what was said about it since is
  not in its answers.
- If the stop log is missing, older or changed, **every answer is no** until a member of staff
  has looked and sent `POST /v1/release`. That is in the journal.

Somebody who restores both together to one old moment is not noticed.

### Without a good stop log

What people take back meanwhile is in the database alone, and the answer has `"second_copy":false`. So
do not put the release off, and do not lose this database before it.

**A closed server keeps everything longer.** An erasure, and a change of a person or a contact, gets 503
`not-ready`: send it again after the release. So are the kind of an unknown line and the end of a hold. A
login of staff and a signed number show nothing then, nor does a number that was signed before the
release: report the login again, and send a new token. A deletion of a call counts as a no at once, and its data go after
the release. What is too old stays until then too. All else that somebody takes back, and a hold, is taken.

**A name counts while the server is closed, also if this database does not know the person.** The answer is 404
`unknown-person` as always. After the release the line gets the name if the stop log knows them, otherwise when
you put them on file, unless it has another one by then. If the line has another name already, the answer is 409
`known`, and each answer about this call is no from then on, also after the release. It is so too if two names
came for one line and the stop log knows the first one. These calls are in `GET /v1/holds`, with the reason
`two-stories`. Begin a new call and ask again.

**If this database lacks the call, the line or the reference, the server keeps nothing and says so.** It can
have begun since the backup. The answer to a no, a dispute, an objection, a hold or a report is then 503
`not-ready`, and not 404. Write these requests down, and send them again after the release: for somebody who
joined since the backup they count then. A call that began since the backup stays unknown. If somebody took back
a yes for all calls in such a call, say it for them on the line of another call with their name.

**While the server is closed, send each dispute as always, and once more with `about` and the same call.** The database can
have another name on that line than the stop log: then the dispute is open for both after the release. If the line has no
name here, the second one gets 503 `not-ready`, and the first one is filed. A no of the line counts for the other name
from the release.
A STOP or a NO from a number that only the stop log has on file is done at the release. After a NO the staff
then finds a dispute about all in this person's name.

**Stop the server before you put a stop log back.** What it was told between the damage and the good file
is in the database alone, and a running server does not look for a file that somebody has put there.

First look for a good copy, and put it in the place of the bad one. A release does first what the good
part of the stop log has and the database lacks. If the stop log is still not good, nobody but you can tell
whether the database is an older copy. So `POST /v1/release` needs `database`:

| `database` | What it says | What it does |
|---|---|---|
| `current` | This is the one that was in use | Everything goes on as it was |
| `restored` | This is a backup, or you do not know | Each yes on file ends, and so does each basis of `legitimate_interests` for call data: an objection since the backup is not known here. A basis of `contract` or `legal_obligation` stays. No contact on file gets a message or counts until you put it on file again. Each no stays. For the people and calls that are on file now, a basis of `legitimate_interests` does not come back |

If the mark or the last checkpoint beside the stop log is of a later time than the database, that proves a
backup: `current` gets 409 `older-database`. **What the server cannot prove, it takes from you. If you say
`current` about a backup, what was taken back since then can count again.** After `restored`, do again
each deletion and each erasure since the backup, from your own records: nothing here knows of them. The answer
says that too. **If an erasure after a restore gets 404, that does not say that nothing is held about them: send
`PUT /v1/people/ID` with `"contacts":[]`, and then the erasure again.** The stop log can still have their id.
A reference that somebody got after the backup is not known here either, so it deletes nothing. A call that has
no other one stays until `[keep]` ends its data, if `record_days` is set. An erasure of the person takes what
names them out of it, and does not delete the call.

If two stop logs were put together in a release, a newer copy of the database that is restored later is
closed as well, and needs the same word.

### Two stories

If the closed server took something, and the stop log has other acts from after the backup, they can contradict
each other: one of them erased somebody of whom the other one has something since, or both say who is on one
line. A name that this server did not know counts for that too: if the stop log has anything else about the same
line, that is two stories. After the release, `DELETE /v1/people/ID` removes a name that still waits, so no line
gets it later. It does not end the doubt of a call. The server does not guess. The release gets 409
`two-stories`, nothing is done, and `two_stories` has:

| Number | What it counts |
|---|---|
| `calls` | Calls that are in doubt for good: each answer is no. Those whose data this server has are put on hold |
| `off_file` | Persons who are taken off file |
| `held` | Those of them with a call on hold or an open dispute. The hold stays, but this server no longer knows who it was |
| `asked_again` | Persons who stay on file, and whose yes for all calls ends |

1. Stop the server, copy the directory of `--data`, and start the server again. While it runs it writes there, also
   when it is closed, and a copy from then can be of no use. Keep the copy as long as a hold:
   `cp -a DATA DATA-before-release`.
2. Send the same release again, with these numbers in `two_stories`. If they have changed since, it is refused again.
3. Send `PUT /v1/people/ID` for everybody in your own system. `"ask_again":true` in the answer says that the
   server still knew a no of theirs. It counts again until they agree anew. Whoever sent STOP gets no messages
   until START comes from their number. A STOP or a NO that comes from their number before this request is kept for them, also
   if somebody else has that number on file. Each line whose name got `ask-again` gets it with this request, unless you
   named somebody else for it since. Until then a no that is said on that line for all calls reaches only that call, and
   its answer says so. The no of before counts from when it was said, for `/agreed` too. If the server does not know when,
   as for a no that 0.4 filed, it counts from this request: remove by hand what was recorded after the person said no. If
   you do not know when that was, remove the recording from its beginning.
4. Look at `GET /v1/holds`. The calls whose data this server has are there with the `reason` `two-stories`. They do not
   age, and nobody in them can be erased until you end that hold: `POST /v1/sessions/ID/hold/end` with `by` and
   `"reason":"two-stories"`. The call stays in doubt. A dispute about somebody who went off file that was closed since
   the backup with `other-person` can be open again: close it again.

Until step 3 is done, whoever names one of these persons gets 409 `ask-again` for a line, or `"ask_again":true` for a new
call, and the call is in doubt. A STOP or a NO is also kept for whoever is put on file with the number next. From a number that
nobody has it gets the `result` `kept`. With `record_days` it waits for a year and these days, counted from the next act
after the release, no longer. Otherwise a STOP gets
`not-on-file` and a NO `nothing-asked`: it holds for nobody. While the server is closed, a no from a
line that the switchboard named for a member of staff counts for this person in all calls, also without a login. **Never give an id to a second person:** what waits for the first
one would be said for the other. `in_doubt` in the answer names the calls that this release puts in doubt.
Those that the stop log puts in doubt again are in `GET /v1/holds`, as long as they are on hold. If
`blank` has numbers, look for these acts in an older copy of the stop log. Make a new backup after the release: with an older one
more people can have to be asked again.

### Before an update to 0.4

Stop the server, and copy the directory of `--data` and that of `--stop-log` in one go, each to its own
place. `consent-server verify --stop-log` of 0.4 can check both before the update. The first start changes the
format of the database, whole or not at all, and says in the stop log that 0.4 was here.

From 0.4 on a no for all calls stays, whatever `record_days` says. If you know of anybody who said one longer ago than a
year and these days, ask them again.

If the server is closed, open it with 0.3 first. If 0.3 deleted or erased something while it was closed, and the
stop log has more than the database, 0.4 opens it only with `restored`. What was erased stays so.
Keep a copy of the old `stops.log` before that: a hold or an open dispute about something that is gone is not
taken over. The answer names it in `left_out`, with the call, why and since when, and a dispute with its name.

**0.3 starts with neither of the two.** So the way back is the backup of both, together. What was taken
back after the update is in none of them, and 0.3 cannot tell: send those stops again, from your own records,
before you let anybody ask.

### Before an update to 0.4.1

The format of the database stays the same. What changes is what a yes on file is good for: the
[last one says for how much](#for-how-much). No command lists the calls that this concerns, so go through
these steps before the first start of 0.4.1:

1. **Back up.** Stop the server, and copy the directory of `--data` and that of `--stop-log` in one go. Start it
   again for the next steps.
2. **Look who can be concerned,** in your own records of what people were asked: whoever said "a summary only", or
   a yes for fewer days or without `days`, and has another yes for more. From 0.4.1 on the one for less counts.
3. **Recordings that must stay:** put a hold on each of these calls while the old version still runs. A recorder can
   remove what `/agreed` no longer names, and a hold stops that. It is no yes, and it does not end by itself:

   ```sh
   curl --cacert ca.pem -H "Authorization: Bearer $(cat staff.token)" -H "Content-Type: application/json" \
     -d '{"by": "A. Clerk", "reason": "legal-hold"}' https://localhost:8443/v1/sessions/ID/hold
   ```

4. **If you need more than a summary, or for longer:** ask these people again, after the update. A new yes counts at
   once, and an earlier recording gets no yes by it for the time before.

### Before an update to 0.5

[The page about it](https://consent-server.com/docs/update-0-5/) has each step with its command. Stop the server, and copy the directory of `--data`, that of
`--stop-log` and the file of `--tokens` in one go, as [before 0.4](#before-an-update-to-04). `consent-server verify --stop-log` of 0.5 can check both before the update. If the server is closed, open it with the version
that you have first. The first start changes the format of the database, whole or not at all, and says in the stop log that 0.5
was here.

**A transcript needs a yes to the recording too** from this version on, in each call that begins after the update. Look at
your texts before it: each one that asks for `transcribe` has to ask for `record`. A call from before the update keeps the rule of
then for each yes of then, and its answer has `"old_rule": true`. So no transcript that you have loses its yes. `verify`, and the
first start, say how many people agreed to a transcript of all their calls and not to the recording. Ask them for both in their
next call.

**No earlier version goes on with the two.** It does not open the database. With a backup of the database from before the
update and the stop log of now, 0.4 starts and answers no to everything. Nor does it start with a token that 0.5 made with
`--recorder`. So the way back is the backup of all three, together, and what was taken back since then has to be sent again from your own records.

**A call that an earlier version deleted waits for staff after the update,** in `unconfirmed` of `GET /v1/holds`. Nothing says who recorded it, so no recorder hears of it. Look
once for the files, and confirm each call with `POST /v1/recordings/ID/looked-at`. The first start says how many there are.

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
