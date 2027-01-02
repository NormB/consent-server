+++
title = "All requests"
description = "Every request that the server takes: who may send it, what goes in, an example, and what comes back."
weight = 41

[extra]
group = "reference"
+++

This page is for looking things up when you write a program. If you want to learn how a call works, begin with
[ask people, and report the answer](@/docs/asking.md) and [what a recorder does](@/docs/recorder.md).

## How a request looks

- **HTTPS, and JSON in both directions.** The token goes into the header `Authorization: Bearer cst_...`.
- **A body has at most 64 KiB.** A name that is not known is refused, so a typing mistake does not go unseen.
- **Times are in UTC,** such as `2027-01-31T14:02:31Z`. A day is `2027-01-31`.
- **A number begins with `+` and the code of the country,** such as `+12025550123`.
- **A line is counted from 0.** Its number never changes in a call.
- **200 means that the server has answered, and not that the answer is yes.** For "may I?" look at `allow`.
- **An error has a status from 400 on,** and a fixed word in `code`: [all error codes](@/docs/codes.md).

Many answers have one of these members:

| Member | What it says |
|---|---|
| `second_copy` | `true`: this is in the [stop log](@/docs/glossary.md#stop-log) too. `false`: it counts, but somebody has to look at the server |
| `position` | How far the server is. `epoch` changes after a restore: then drop every yes that you have |
| `held` | `true`: this call is [on hold](@/docs/stop.md#hold). Delete nothing of it |
| `already` | `true`: this was said before, and nothing was changed |

## The list

| Request | Right | What it does |
|---|---|---|
| [`POST /v1/sessions`](#new-session) | evidence | A call begins |
| [`POST /v1/sessions/ID/parties`](#join) | evidence | Somebody joins |
| [`POST /v1/sessions/ID/parties/LINE`](#change-party) | evidence | You learn who is on a line |
| [`POST /v1/sessions/ID/parties/LINE/left`](#leave) | evidence | Somebody leaves |
| [`POST /v1/sessions/ID/evidence`](#answer) | evidence | Somebody said yes or no |
| [`POST /v1/sessions/ID/signed-number`](#signed-number) | evidence | The telephone company signed the calling number |
| [`POST /v1/sessions/ID/confirmations`](#confirm) | evidence | Ask the known person with a message |
| [`GET /v1/sessions/ID/confirmations/ID`](#confirmation) | evidence | Have they confirmed? |
| [`POST /v1/sessions/ID/end`](#end-session) | evidence | The call is over |
| [`POST /v1/replies`](#reply) | reply | What somebody answered to a message |
| [`POST /v1/decisions`](#ask) | ask | **May I?** |
| [`POST /v1/decisions/ID/renew`](#renew) | ask | May I still? |
| [`POST /v1/decisions/ID/end`](#end-decision) | ask | I have stopped |
| [`POST /v1/sessions/ID/agreed`](#agreed) | record | Which part of the call may I keep? |
| [`GET /v1/recordings?recorder=NAME`](#recordings) | record | Which calls are mine to record? |
| [`GET /v1/recordings/changes?recorder=NAME`](#changes) | record | What changed for my files? |
| [`POST /v1/recordings/ID/done`](#recording-done) | record | The files of this call are gone |
| [`POST /v1/withdrawals`](#withdraw) | stop | Stop a use, or delete a call |
| [`POST /v1/disputes`](#dispute) | stop | "That was not me" |
| [`POST /v1/objections`](#object) | stop | Somebody objects to call data that you keep without a yes |
| [`GET /v1/holds`](#holds) | audit | What waits for your staff |
| [`GET /v1/disputes/ID`](#dispute-details) | audit | One dispute, and who was told yes |
| [`GET /v1/objections/ID`](#objection) | audit | One objection |
| [`POST /v1/receipts`](#receipts) | audit | Was there a yes, after a deletion? |
| [`GET /v1/journal?from=N`](#journal) | audit | What the server did, entry by entry |
| [`GET /v1/records/ID/decisions`](#relied-on) | audit | Who was told yes because of one answer |
| [`POST /v1/sessions/ID/hold`](#hold) | resolve | Delete nothing of this call yet |
| [`POST /v1/sessions/ID/hold/end`](#end-hold) | resolve | It may be deleted again |
| [`POST /v1/sessions/ID/delete`](#delete-call) | resolve | Delete a call without its ten digits |
| [`POST /v1/recordings/ID/looked-at`](#recording-looked-at) | resolve | Your staff has looked for the files of this call |
| [`POST /v1/disputes/ID/close`](#close-dispute) | resolve | Your staff has decided |
| [`POST /v1/objections/ID/overrule`](#overrule) | resolve | Keep the call data all the same |
| [`POST /v1/release`](#release) | resolve | Open a server that is closed |
| [`PUT /v1/people/ID`](#put-person) | contacts | Put a person on file |
| [`DELETE /v1/people/ID`](#erase) | contacts | Erase a person |
| [`GET /ready`](#ready) | none | Can an answer be yes? For a monitor |
| [`GET /health`](#health) | none | Does the server take requests? For a load balancer |
| [`GET /v1/keys`](#keys) | none | The public key of the server |

[Tokens and rights](@/docs/tokens.md) says which program needs which right.

## Try them

The examples use the trial of [get started](@/docs/getting-started.md), and the tokens and the script `as` from
[three more tokens](@/docs/stop.md#tokens). Do that part first. One more token is for the program that receives
messages:

```sh
umask 077
consent-server token create --tokens tokens.toml --name messages --right reply > messages.token
kill -HUP "$(cat server.pid)"
sleep 1
```

`./as phone POST ...` sends a request with the token `phone.token`. The same with curl needs one that knows ML-KEM, from
[a new OpenSSL](@/docs/errors.md#old-tls):

<!-- docs-test: skip an older curl cannot connect -->
```sh
curl --cacert tls/ca.pem -H "Authorization: Bearer $(cat phone.token)" \
  -d '{"parties": [{"kind": "human"}]}' https://localhost:8445/v1/sessions
```

For tools, [`contract/openapi.json`](https://github.com/NormB/consent-server/blob/main/contract/openapi.json) has all of
this page as an OpenAPI description, and the tests compare each answer of the server with it.

## A call

### A call begins {#new-session}

```sh
./as phone POST /v1/sessions '{
  "parties": [{"kind": "human", "leg": "caller"}, {"kind": "machine"}],
  "call_ids": ["a84b4c76e66710@pbx.example.com"],
  "recorder": "gate-1"}' > call.json
cat call.json
jq -r .session call.json > call
```

```text
{"began":"<time>","session":"ses_<letters>"}
```

| Member | What it says |
|---|---|
| `parties` | Required, at most 64. Each has `kind`: `human`, `machine` or `unknown`. If wanted `taken_for` (the id of a known person), `number` (the calling number), `leg` (your name for this line), `staff_login` and `child` |
| `call_ids` | The Call-IDs of SIP, at most 16. A gate finds the call by them |
| `recorder` | The name of the gate that records this call |
| `key` | A random word of 22 to 64 characters from `A-Z a-z 0-9 - _`, new for each call. It needs a Call-ID beside it |

**If the answer gets lost, send the same report again, with the same `key`.** Within a minute you get the same session, with `"already":true`. Without
a key the second report is a second call with the same Call-ID, and then nobody records either.

- **Make the key at random in your own system,** never from the Call-ID or anything else that comes from outside: who calls would choose it.
- **The key is used** as soon as any other request names the call, also a refused one, after a minute, and after a restore. The answer is
  [`key-used`](@/docs/codes.md#key-used). With a new key you get a new session, and nobody records this call as long as the first session goes on.
- After a restore that lost the session, the same report begins a new one. A no that was said only in the lost one is not on it: send it again.

`staff_login: true` says that this member of your staff is logged in at this telephone. `child: true` says that a child is on the
line: then every answer about this call is no.

### Somebody joins {#join}

```sh
./as phone POST "/v1/sessions/$(cat call)/parties" '{"kind": "unknown", "leg": "transfer"}'
```

```text
{"party":2,"second_copy":true}
```

The same members as in `parties`, and `since`, if the report comes late. The same `leg` a second time adds nobody.

### You learn who is on a line {#change-party}

```sh
./as phone POST "/v1/sessions/$(cat call)/parties/2" '{"kind": "human"}'
```

```text
{"party":2,"second_copy":true}
```

`kind`, `taken_for`, `staff_login` and `child`. What was said once cannot be changed.

### Somebody leaves {#leave}

```sh
./as phone POST "/v1/sessions/$(cat call)/parties/2/left"
```

```text
{"party":2,"second_copy":true}
```

If the report comes late, say when they left: `{"at": "2027-01-31T14:02:31Z"}`.

### Somebody said yes or no {#answer}

```sh
./as phone POST "/v1/sessions/$(cat call)/evidence" '{
  "party": 0, "answers": {"record": true}, "by": "key-press",
  "at": "'"$(date -u +%Y-%m-%dT%H:%M:%SZ)"'",
  "prompt": {"id": "record-en", "version": 1, "language": "en"}}' > answer.json
jq -c . answer.json
```

```text
{"records":[{"handle":"rec_<letters>","purpose":"record"}],"reference":"<digits>","second_copy":true}
```

| Member | What it says |
|---|---|
| `party`, `answers` | Required. For each purpose `true` or `false` |
| `by` | `key-press`, `speech` or `staff-login` |
| `at`, `prompt` | Required for a yes. When it was said, at most 10 seconds ago, and which text was played |
| `recipient` | With whom, for sharing |
| `detail` | `full`, or `summary` if a summary was agreed to |
| `scope` | `this` for this call, which is the default, or `all` for all calls of this person |
| `days` | How long the yes lasts, 1 to 365 |

**A no counts even if something else in the report is wrong.** If the request is refused, look at `records`: what stands there was filed.

### The telephone company signed the number {#signed-number}

`party`, `identity` (the `Identity` headers as they came), `from`, `to`, `request` and `at`. It needs a server with the option
`--stir-trust`. The trial has none:

<!-- docs-test: stderr; exit 1 -->
```sh
./as phone POST "/v1/sessions/$(cat call)/signed-number" '{
  "party": 0, "identity": [], "from": "+12025550123", "to": "+12025550100",
  "request": "+12025550100", "at": "'"$(date -u +%Y-%m-%dT%H:%M:%SZ)"'"}'
```

```text
consent-client: 409 no-trust-list: the server was started without --stir-trust
```

[Signed numbers](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#signed-numbers) has the
files that it needs, and an emulation to try it with.

### Ask the known person {#confirm}

`party`, and `items`: up to 8, each with `purpose`, and if wanted `recipient`, `scope` and `detail`. With `"link": true` they
confirm that this call is theirs. With `"channel": "new-call"` you call them yourself. The answer has `code`, `confirmation` and
`ends`.

<!-- docs-test: stderr; exit 1 -->
```sh
./as phone POST "/v1/sessions/$(cat call)/confirmations" \
  '{"party": 0, "items": [{"purpose": "record"}]}'
```

```text
consent-client: 409 no-operator: the file of rules has no operator, and a message has to say who asks
```

[A person confirms by their own telephone](@/docs/confirm.md) has the whole way.

### Have they confirmed? {#confirmation}

<!-- docs-test: stderr; exit 1 -->
```sh
./as phone GET "/v1/sessions/$(cat call)/confirmations/con_unknown"
```

```text
consent-client: 404 unknown-confirmation: there is no such confirmation
```

With a good name the answer is `{"confirmed":true}` or `{"confirmed":false}`.

### What somebody answered to a message {#reply}

```sh
./as messages POST /v1/replies \
  '{"channel": "text-message", "from": "+12025550123", "text": "NO"}'
```

```text
{"result":"nothing-asked"}
```

`channel` is `text-message`, `app` or `new-call`. `result` is `confirmed`, `not-confirmed`, `disputed`, `stopped` or, as here,
`nothing-asked`. After a STOP from a number that nobody has it is `not-on-file`, and after some [restores](@/docs/two-stories.md) `kept`.

## May I?

### Ask {#ask}

```sh
./as recorder POST /v1/decisions '{
  "purpose": "record", "session": "'"$(cat call)"'", "used_by": "recorder-1"}' > decision.json
jq . decision.json
jq -r .decision decision.json > decision
```

```text
{
  "agreed_since": "<time>",
  "allow": true,
  "basis": [
    {
      "level": 0,
      "method": "claim",
      "party": 0,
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

`purpose`, `session` and `used_by` are required. `recipient` and `detail` are for sharing. A no has `allow: false` and
[`reasons`](@/docs/errors.md#reasons), with the same status 200.

### Ask again {#renew}

```sh
./as recorder POST "/v1/decisions/$(cat decision)/renew" | jq -c '{allow, max_age_s}'
```

```text
{"allow":true,"max_age_s":60}
```

### I have stopped {#end-decision}

```sh
./as recorder POST "/v1/decisions/$(cat decision)/end"
```

```text
{}
```

### Which part may I keep? {#agreed}

```sh
./as recorder POST "/v1/sessions/$(cat call)/agreed" '{"purpose": "record"}' \
  | jq -c '{state, intervals}'
```

```text
{"state":"ok","intervals":[{"from":"<time>","until":null}]}
```

`state` is `ok`, `deleted`, `disputed` or `not-ready`: [what to do](@/docs/recorder.md#keep).
`server` is the name from `--name`. `erased` has the lines of people who were [erased](@/docs/files.md#erased), and
`recording_removed` says that the recorder has deleted its files.
If another call that began within a day of this one had the same Call-ID, the time in which both ran is in no interval. A yes for less, such as one for
a summary only, ends the yes for more at the time at which it was said, also if one was for this call and the other one for all calls.

### Which calls are mine? {#recordings}

```sh
./as recorder GET '/v1/recordings?recorder=gate-1' | jq -c '.recordings[0]'
```

```text
{"call_ids":["a84b4c76e66710@pbx.example.com"],"changed":<number>,"deleted":false,"session":"ses_<letters>"}
```

The calls with this name in `recorder` that are not over, of the last day. The [gate for rtpengine](@/docs/connect.md#rtpengine) asks this.

### What changed for my files? {#changes}

[`consent-client watch`](@/docs/files.md) does this for you. In a program of your own ask again and again, each time with
`next` of the last answer as `after`:

```text
GET /v1/recordings/changes?recorder=relay-1&after=PLACE
{"changes":[{"place":"<place>","session":"ses_<letters>","state":"deleted"}],"more":false,"next":"<place>",
 "position":{"epoch":"<letters>","seq":<number>},"server":"main"}
```

- `state` is `deleted`, `held`, `erased` or `check`: [what each means](@/docs/files.md#in-short). Do nothing for a word that you do not know.
- With `more` there are further entries. Ask again at once.
- **Before you delete, ask [`/agreed`](#agreed).** Go on only if `state` is `deleted`, `held` is not there, `server` is the name that you
  expect, the epoch in `position` is that of the list, and its `seq` is not below one that you have seen.
- `"again": true` says that the database was restored. The list begins from its start, and what you still had to do counts no more.
  [First somebody has to look](@/docs/files.md#restored).
- A call can come more than once.

### The files are gone {#recording-done}

```text
POST /v1/recordings/ID/done {"what": "deleted", "place": "<place>"}
{"done":true,"second_copy":true}
```

`what` is `deleted` or `erased`, and `place` is that of the entry. The answer is `409 changed` if something else came since: read the list again.
The token has to be [for this recorder](@/docs/files.md#set-it-up).

## The call is over {#end-session}

```sh
./as phone POST "/v1/sessions/$(cat call)/end"
```

```text
{}
```

## Stop, and what your staff does

### Stop a use, or delete a call {#withdraw}

```sh
./as website POST /v1/withdrawals '{
  "reference": "'"$(jq -r .reference answer.json)"'",
  "call_date": "'"$(date -u +%F)"'", "client": "visitor-1"}'
```

```text
{"done":true,"reached":"conversation","second_copy":true}
```

Either `reference` and `call_date`, or `session` and `party`. With a reference also `delete` and `client`. `purpose` stops one use
only, and `recipient` one recipient. [Stop, delete, hold](@/docs/stop.md).

**If the answer is 400, the stop counts all the same,** if the server could find the call. `reached` says for what.

### "That was not me" {#dispute}

```sh
./as website POST /v1/disputes \
  '{"session": "'"$(cat call)"'", "party": 0}' > dispute.json
cat dispute.json
jq -r .dispute dispute.json > dispute
```

```text
{"dispute":"dis_<letters>","second_copy":true}
```

`about` can name another call than the one in which it is said. [Disputes](@/docs/disputes.md).

### What waits for your staff {#holds}

```sh
./as staff GET /v1/holds | jq -c '.count, .holds[0]'
```

```text
1
{"dispute":"dis_<letters>","kind":"dispute","session":"ses_<letters>","since":"<time>"}
```

`count` is the number of all. `holds` has at most 1000, the oldest first. A hold has the `reason`, and who set it: `by` and
`note`. They are `null` if a restore lost them, or if [a release](@/docs/two-stories.md) set the hold.

`unconfirmed` are the deletions and erasures that no hold keeps, and of which [nobody has said](@/docs/files.md#what-nobody-has-confirmed) that the files were looked at: the `count`, and at most 1000 in
`recordings`.

### One dispute {#dispute-details}

```sh
./as staff GET "/v1/disputes/$(cat dispute)" | jq -c 'keys'
```

```text
["by","calls","closed","decisions","dispute","opened","outcome","person","reason","records"]
```

`by`, `reason` and `outcome` say who closed it and how. They are `null` while it is open, or if a restore lost them.

### Your staff has decided {#close-dispute}

```sh
./as staff POST "/v1/disputes/$(cat dispute)/close" \
  '{"by": "Ann", "reason": "called back", "outcome": "same-person"}'
```

```text
{"second_copy":true}
```

`outcome` is `same-person` or `other-person`. With the second one also `calls`, and if needed `lines`.

### Put a call on hold {#hold}

```sh
./as staff POST "/v1/sessions/$(cat call)/hold" '{"by": "Ann", "reason": "legal-hold"}'
```

```text
{"held":true,"second_copy":true}
```

`reason` is `legal-hold`, `billing` or `dispute`. If wanted a `note`, without the name of a person.

### End the hold {#end-hold}

```sh
./as staff POST "/v1/sessions/$(cat call)/hold/end" '{"by": "Ann", "note": "case closed"}'
```

```text
{"held":false,"second_copy":true}
```

A hold that a release made has the reason `two-stories` or `can-be-lost`. It ends only if you say this reason, as in
`"reason": "two-stories"`: [why](@/docs/two-stories.md).

### Delete a call without its ten digits {#delete-call}

For a letter without the reference, or for a call whose reference a restore has lost. First make sure that whoever asks was in this call.

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}]}' | jq -r .session > other
./as staff POST "/v1/sessions/$(cat other)/delete" '{"by": "Ann", "reason": "asked by letter"}'
```

```text
{"own_data":{"state":"later","why":"not-over"},"second_copy":true}
```

From now on every answer about the call is no. `own_data` says [the same as for a deletion with the digits](@/docs/stop.md#delete-the-call): this
call is not over, so its data goes later.

### Your staff has looked for the files {#recording-looked-at}

For a call whose recorder does not say it itself, or whose report named none. [What waits](#holds) has the `place`:

```text
POST /v1/recordings/ID/looked-at {"what": "deleted", "place": "<place>", "by": "Ann"}
{"done":true,"second_copy":true}
```

`what` is the `state` of the entry: `deleted` or `erased`.

### Open a server that is closed {#release}

<!-- docs-test: stderr; exit 1 -->
```sh
./as staff POST /v1/release '{"by": "Ann", "reason": "the disk is back"}'
```

```text
consent-client: 409 not-closed: the server is not closed
```

`by` and `reason`. If the stop log is not good, `database` too. If a stop cannot be read any more, its number in `give_up`. After a
`409 two-stories`, its [numbers](@/docs/two-stories.md) in `two_stories`.
[Backup and restore](@/docs/restore.md) says which word to take.

## Objections

You can keep some [data of a call without a yes](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#call-data-without-a-yes),
for example for an invoice. If your reason is an interest of your own, somebody can object to it.

### Somebody objects {#object}

```sh
./as website POST /v1/objections \
  '{"session": "'"$(cat call)"'", "party": 0}' > objection.json
cat objection.json
jq -r .objection objection.json > objection
```

```text
{"done":true,"objection":"obj_<letters>","other_basis":[],"reached":"conversation","second_copy":true}
```

The same members as for a stop, without `delete`. `other_basis` is what you may keep all the same. The trial has no such rule, so
the list is empty.

### One objection {#objection}

```sh
./as staff GET "/v1/objections/$(cat objection)" | jq -c '{party, overruled}'
```

```text
{"party":0,"overruled":null}
```

### Keep the data all the same {#overrule}

```sh
./as staff POST "/v1/objections/$(cat objection)/overrule" \
  '{"by": "Ann", "reason": "legal-claims"}'
```

```text
{"objection":"obj_<letters>","overruled":"legal-claims"}
```

`reason` is `legal-claims` or `compelling-grounds`.

## People

### Put a person on file {#put-person}

```sh
./as customers PUT /v1/people/cust-30 \
  '{"contacts": [{"kind": "personal-mobile", "value": "+12025550130"}]}'
```

```text
{"second_copy":true}
```

| Member | What it says |
|---|---|
| `contacts` | **All** contacts of this person, at most 16. One that is missing here ends. Each has `kind` and `value`, and if wanted `confirmed`: when you last checked that it is theirs |
| `kind` | `personal-mobile` or `app`, which are for one person. `landline`, `household` and `business` confirm nothing |
| `staff` | `true` for somebody who works for you |

The id in the address has 1 to 64 letters, digits, `_`, `.` and `-`. It should say nothing about the person. Never give it to somebody else later.

**A STOP holds for the number,** whoever has it now or later. `"stopped":[0]` in the answer says at which place in `contacts` such a
number is. No message goes there and it confirms nothing, until START comes from it. You cannot end a STOP yourself. It also ends when
the last person who had the number is erased.

`"ask_again":true` in the answer comes only after some [restores](@/docs/two-stories.md): ask this person again.

### Erase a person {#erase}

```sh
./as customers DELETE /v1/people/cust-30
```

```text
{"calls":[],"count":0,"second_copy":true}
```

`calls` are the first 1000 calls of this person, each with `session`, `recorder` and `used_by`: who was told yes. [This does not delete their calls](@/docs/erase.md).

## Look back

### Was there a yes, after a deletion? {#receipts}

```sh
./as staff POST /v1/receipts '{
  "reference": "'"$(jq -r .reference answer.json)"'",
  "call_date": "'"$(date -u +%F)"'"}' | jq -c .
```

```text
{"more":false,"receipts":[]}
```

`call_date`, and either `reference` or `number`. The list is empty here, because this call was not deleted. A receipt has the text, its
version, the day and a signature, and no name.

### The journal {#journal}

```sh
./as staff GET '/v1/journal?from=1' | jq -c '.entries[0] | keys'
```

```text
["chain","code","salt","seq","signed","text"]
```

At most 1000 entries from this number on. They name nobody. [`verify`](@/docs/commands.md#verify) checks them.

### Who was told yes because of one answer {#relied-on}

```sh
./as staff GET "/v1/records/$(jq -r '.records[0].handle' answer.json)/decisions" \
  | jq -c '.decisions[] | {purpose, used_by}'
```

```text
{"purpose":"record","used_by":"recorder: recorder-1"}
```

`used_by` begins with the name of the token.

## The server itself

### Can an answer be yes? {#ready}

```sh
consent-client ready --url https://localhost:8445 --ca tls/ca.pem
```

```text
{"ready":true}
```

The status is 200, or 503 with the code `not-ready` while every answer is no. `reason` is then `closed`, `clock-behind`, `clock-ahead`
or `storage-failed`: [what to do](@/docs/monitoring.md#ready). This request needs no token.

### Does it take requests? {#health}

```sh
./as phone GET /health
```

```text
{"ready":true}
```

The status is 200 as long as the server takes requests, also while `ready` is `false`: a no and a stop count then too. So this is the
address for a load balancer. It needs no token, but `request` of `consent-client` wants one in any case.

### The public key {#keys}

```sh
./as phone GET /v1/keys | jq -c '.keys[0] | keys'
```

```text
["alg","kid","kty","pub"]
```

With it you can check the signature of a record. Keep a copy in another place.

## Next

- [All error codes](@/docs/codes.md): what to do for each.
- [Commands and options](@/docs/commands.md): `consent-client` sends any of these requests.
- [Specification](@/docs/spec.md): the exact rules behind them.
