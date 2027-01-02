+++
title = "\"That was not me\""
description = "Somebody says that another person gave the yes in their name. What stops, what your staff looks at, and how to close it."
weight = 16

[extra]
group = "guides"
+++

This page is for the people who decide when a customer says: "I never agreed to that. It was somebody else." The server
calls this a **dispute**. It stops all use, and shows you what happened. **It cannot find out who spoke. You have to.**

## In short

1. Somebody reports it. Every answer about that person or line is no, and nothing is deleted.
2. One of your staff looks at the list: which calls, and which programs were told yes.
3. They find out who it was, for example by calling back the number that you had on file before.
4. They close the dispute with one of two words: `same-person` or `other-person`.

**A dispute never ends by itself.** Until somebody closes it, the calls stay stopped.

## A call in somebody's name

The commands use the trial of [get started](@/docs/getting-started.md) and the tokens and the script `as` from
[three more tokens](@/docs/stop.md#tokens). Do that part first.

A caller says that they are your customer. You have this customer on file as `cust-17`. The telephone system reports
that name in `taken_for`. That means "we take them for", and nothing was checked:

```sh
./as customers PUT /v1/people/cust-17 \
  '{"contacts": [{"kind": "personal-mobile", "value": "+12025550123"}]}'
./phone POST /v1/sessions '{"parties": [
  {"kind": "human", "taken_for": "cust-17"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
./press 0 true > answer.json
./may-i | jq -c '{allow, held}'
```

```text
{"second_copy":true}
{"allow":true,"held":null}
```

**Take a name for `cust-17` that says nothing,** such as a customer number. No name, no number, no mail address.

## Report it

The real customer hears of the recording and says that they did not call. Your web page or your staff sends which call
and which line:

```sh
./as website POST /v1/disputes \
  '{"session": "'"$(cat call)"'", "party": 0}' > dispute.json
jq -r .dispute dispute.json > dispute
cat dispute.json
```

```text
{"dispute":"dis_<letters>","second_copy":true}
```

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, held, reasons}'
```

```text
{"allow":false,"held":true,"reasons":[{"code":"disputed","party":0}]}
```

`held` tells the recorder to delete nothing, because the recording can show who it was. **This stops every call in the
name of `cust-17`,** and not only this one: if somebody used the name once, they can have done it before. If the
call has no `taken_for`, only this call stops. After a restore, a dispute about one call can reach more: [why](@/docs/restore.md#dispute-after-restore).

## Look at it

```sh
./as staff GET "/v1/disputes/$(cat dispute)" | jq
```

```text
{
  "by": null,
  "calls": [
    {
      "began": "<time>",
      "session": "ses_<letters>"
    }
  ],
  "closed": null,
  "decisions": [
    {
      "decision": "dec_<letters>",
      "doubtful": true,
      "ended": null,
      "purpose": "record",
      "recipient": null,
      "session": "ses_<letters>",
      "time": "<time>",
      "used_by": "recorder: consent-client"
    }
  ],
  "dispute": "dis_<letters>",
  "opened": "<time>",
  "outcome": null,
  "person": "cust-17",
  "reason": null,
  "records": [
    "rec_<letters>"
  ]
}
```

- `calls`: every call in this name. Each one can have been somebody else.
- `decisions`: **who was told yes because of it.** `used_by` is the program. If one of them is a partner who got the
  recording, you have to tell them.
- `records`: the answers that are in doubt.
- `by`, `reason` and `outcome`: who closed it, why and how. They are `null` until then.

All open disputes are in the list that somebody should [look at each day](@/docs/stop.md#hold):

```sh
./as staff GET /v1/holds | jq -c '.holds[] | {kind, session}'
```

```text
{"kind":"dispute","session":null}
```

`"session":null` means: it is about all calls of this person.

## Close it

### It was the customer after all

They remember the call now, or you have heard the recording together:

```sh
./as staff POST "/v1/disputes/$(cat dispute)/close" \
  '{"by": "Ann", "reason": "called back, they remember it", "outcome": "same-person"}'
