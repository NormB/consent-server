+++
title = "Rules"
description = "Decide what may be asked, who has to agree, and how long it is kept. One step at a time."
weight = 24

[extra]
group = "run"
+++

The file `rules.toml` says for each use of a call what it takes to get a yes. **A use without a rule is always a no.** So you
can begin with one rule, and add the others when you need them.

This page is not legal advice. The server does not know which law holds for you:
[what a yes means](@/docs/what-a-yes-means.md).

## The file of the trial

The commands use the trial of [get started](@/docs/getting-started.md). Leave it running, and type them in the folder
`consent-try`.

```sh
cat rules.toml
```

```text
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
```

| Part | What it says |
|---|---|
| `version` | The number of this file. Raise it with each change |
| `[purpose.record]` | The rule for recording |
| `about = "participant"` | Whoever is on the line has to agree, with or without a name |
| `parties = "all"` | Everybody in the call has to agree |
| `[[prompt]]` | [The text that is played](@/docs/asking.md#2-name-the-text-in-the-rules), and what it asks for |
| `[keep]` | After how many days the server deletes what it has |

## Change a rule {#change}

In some places it is enough that one person in the call agrees. Find out whether that holds for you **and for the people whom
you call**. Then the rule has `parties = "one"`:

```sh
cat > new-rules.toml <<'END'
version = 2

[purpose.record]
about = "participant"
parties = "one"

[[prompt]]
id = "record-en"
version = 1
purposes = ["record"]

[keep]
call_days = 30
record_days = 365
END
consent-server check-rules new-rules.toml
```

```text
rules, version 2
record: about the participant, level 0, one party, ask again within 60 s
text record-en, version 1: record
Call-IDs and codes of numbers end 30 days after the call
all else ends 365 days after the last yes or no of a call has ended
```

`check-rules` changes nothing. It says in words what the file means. Read it, and see if that is what you want. Then take the
file, and tell the server:

```sh
cp new-rules.toml rules.toml
kill -HUP "$(cat server.pid)"
sleep 1
```

As a service, that is `sudo systemctl reload consent-server`. Now take a new call with two people. Only the second one agrees, and
that is enough:

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "human"}]}' > call.json
jq -r .session call.json > call
./press 1 true > answer.json
./may-i | jq -c '{allow, rules}'
```

```text
{"allow":true,"rules":2}
```

`rules` is the version by which the server decided. **A new rule holds for older calls too,** from the next question on. And one
thing stays: a no of anybody in the call is a no.

### If you forget the version

```sh
sed -i 's/parties = "one"/parties = "all"/' rules.toml
kill -HUP "$(cat server.pid)"
sleep 1
grep 'old rules' server.log
```

```text
consent-server: the old rules and tokens stay: the rules were changed, and their version is 2: raise it above 2
```

**The old rules still hold.** So look at the log after each change. With the right number the new ones are taken, and everybody has to
agree again. So one yes is not enough:

<!-- docs-test: exit 1 -->
```sh
sed -i '1s/version = 2/version = 3/' rules.toml
kill -HUP "$(cat server.pid)"
sleep 1
./may-i | jq -c '{allow, rules}'
```

```text
{"allow":false,"rules":3}
```

## Add a transcript

A transcript is made from a recording. It has a rule of its own, `transcribe`, and so have captions, summaries and notes. **This rule
can be stricter than that for the recording, but not weaker:**

<!-- docs-test: stderr; exit 1 -->
```sh
cat > new-rules.toml <<'END'
version = 4

[purpose.record]
about = "participant"
parties = "all"

[purpose.transcribe]
about = "participant"
parties = "one"

[[prompt]]
id = "record-and-transcribe-en"
version = 1
purposes = ["record", "transcribe"]

