+++
title = "Two stories after a restore"
description = "The server has a restored database, and the stop log knows something else. What 409 two-stories asks, and what to do."
weight = 27

[extra]
group = "run"
+++

You put a backup back, and the disk of the stop log was away at that time. Then you found the disk. Now there are two stories of the same
days: the stop log knows what happened before the crash, and the database knows what happened after it. Most of the time the server puts
both together, and you notice nothing. This page is for the rare case in which they contradict each other. The release then says
`409 two-stories`.

You should know [backup and restore](@/docs/restore.md) first. *Closed* and *release* are explained there.

## In short

**The server does not guess.** It tells you how many calls and people it is about, and changes nothing until you say yes to that. After that:

| Who or what | What happens |
|---|---|
| A call in which the two stories contradict each other | Every answer about it is no, for good. If this server has its data, it is put on hold, so nothing of it is deleted |
| A person whom one story has erased, and the other one still knows | They are taken off file. You put them on file again |
| A person who may have been on such a line | They stay on file, and you ask them again |
| Everybody else | Nothing |

**You have to do four things:** copy the database, send the numbers back, put your people on file again, and look at the calls.

## Try it

You need the folder `consent-try` with the scripts `stop` and `start` of [backup and restore](@/docs/restore.md#get-ready-to-try-it), and the
tokens and the script `as` of [three more tokens](@/docs/stop.md#tokens).

A customer is on file, and agrees in a call. Then you make a backup. Here the key stays in it, because this is a trial:

```sh
./start
./as customers PUT /v1/people/cust-20 \
  '{"contacts": [{"kind": "personal-mobile", "value": "+12025550120"}]}'
./phone POST /v1/sessions '{"parties": [
  {"kind": "human", "taken_for": "cust-20"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
sleep 1          # a yes has to be said after the last release
./press 0 true > answer.json
./stop
cp -a data old-data
./start
```

```text
{"second_copy":true}
```

**The first story:** after the backup, the customer asks you to erase them. This is in the database, and in the stop log:

```sh
./as customers DELETE /v1/people/cust-20
```

```text
{"calls":[{"recorder":null,"session":"ses_<letters>","used_by":[]}],"count":1,"second_copy":true}
```

Now the machine breaks. You put the backup back, but the disk with the stop log is not there yet. So the server is closed:

```sh
./stop
rm -r data
mv old-data data
mv stop-log lost-stop-log
mkdir -m 700 stop-log
./start
grep -c '^CLOSED' server.log
```

```text
1
```

**The second story:** the closed server has the old database, and there the customer is still on file. They say no on your web page. A
closed server takes each no:

```sh
./as website POST /v1/withdrawals '{"session": "'"$(cat call)"'", "party": 0}'
```

```text
{"done":true,"reached":"person","second_copy":false}
```

Then you find the disk. Stop the server first, and put the right stop log back:

```sh
./stop
rm -r stop-log
mv lost-stop-log stop-log
./start
./as staff GET /health
```

```text
{"ready":false}
```

One story says that the customer was erased. The other one has a no of theirs from after that. A release does not go through:

<!-- docs-test: stderr; exit 1 -->
```sh
./as staff POST /v1/release \
  '{"by": "Ann", "reason": "the disk is back"}' > refused.json
```

```text
consent-client: 409 two-stories: this server and the stop log contradict each other. two_stories says about how many calls and people that is. After the release these calls are no for good, and on hold if their data is here. Whoever goes off file has to be put on file again. If you want that: stop the server, copy its database, start it, and send the same release with these numbers in two_stories. Nothing was done
```

```sh
jq . refused.json
```

```text
{
  "two_stories": {
    "asked_again": 0,
    "calls": 1,
    "held": 0,
    "off_file": 1
  }
}
```

| Number | What it counts |
|---|---|
| `calls` | Calls that are no for good. Those whose data this server has go on hold |
| `off_file` | People who are taken off file |
| `held` | Those of them who are in a call on hold, or have an open dispute. After the release this server cannot say any more who they were |
| `asked_again` | People who stay on file, and have to be asked again |

### 1. Copy the database

After the next step some names are gone. The copy is the only place that still has them, so make it now, while the server is stopped:

```sh
./stop
cp -a data data-before-release
./start
```

Keep it as long as one of these calls is on hold, and delete it then. It still names people who asked for their erasure.

### 2. Send the numbers back

The same release once more, with the numbers that you got:

```sh
jq '{by: "Ann", reason: "the disk is back", two_stories}' \
  refused.json > release.json
./as staff POST /v1/release "$(cat release.json)"
./as staff GET /health
```

```text
{"in_doubt":["ses_<letters>"],"position":{"epoch":"<letters>","seq":<number>}}
{"ready":true}
```

`in_doubt` names the calls that this release puts in doubt. If the stop log had some of them in doubt before, look for these in
`GET /v1/holds`. If somebody said no since you got the numbers, they can be other ones now. Then you get `409 two-stories` again, with the
new ones.

### 3. Put your people on file again

Send `PUT /v1/people/ID` **for everybody in your own customer system,** and not only for those whom you suspect. The server cannot say who is
missing: one of the two stories erased them. Whoever is no longer in your system stays away.

Here we do it with the customer, although they were erased, to show the answer:

```sh
./as customers PUT /v1/people/cust-20 \
  '{"contacts": [{"kind": "personal-mobile", "value": "+12025550120"}]}'
```

```text
{"ask_again":true,"second_copy":true}
```

`"ask_again":true` says that the server still knew a no under this id. It counts again until they agree anew. Do not wait with this step: until
then, a call in which you name one of these people is no for good too.

Each line whose name got [`ask-again`](@/docs/codes.md#ask-again) gets it with this request, unless you named somebody else for it since. Until
then a no that is said on that line for all calls reaches only that call, and its answer says so.

The no of before counts from when it was said, for `/agreed` too. If the server does not know when, as for a no that 0.4 filed, it counts from
this request: remove by hand what was recorded after the person said no. If you do not know when that was, remove the recording from its beginning.

### 4. Look at the calls

<!-- docs-test: exit 1 -->
```sh
./as staff GET /v1/holds | jq -c '.holds[] | select(.reason == "two-stories") | {kind, reason, session}'
./may-i | jq -c '{allow, held}'
```

```text
{"kind":"hold","reason":"two-stories","session":"ses_<letters>"}
{"allow":false,"held":true}
```

Somebody of your staff looks at what happened in each call, for example in the copy and in your own system. When that is done, end the hold.
Say its reason, because there can be another hold beside it:

<!-- docs-test: exit 1 -->
```sh
./as staff POST "/v1/sessions/$(cat call)/hold/end" \
  '{"by": "Ann", "reason": "two-stories", "note": "looked at it"}'
./may-i | jq -c '{allow, reasons}'
```

```text
{"held":false,"second_copy":true}
{"allow":false,"reasons":[{"code":"parties-not-known"}]}
```

**The answer is still no, and stays no.** `parties-not-known` means here: the server cannot be sure any more who was on the line. No report changes
that. What the end of the hold changes: the data of the call go when they are too old, or when somebody asks for it.

**Look at the [open disputes](@/docs/disputes.md) too.** If a person went off file, a dispute about them that you closed with `other-person` after the
backup can be open again. Close it again.

**A dispute can also be left without a name.** If somebody with an open dispute goes off file, the dispute stays, and nobody is named in it. It keeps
the recordings that it can be about. If it was about all calls, that is each deleted call that this server no longer has. So look at it, and close
it with `same-person`: `other-person` needs a name. After that, one opens once more when the person is on file again. If you close that one, none of them comes back.

## What you should know

- **A code stays for each of these people,** also if they asked for their erasure. It is there so that a no is not forgotten when the same id comes
  back. It names nobody: only somebody with the secret key of this server can compare it with an id that they already have. It goes when the database
  and the stop log go.
- **Never give an id to a second person.** They would begin with the no of the first one.
- **Whoever sent STOP gets no messages under this id any more.** If they want some again, they send START from the number.
- **Until all are on file again,** a STOP or a NO is also kept for whoever is put on file with this number next. From an
  unknown number the answer is `kept`.
- **A hold with the reason `can-be-lost` is about a call of which something has to go.** The release gave up a part of the stop log,
  or opened the server with a backup, and a hold of this call can have been in the lost part. If its recording has to be
  kept, leave this hold on: a call whose data is gone gets no other one. If not, end it with `"reason": "can-be-lost"`. If `record_days` is set, and no
  recorder has said that a recording is gone, this can also be a call that was deleted long ago. It can also be a call from which somebody
  was erased, as long as its recorder has not confirmed that. It keeps the recording only. If the data of the call is still here and has to
  stay too, put the call on hold with a reason of your own.
- **A hold with the reason `two-stories` can also come from the clock.** [The clock](@/docs/service.md#clock) says when.

## Afterwards: a new backup

[Make one](@/docs/restore.md#make-a-backup) soon after the release. If you ever put an older one back, more people can have to be asked again.

## How to avoid it

- **Look for the disk of the stop log before you start the server with a backup.** If both are there at the first start, there is only one story.
- **Stop the server before you put a stop log back.** What a running server hears in between is lost otherwise, and it does not look for the file.
- **Do the release soon.** The longer a server is closed, the longer the second story gets.

## Clean up

```sh
./stop
rm -r data-before-release
```

## Next

- [Backup and restore](@/docs/restore.md): the usual cases.
- [A person asks to be erased](@/docs/erase.md): why you need your own list.
- [Put a call on hold](@/docs/stop.md#hold).
- [Two stories](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#two-stories) in the README of the server: the exact words.