./may-i | jq -c '{allow, held}'
```

```text
{"second_copy":true}
{"allow":true,"held":null}
```

All is as it was before. `by` and `reason` are for you, so that you can show later who decided and why.
They stay after an [erasure](@/docs/erase.md#what-is-left), so write no name of the customer into `reason`.

### It was somebody else

The customer reports it again, and this time you find out that it was their neighbour. Say in which `calls`:

```sh
./as website POST /v1/disputes \
  '{"session": "'"$(cat call)"'", "party": 0}' | jq -r .dispute > dispute
./as staff POST "/v1/disputes/$(cat dispute)/close" '{
  "by": "Ann", "reason": "called back, it was a neighbour",
  "outcome": "other-person", "calls": ["'"$(cat call)"'"]}'
```

```text
{"second_copy":true}
```

From now on this call is not one of `cust-17`. What was said in it counts for them no more:

```sh
./as staff GET "/v1/disputes/$(cat dispute)" | jq -c '{calls, person}'
```

```text
{"calls":[],"person":"cust-17"}
```

But look what the recorder hears:

```sh
./may-i | jq -c '{allow, held}'
```

```text
{"allow":true,"held":null}
```

**The recording of this call is allowed again.** Somebody was on that line, and pressed 1. For recording, the yes of
whoever is on the line is enough, with any name or none. If you do not want to keep the call, send a
[stop, with or without a deletion](@/docs/stop.md#stop-the-use). For [sharing](@/docs/john-and-jane.md) it is different:
that needs the yes of the person, and there is none now.

### More than one line has the name

Sometimes two lines of one call were taken for the same person. One of them can be the customer:

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST /v1/sessions '{"parties": [
  {"kind": "human", "taken_for": "cust-17"},
  {"kind": "human", "taken_for": "cust-17"}]}' > call.json
jq -r .session call.json > call
./as website POST /v1/disputes \
  '{"session": "'"$(cat call)"'", "party": 0}' | jq -r .dispute > dispute
./as staff POST "/v1/disputes/$(cat dispute)/close" '{
  "by": "Ann", "reason": "the second line was a neighbour",
  "outcome": "other-person", "calls": ["'"$(cat call)"'"]}'
```

```text
consent-client: 409 which-lines: lines: more than one line of a call has this name, and one of them can be theirs. Say on which it was somebody else: ses_<letters> has them at 0, 1. The dispute stays open
```

Say which line it was in `lines`, counted from 0:

```sh
./as staff POST "/v1/disputes/$(cat dispute)/close" '{
  "by": "Ann", "reason": "the second line was a neighbour",
  "outcome": "other-person", "calls": ["'"$(cat call)"'"],
  "lines": [{"session": "'"$(cat call)"'", "party": 1}]}'
```

```text
{"second_copy":true}
```

### The call began before a restore {#old-call}

You can close the dispute with `other-person` as always, and give the line its right name. This is so from 0.5.1 on: install it first.
After a [restore](@/docs/restore.md) the server can lack what was said in that call since the backup. So no yes from before the restore
counts in that call for the person whose name the line gets. They can say yes again there, or in a new call. A release and a crash
count as a restore here.

## If you never find out

Do not close it with a guess. While it is open, nothing is used and nothing is deleted. If that takes too long, ask
somebody who knows the law of your country what you have to do with the recording.

## If it does not work

- [`400 no-calls`](@/docs/errors.md#no-calls): `other-person` needs `calls`, if the dispute is about a person.
- [`409 which-lines`](@/docs/errors.md#no-calls): see above.
- [`409 closed`](@/docs/errors.md#dispute-closed): somebody closed this dispute before you. Nothing was changed.

## Next

- [John and Jane](@/docs/john-and-jane.md): why a name on the line is not enough, and how to ask the real person.
- [A person asks to be erased](@/docs/erase.md): this is refused while a dispute is open.