[keep]
call_days = 30
record_days = 365
END
consent-server check-rules new-rules.toml
```

```text
consent-server: new-rules.toml: transcribe: its rule is weaker than that of record, from which it is made: parties is one, and all for record
```

With `all` it is good:

```sh
sed -i 's/parties = "one"/parties = "all"/' new-rules.toml
consent-server check-rules new-rules.toml | sed -n 1,4p
```

```text
rules, version 4
record: about the participant, level 0, all parties, ask again within 60 s
transcribe: about the participant, level 0, all parties, ask again within 60 s, made from record
text record-and-transcribe-en, version 1: record, transcribe
```

The text has to ask for both. A yes to a text that asks only for the recording is no yes to a transcript. And whoever says no to the
recording also says no to what is made from it.

**Nobody has to agree to the recording for a transcript,** for example for captions that are not stored. A yes to `transcribe` is enough, also
if somebody gives it when their yes to the recording is over.

## Share with another company

This is about a **person**, and not about whoever is on the line: you share what belongs to a customer. So the default is
stricter. It needs a yes that came from the customer's [own telephone](@/docs/confirm.md):

```sh
cat > new-rules.toml <<'END'
version = 4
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
consent-server check-rules new-rules.toml
```

```text
rules, version 4
record: about the participant, level 0, all parties, ask again within 60 s
share: about the person, level 2, all parties, ask before each act, made from record
text record-en, version 1: record
Call-IDs and codes of numbers end 30 days after the call
all else ends 365 days after the last yes or no of a call has ended
```

- **`about = "person"`**: the known customer has to agree. [Level 2](@/docs/glossary.md#level) is the default for that.
- **`from = "record"`**: it is made from the recording. So a no to the recording stops the sharing too.
- **`operator`, `text` and `[recipient.acme]`** are the words of the message that the customer gets: "Example Bank: ... share this
  recording with Acme Ltd".

You can write `level = 0`. Then anybody who says the customer's name can agree for them, and
[John and Jane](@/docs/john-and-jane.md) shows what that means. The server wants `allow_weak = true` beside it, and warns at each start.

## All settings of a rule

| Name | Values | If you leave it out |
|---|---|---|
| `about` | `participant` or `person` | It is required |
| `parties` | `all` or `one` | `all` |
| `level` | 0, 1 or 2: [how surely it was them](@/docs/glossary.md#level) | 0 for a participant, 2 for a person |
| `max_age_s` | For how many seconds a program may use a yes, up to 900 | 60 for a participant. 0 for a person, which means: ask before each act |
| `from` | What it is made from | `record` for `transcribe`, else nothing |
| `refuse_same_number` | `true`: the telephone that is calling cannot confirm | `false` |
| `allow_weak` | `true`: a rule about a person may have level 0 or 1 | `false` |

**A longer `max_age_s` means that a no counts later.** With 900, a recorder can go on for 15 minutes after somebody said no.

## How long it is kept

| Name in `[keep]` | What ends | Without it |
|---|---|---|
| `call_days` | What connects a call with your telephone system, and the codes of the numbers | It stays for ever |
| `record_days` | Everything about the call, so many days after its last yes or no has ended | It stays for ever |

Both are 1 to 3650 days. Take `record_days` as long as you may have to show that somebody agreed. **It is about this server only.** Your
recordings are somewhere else, and need a rule of their own.

- **When the days of a call are over, it is gone at once.** Each question about it gets `404 unknown-session`, and that is no yes. The data
  themselves go once a day.
- **A call on hold or in an open dispute stays,** with its answers, until your staff have ended that.
- **A no for all calls does not end.** It must not be forgotten. What stays of it is the use, the day and the id of the person. It ends when
  they say yes later on a line that is surely theirs, or when you [erase them](@/docs/erase.md).

## Warnings of `check-rules`

The server writes them at each start too. None of them stops it:

| Warning | What it means | What to do |
|---|---|---|
| `the rules have no call_days in [keep]`, `no record_days` | What the server has stays for ever | Write a number |
| `the rules name no [[prompt]]` | A yes counts for whatever your telephone system sends | List your texts |
| `its rule has no from = "record"` | A no to the recording does not stop this use | Add `from`, if it is made from the recording |
| `whoever says a person's name can agree for them` | `share` or another use about a person has level 0 | Take level 2, or be sure that you want this |

## Back to the good state

```sh
cat > rules.toml <<'END'
version = 5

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
kill -HUP "$(cat server.pid)"
```

These are the rules of the trial, with a higher number.

## If it does not work

- [`unknown field`, `missing field`](@/docs/errors.md#rules): a word is written wrong, or is missing.
- [`the rules were changed, and their version is 1`](@/docs/errors.md#rules-version): raise `version`.
- [`purpose-not-configured`](@/docs/errors.md#reasons): there is no rule for this use.
- [`409 not-in-text`](@/docs/errors.md#not-in-text): the text that was played does not ask for this.

## Next

- [Ask people, and report the answer](@/docs/asking.md): a good text for each rule.
- [A person confirms by their own telephone](@/docs/confirm.md): how the yes for sharing comes in.
- [Call data without a yes](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#call-data-without-a-yes):
  for an invoice you need the numbers of a call, whatever the caller said.
