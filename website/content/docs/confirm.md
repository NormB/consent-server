+++
title = "A person confirms by their own telephone"
description = "Somebody says a name on the line. Ask the real person with a message, before you share anything of theirs."
weight = 18

[extra]
group = "guides"
+++

Somebody calls and says: "I am John. Yes, share my recording with Acme." Anybody can say that. So the server sends a message to
the mobile number that you had on file for John **before** the call. Whoever answers has to have his telephone.
[John and Jane](@/docs/john-and-jane.md) has the story behind this.

You need this for uses [about a person](@/docs/rules.md#share-with-another-company), such as sharing. For recording a call you do not.

## In short

1. Your telephone system says for whom it takes the caller, and asks for a **confirmation**.
2. The server picks a contact of that person, and gives **your message program** a text with a word of four letters or digits.
3. The telephone system gets **six digits**, and speaks them in the call.
4. The person sends back the word and the digits. **Both are needed:** the word shows that they have the telephone, and the digits show
   that they are in this call.
5. Your program that receives messages hands the answer to the server.

**A new number counts only after 7 days.** Otherwise somebody could change the number today and confirm with it tomorrow. So put your
customers on file a week before you begin. For the same reason you can try only the first part of this page at once, and the
second part in a week.

## Part 1: today

The commands use the trial of [get started](@/docs/getting-started.md), in the folder `consent-try`. The server needs two things more: a
rule for sharing, and a program that sends messages.

This stand-in sends nothing. It writes each message into a file, so that you can read it:

```sh
cat > send-message <<'END'
#!/bin/sh
# send-message: takes the place of a real program. It writes the message into a file
cat >> messages.txt
echo >> messages.txt
END
chmod +x send-message
cat > rules.toml <<'END'
version = 10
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
```

[Rules](@/docs/rules.md) explains this file. Two more programs need a [token](@/docs/tokens.md). `crm` puts people on file, and
`messages` hands on what they answer:

```sh
umask 077
consent-server token create --tokens tokens.toml --name crm --right contacts > crm.token
consent-server token create --tokens tokens.toml --name messages --right reply > messages.token
```

Now start the server again, with `--message-command`. These lines end the trial's server, which is harmless, and start one in the
background:

```sh
kill "$(cat server.pid)"
while kill -0 "$(cat server.pid)" 2> /dev/null; do sleep 0.2; done
: > server.log   # the "ready" of the last start must not count
consent-server serve --data data --stop-log stop-log \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --message-command ./send-message \
  --allow-stop-log-on-same-volume > server.log 2>&1 < /dev/null &
echo $! > server.pid
until grep -q '^consent-server: ready$' server.log; do sleep 0.5; done
```

One small script sends a request with any of the tokens. Then put a customer on file, with a number that is theirs alone:

```sh
cat > as <<'END'
#!/bin/sh
# as NAME METHOD ADDRESS [JSON]: sends a request with the token of NAME
name=$1
shift
exec consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file "$name.token" "$@"
END
chmod +x as
./as crm PUT /v1/people/cust-20 \
  '{"contacts": [{"kind": "personal-mobile", "value": "+12025550120"}]}'
```

```text
{"second_copy":true}
```

`kind` is `personal-mobile` or `app` if it reaches this person alone. The telephone of a household or an office does not count, and
no number that two people have on file.

Now somebody calls and says that they are this customer. They agree to the recording:

```sh
./phone POST /v1/sessions '{"parties": [
  {"kind": "human", "taken_for": "cust-20"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
./press 0 true > answer.json
```

They want to share it with Acme too. So the telephone system asks for a confirmation:

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST "/v1/sessions/$(cat call)/confirmations" '{
  "party": 0, "items": [{"purpose": "share", "recipient": "acme"}]}'
```

```text
consent-client: 409 no-contact: this person has no contact that is their own, known for 7 days before the call, confirmed in the last year, and not stopped
```

**This is right.** The number has been on file for a minute. No message was sent, and nothing can be shared. Your telephone system
does not hear which of the four reasons it is.

## Part 2: after 7 days

Leave the server running for a week, or stop it, and start it again with the lines from above. If it was off for more than 7 days, it
answers `{"ready":false}` at first. Then it wants somebody to confirm that the clock is right. If it
is, a token with the right `resolve` opens it with `POST /v1/release` and
`{"by": "Ann", "reason": "it was off, and the clock is right"}`.

The customer calls again. It has to be a new call, because the 7 days are counted to its beginning:

<!-- docs-test: skip the number has to be on file for 7 days -->
```sh
./phone POST /v1/sessions '{"parties": [
  {"kind": "human", "taken_for": "cust-20"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
./press 0 true > answer.json
./phone POST "/v1/sessions/$(cat call)/confirmations" '{
  "party": 0, "items": [{"purpose": "share", "recipient": "acme"}]}' > confirmation.json
