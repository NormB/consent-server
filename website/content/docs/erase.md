+++
title = "A person asks to be erased"
description = "Remove what names a person from the server, see what is left, and what you have to delete elsewhere."
weight = 17

[extra]
group = "guides"
+++

A customer writes: "Delete everything that you have about me." This page says what the server can do about that, and
what it cannot. This page is not legal advice: [what a yes means](@/docs/what-a-yes-means.md) says what stays with you.

## In short

**Stop or delete their calls first, and then erase the person.** An erasure takes away the link from the name to the calls. It is
no stop, so each yes on a line goes on. The order of work is:

1. Look for holds and open disputes. Both stop an erasure.
2. Stop or delete each of their calls that should not be used any more.
3. Erase the person.
4. Do the same in your other systems: customer files, recordings, transcripts, backups.
5. Write down that you did it. You need that list [after some restores](@/docs/restore.md#both-lost).

| Question | Deletion of a call | Erasure of a person |
|---|---|---|
| What goes? | What the server has about this one call | What names the person: their contacts, and the link from their name to their calls |
| May the call still be recorded or kept? | No. Recorders hear `deleted` | **As before.** The yes of the line stays |
| Who may do it | Whoever has the ten digits of the call | The token with the right `contacts` |

## Try it

The commands use the trial of [get started](@/docs/getting-started.md) and the tokens and the script `as` from
[three more tokens](@/docs/stop.md#tokens). Do that part first.

Put a customer on file, and let them agree in a call. `taken_for` is the name under which you have them:

```sh
./as customers PUT /v1/people/cust-18 \
  '{"contacts": [{"kind": "personal-mobile", "value": "+12025550118"}]}'
./phone POST /v1/sessions '{"parties": [
  {"kind": "human", "taken_for": "cust-18"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
./press 0 true > answer.json
./phone POST "/v1/sessions/$(cat call)/end"
```

```text
{"second_copy":true}
{}
```

### A hold comes first

One of your staff has put the call on hold, because its bill is not paid:

```sh
./as staff POST "/v1/sessions/$(cat call)/hold" '{"by": "Ann", "reason": "billing"}'
```

```text
{"held":true,"second_copy":true}
```

<!-- docs-test: stderr; exit 1 -->
```sh
./as customers DELETE /v1/people/cust-18
```

```text
consent-client: 409 held: a conversation of this person is on hold, and nothing is erased: billing
```

**Nothing was erased, not even a part.** Tell the person why, and send the request again when the hold has ended. The
server does not do it by itself. An open [dispute](@/docs/disputes.md) stops an erasure in the same way.

```sh
./as staff POST "/v1/sessions/$(cat call)/hold/end" '{"by": "Ann", "note": "paid"}'
```

```text
{"held":false,"second_copy":true}
```

### Erase the person

```sh
./as customers DELETE /v1/people/cust-18
```

```text
{"calls":[{"recorder":null,"session":"ses_<letters>","used_by":[]}],"count":1,"second_copy":true}
```

**Keep this answer until you have looked for the files.** `calls` are the first 1000 calls of this person: `recorder` is the program that records the
call by its report, and `used_by` are all that were told yes. The server does not know whether they have a file. Later it cannot say any more
whose calls these were.

Their contacts and the link to their calls are gone. The name is not known any more:

<!-- docs-test: stderr; exit 1 -->
```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human", "taken_for": "cust-18"}]}'
```

```text
consent-client: 404 unknown-person: there is no such person
```

If you put somebody on file under the same name later, they are a new person to the server. **Never give the name to somebody else.** After
[some restores](@/docs/two-stories.md) the server still knows a no under it.

### The call is still there

```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":true,"reasons":null}
```

Here the erasure came first, so that you can see what it leaves. **The recording of the call may still be used.** Somebody on
that line agreed to it, and the server no longer knows who. A deletion still works, because the ten digits belong to the call:

```sh
consent-client withdraw --url https://localhost:8445 --ca tls/ca.pem \
  --token-file website.token \
  --reference "$(jq -r .reference answer.json)" --date "$(date -u +%F)" --delete
```

```text
{"done":true,"own_data":{"state":"removed"},"reached":"conversation","second_copy":true}
```

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons: [.reasons[].code]}'
```

```text
{"allow":false,"reasons":["deleted"]}
```

**If nobody has the ten digits any more,** your staff can [delete the call by its session](@/docs/requests.md#delete-call). `calls` in the answer to the
erasure has the sessions, and your own system can keep them beside the recordings. What is too old goes by itself if you set `record_days` in the rules:
[how long it is kept](@/docs/rules.md#how-long-it-is-kept).

## What is left

- **Each no of the person** stays with the line on which it was said. An erasure must not turn a no into a yes.
- **A no in the place of a yes for less.** If the person agreed to everything and later only to a summary, or for fewer days,
  the line has a no from that later time on.
- **Who of your staff did what,** as when they closed a [dispute](@/docs/disputes.md): `by` and the outcome. The free text, `reason` and `note`, goes with the
  person, also that about a call with somebody else in it. In the `reason` of a release or of a deletion it stays, so name nobody there.
- **If a release took the person off file** because of [two stories](@/docs/two-stories.md): a code of the name, made with a secret key, what they
  refused and when, and whether they objected, had an open dispute or wanted no more messages. It stays as long as the database, so
  that none of it is lost if the same name comes again.
- **After a release with `restored`:** the same code for each erased person whom the backup knew, and only that their file was
  unsure. It stays as long too.
- **The entries of the [journal](@/docs/glossary.md#journal).** They name nobody.
- **Codes for the calls,** made with a secret key, for one day after each call ends.
- **Copies that you made.** An old backup, or an old copy of the stop log, still has the person. Delete those when you
  do not need them any more.

## If it does not work

- [`409 held`](@/docs/errors.md#held): a hold or an open dispute. `./as staff GET /v1/holds` lists both.
- `404 unknown-person`: this name is not on file. Perhaps the person was erased already. After a restore it does not say
  that nothing is held about them: [do this first](@/docs/restore.md#both-lost).
- [`503 not-ready`](@/docs/errors.md#not-ready): the server is closed. Send the erasure again after the release.
- No answer in time: with thousands of noes of one person in one call, an erasure or a release takes some seconds or longer. The
  server goes on with it. Send the same request again later.

## Next

- [Stop, delete, hold](@/docs/stop.md): more about the ten digits, and about holds.
- [Backup and restore](@/docs/restore.md): why you need your own list of erasures.