cat confirmation.json
tail -n 1 messages.txt | jq
```

```text
{"code":"<six digits>","confirmation":"con_<letters>","ends":"<time>"}
{
  "channel": "text-message",
  "contact": "+12025550120",
  "text": "Example Bank: somebody on the phone with us wants this, as you: share this recording with Acme Ltd, for this conversation. If this is you, reply <word> and the six digits you hear in the call. If not, reply NO."
}
```

`code` is for the call: your telephone system speaks these six digits. The message has only the word. **Never put the digits into a
message,** because then whoever has the telephone needs no call.

The person sends back the word and the digits. Your program that receives messages hands them on as they came. Here the first line
takes the word out of the message, as the person would read it:

<!-- docs-test: skip the number has to be on file for 7 days -->
```sh
word=$(tail -n 1 messages.txt | jq -r .text | sed 's/.*reply \(....\) and.*/\1/')
./as messages POST /v1/replies '{
  "channel": "text-message", "from": "+12025550120",
  "text": "'"$word $(jq -r .code confirmation.json)"'"}'
```

```text
{"result":"confirmed"}
```

The telephone system can look whether it is done, and the program that shares asks "may I?":

<!-- docs-test: skip the number has to be on file for 7 days -->
```sh
./phone GET "/v1/sessions/$(cat call)/confirmations/$(jq -r .confirmation confirmation.json)"
./as recorder POST /v1/decisions '{
  "purpose": "share", "recipient": "acme",
  "session": "'"$(cat call)"'", "used_by": "sharing"}' | jq -c '{allow, max_age_s}'
```

```text
{"confirmed":true}
{"allow":true,"max_age_s":0}
```

`"max_age_s":0` means: this yes is for one act, and it has to begin within 10 seconds. Ask again before the next one.

### The person answers NO

<!-- docs-test: skip the number has to be on file for 7 days -->
```sh
./as messages POST /v1/replies '{
  "channel": "text-message", "from": "+12025550120", "text": "NO"}'
```

```text
{"disputes":["dis_<letters>"],"result":"disputed"}
```

**A NO opens a [dispute](@/docs/disputes.md).** It says: "that was not me". Every answer about this call is no, also for the recording,
until one of your staff has looked at it. It counts for each question of the last day to this number, so here it also stops what was
confirmed a minute ago.

<!-- docs-test: skip the number has to be on file for 7 days; exit 1 -->
```sh
./may-i | jq -c '{allow, held, reasons}'
```

```text
{"allow":false,"held":true,"reasons":[{"code":"disputed","party":0}]}
```

### What else can come back

| The person | `result` | What happens |
|---|---|---|
| Sends a wrong word or wrong digits | `not-confirmed` | Nothing. After 5 wrong tries this question is over |
| Sends nothing | | The question ends after 10 minutes. The answer to "may I?" stays no |
| Sends STOP | `stopped` | This number gets no more messages and does not count any more, whoever has it |
| Sends START after that | `started` | The number gets messages again. It is no yes to anything |
| Sends START without a STOP before | `not-stopped` | Nothing |
| Sends STOP from a number that nobody has or had | `not-on-file` | Nothing. There is nobody for whom it could count |
| Said no somewhere else after the question was sent | `not-confirmed` | The no counts. Ask again |

One person gets at most 3 messages in an hour. After that the answer is `429 too-many-messages`.

## Your real message program

The server starts it for each message, and gives it one JSON object on standard input: `channel`, `contact` and `text`.

- **It ends with 0** when your message service has taken the message, and with anything else if not. It has 20 seconds. Then the
  telephone system gets `502 message-not-sent`.
- **It should write no number and no text into a log.** The server does not do that either.
- **It runs as the user of the server.** With the unit of [run it as a service](@/docs/service.md#4-the-unit) it can write only into
  the two directories there.
- **The other way needs a second program.** It gets the answers from your message service, looks that they really come from there, and
  sends them to `POST /v1/replies`. It has the token with the right `reply`. That token can have no `evidence`, so that no program can
  ask and answer.

The texts are in English in this version.

## Clean up

```sh
kill "$(cat server.pid)"
```

If you want to do part 2, start the server again with the lines of part 1. If not, go to the directory above with `cd ..`, and remove
the trial with `rm -r consent-try`.

## If it does not work

- `409 no-contact`: the number is too new, or not theirs alone, or STOP came from it, or nobody confirmed it for a year.
- `409 no-messages`: the server was started without `--message-command`.
- `409 no-operator`: `rules.toml` has no `operator`, and a message has to say who asks.
- `409 no-person`: the call has no `taken_for`.
- `502 message-not-sent`: your program did not end with 0. The log has the reason.

## Next

- [John and Jane](@/docs/john-and-jane.md): what this stops, and what it does not.
- ["That was not me"](@/docs/disputes.md): what your staff does after a NO.
