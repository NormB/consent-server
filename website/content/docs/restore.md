+++
title = "Backup and restore"
description = "A disk is broken. What to copy before, what to put back, and which of two words to say: current or restored."
weight = 26

[extra]
group = "run"
+++

An old backup is dangerous here. It does not know who said no after it was made. If you just put it back, somebody who said
no last week could be recorded again. This page shows how the server deals with that, and the one question that only
you can answer.

## In short

The server keeps each no in two places: in the **database**, and in the **stop log** on another disk.

| What is lost | What you do | What happens |
|---|---|---|
| [The database](#database-lost) | Put the backup and its key back, and start | The server does again what the backup does not know. You decide nothing |
| [The stop log](#stop-log-lost) | Look for a good copy. If there is none, say `current` | Every answer is no until you have said it. Then all goes on |
| [Both](#both-lost) | Put the backup and its key back, and say `restored` | Every yes ends, and you ask people again |

**If you are not sure, say `restored`.** You lose some yeses. If you say `current` about a backup, somebody who said no last
week can be recorded again.

## What to copy

| What | Where in the trial | Copy it? |
|---|---|---|
| The database, and the key that signs | The directory `data` | Yes, while the server is stopped |
| The key to the contacts | The file `data/store-key` | Yes, but to another place. Whoever has both can read the contacts |
| The stop log | The directory `stop-log` | You can, always the whole directory. **Never put an old one back together with the database** |
| Rules, tokens, certificates | `rules.toml`, `tokens.toml`, `tls` | Yes, with your other settings |

If you put the database and the stop log back from the same old day, both agree with each other, and the server cannot
notice that something is missing.

## Get ready to try it

You need the folder `consent-try` of [get started](@/docs/getting-started.md), and the token `staff` and the script `as` from
[three more tokens](@/docs/stop.md#tokens). Do that part first.

You stop and start the server a few times here. These two scripts do it from one terminal:

```sh
cat > stop <<'END'
#!/bin/sh
# stop: ends the server, and waits until it has ended
kill "$(cat server.pid)"
while kill -0 "$(cat server.pid)" 2> /dev/null; do sleep 0.2; done
END
cat > start <<'END'
#!/bin/sh
# start: starts the server in the background, and waits until it is up
: > server.log   # the "ready" of the last start must not count
consent-server serve --data data --stop-log stop-log \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume > server.log 2>&1 < /dev/null &
echo $! > server.pid
until grep -q '^consent-server: ready$' server.log; do
  if ! kill -0 "$(cat server.pid)" 2> /dev/null; then
    cat server.log
    exit 1
  fi
  sleep 0.2
done
END
chmod +x stop start
./stop
./start
```

The first `./stop` ends the trial. Its terminal says `the server ended by itself`, and that is harmless. If you
started the server by hand, there is no `server.pid`: stop it with Ctrl-C, and type only `./start`. From now on the
server runs in the background. A real server is started and stopped by the system, for example with `systemctl`.

## Make a backup

First a call with a yes, so that there is something in it. The caller is in a call with a voice menu:

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
./press 0 true > answer.json
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":true,"reasons":null}
```

Now stop the server, copy, and start it again. The key goes to another place:

```sh
./stop
cp -a data backup
mv backup/store-key store-key.copy
./start
```

While the server is stopped, no recorder gets a yes. So do it when there are few calls.

**How old may a backup be?** With [`record_days`](@/docs/rules.md#how-long-it-is-kept), not older than these days and a year. The stop log does
not keep a no for longer, and the server does not notice that it is missing. Every answer is no
until you [confirm the clock](@/docs/service.md#clock), but that is so after any backup older than a week. Better take the newest backup that is good, and make one each day.

Is the backup readable? This looks at each entry and each signature:

```sh
consent-server verify --data backup
```

```text
ok: <number> entries, <number> of them with their text, <number> signed records
key: <letters>
```

**After the backup, the caller says no.** The backup does not know that:

<!-- docs-test: exit 1 -->
```sh
./press 0 false > answer.json
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"refused","party":0}]}
```

## The database is lost {#database-lost}

The disk with the database breaks. Here you move the directory away. Then you put the backup and the key in its place, and
start:

```sh
./stop
mv data broken-data
cp -a backup data
cp store-key.copy data/store-key
./start
head -n 1 server.log
```

```text
consent-server: the database was behind the stop log or the last mark, as after a restore or a crash. <number> acts were done again, and a new epoch began.
```

An *act* is something that ends a yes, for example the no from above. The server took it from the stop log. The *epoch* is a
name for the time since the last restore. When it changes, recorders throw away each yes that they still have, and ask again.

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"refused","party":0}]}
```

**The no is there, and you decided nothing.** Six things are different from before:

- **Calls and yeses since the backup are lost.** A question about such a call gets `404 unknown-session`, and that is
  no yes.
- **If the last yes was for less, such as a summary only, and is lost, the line has a no in that call.** An earlier yes for
  more does not count there again. Ask once more.
- **For one day, a NO that comes from a known contact opens a [dispute](@/docs/disputes.md).** The server cannot tell any more
  which question it belongs to. So look at `./as staff GET /v1/holds`.
- **A dispute about a call from before the restore stops more here,** whenever it was opened. Until your staff close it, no yes counts in any call
  that the same person gave before the restore: [why](#dispute-after-restore).
- **Was it somebody else on a line?** In a call from before the restore, [give that line no new name](@/docs/disputes.md#old-call).
- **If the machine lost its power,** what came in the last ten minutes before that can be missing.

### If a dispute is open {#dispute-after-restore}

A dispute about one call reaches each yes that was said in it, also one for all calls. If that yes is lost, nobody can see any more what
the dispute reached. So until your staff [close it](@/docs/disputes.md#close-it), the answer is `disputed` for each yes that the same person gave
before the restore, in each call.

- **It makes no difference when the dispute was opened,** before the backup or later. Only the call counts: a dispute about a call that began
  after the restore stops that one alone. A crash after which `server.log` says that acts were done again counts as a restore.
- **You need to do nothing for that.** `./as staff GET /v1/holds` shows the dispute, and in `session` the call that it is about. That call can
  be one that is lost.
- **Asking once more does not help** where such a yes reaches the call, for example one for all calls. Where there is none, a new yes counts.
- **It keeps no data of the other calls.** They are deleted as always.

## The stop log is lost {#stop-log-lost}

Now the other disk breaks. On a new disk there is an empty directory:

```sh
./stop
mv stop-log lost-stop-log
mkdir -m 700 stop-log
./start
grep '^CLOSED' server.log
./as staff GET /health
```

```text
CLOSED: stop-log/stops.log: No such file or directory (os error 2). Every answer is no until a member of staff has looked and sent a release (POST /v1/release).
{"ready":false}
```

The server runs, but it is **closed**. A stop still counts. A monitor sees it by the exit status, which is 1:

<!-- docs-test: exit 1 -->
```sh
consent-client ready --url https://localhost:8445 --ca tls/ca.pem
```

```text
{"ready":false,"reason":"closed"}
```

The server cannot know whether its database is the newest one:

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons: [.reasons[].code]}'
```

```text
{"allow":false,"reasons":["not-ready"]}
```

**While the server is closed, send each ["that was not me"](@/docs/disputes.md) as always, and once more with `about` and the same call.** The
database can have another name on that line than the stop log: then the dispute is open for both after the release. If the line has no name here,
the second one gets `503 not-ready`, and the first one is filed.

**A no still counts while the server is closed.** For a name that only the stop log has on that line, it counts from the release. But it is in the database alone, and the answer has `"second_copy":false`. So
do not wait for days, and do not lose this database now. A no from a line that you named for one of your staff
counts for them in all calls, also without a login. Everything that could help a yes gets `503 not-ready`: a new call, a yes, an erasure, the end of
a hold. Send it again after the release. If you use [logins of staff or signed numbers](@/docs/glossary.md), report these again too: they show nothing
if they are from before the release.

**A name counts while the server is closed, also if this database does not know the person.** The answer is `404 unknown-person` as always.
After the release the line gets the name if the stop log knows them, otherwise when you put them on file, unless it has another one by then.
If the line has another name already, the answer is `409 known`, and each answer about this call is no from then on, also after the release.
It is so too if two names came for one line and the stop log knows the first one. These calls are in `GET /v1/holds`, with the reason
`two-stories`. Begin a new call and ask again.

**If this database lacks the call, the line or the reference, the server keeps nothing and says so.** It can have begun since the backup.
The answer to a no, a dispute, an objection, a hold or a report is then `503 not-ready`, and not 404. Write these requests down, and send
them again after the release: for somebody who joined since the backup they count then. A call that began since the backup stays unknown. If
somebody took back a yes for all calls in such a call, say it for them on the line of another call with their name.

### First look for a good copy

Perhaps the disk was only not mounted. Then stop the server, put the right directory back, and start:

```sh
./stop
rm -r stop-log
mv lost-stop-log stop-log
./start
./as staff GET /health
```

```text
{"ready":true}
```

That is the best end: nothing is lost, and you decided nothing. **Stop the server before you put the directory back,** as here. A running server
does not look for it.

If the database was a backup too, and the closed server took a no meanwhile, the two can contradict each other. Then the server stays closed, and
the release says [`409 two-stories`](@/docs/two-stories.md).

### One line of it is damaged {#damaged-line}

The server says `stops.log: line <number> is damaged`, and it is closed. If you have no good copy of the file:

1. **Copy the damaged file to another place.** The release renames it to `stops.log-before-<time>`, and a later erasure removes that.
2. Send a release with the word for your database, as [below](#there-is-no-good-copy): `current` if nobody touched `data`, `restored` if it is a
   backup or you are not sure. Without the word the answer is `409 which-database`.
3. The server does everything that stands before the damaged line and that the database lacks. It does nothing of what stands after it. With
   `current` the database has all of that itself. With `restored` each yes ends.
4. After `restored`, do what [the list](#both-lost) says: ask again, do the deletions and erasures since the backup again from your own records, and
   put the contacts on file again. Disputes, holds and objections from after the damaged line are lost too: send them again.

If the answer is [`409 unread-acts`](@/docs/codes.md#unread-acts), the database cannot read one of these acts either.

### There is no good copy

Once more without the stop log, and this time it does not come back. Then one of your staff has to open the server.
This is called a **release**. Without more, it is refused:

<!-- docs-test: stderr; exit 1 -->
```sh
./stop
rm -r stop-log
mkdir -m 700 stop-log
./start
./as staff POST /v1/release '{"by": "Ann", "reason": "the disk of the stop log broke"}'
```

```text
consent-client: 409 which-database: stop-log/stops.log: No such file or directory (os error 2). Put a good stop log in its place, or say in database which one this is: "current", the one that was in use, or "restored", a backup, or if you are not sure. With "restored" each yes ends
```

**Which database is this?** Here nobody touched `data` since the server last ran. It is the one that was in use, so the
word is `current`:

```sh
./as staff POST /v1/release '{
  "by": "Ann", "reason": "the disk of the stop log broke",
  "database": "current"}'
./as staff GET /health
```

```text
{"database":"current","position":{"epoch":"<letters>","seq":<number>}}
{"ready":true}
```

Everything goes on as it was. The no of the caller is still there, because it is in the database too:

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"refused","party":0}]}
```

## Both are lost {#both-lost}

The whole machine is gone. You have the backup and the key, and no stop log:

```sh
./stop
rm -r data stop-log
cp -a backup data
cp store-key.copy data/store-key
mkdir -m 700 stop-log
./start
grep -c '^CLOSED' server.log
```

```text
1
```

The backup says that the caller agreed. **Nothing on this machine knows that they said no after that.** Only you know that this
is a backup, so the word is `restored`:

```sh
./as staff POST /v1/release '{
  "by": "Ann", "reason": "new machine, backup of last night",
  "database": "restored"}' | jq
```

```text
{
  "database": "restored",
  "detail": "deletions and erasures since the backup are not known here: do them again from your own records. Each yes has ended, and a contact counts when it is put on file again",
  "position": {
    "epoch": "<letters>",
    "seq": <number>
  }
}
```

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"no-record","party":0}]}
```

The old yes is gone, so the caller is safe. With `current`, this answer would be a yes again, although the caller had said no.

What you have to do now:

1. **Ask people again.** Every yes has ended, also a yes for all calls. Each no that is in the backup stays.
2. **Do again each deletion and each erasure since the backup.** The server does not know of them. You need a list of your
   own for that, outside of this machine. If an erasure gets `404 unknown-person`, send `PUT /v1/people/ID` with `{"contacts": []}` first, and then
   the erasure again: the stop log can still have the id of somebody who is not in the backup.
   **Ten digits that somebody got after the backup are not known here either,** so they delete nothing.
   If a call has no others, its data stay until their days in [`[keep]`](@/docs/rules.md#how-long-it-is-kept) are over. Without `record_days` they
   stay for ever. If you erase the person, their name goes out of the call, and the call stays.
3. **Put the contacts on file again,** with `PUT /v1/people/ID`. Until then, no message goes to them, and they count for
   nothing.
4. **Do you keep [call data without a yes](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#call-data-without-a-yes)?**
   What you keep as `legitimate_interests` has ended for the people and calls that are on file now, because somebody can have objected since the
   backup. `contract` and `legal_obligation` stay. For these people `legitimate_interests` stays ended also when they get a new file, and after an erasure.

## The two words once more

| Question | `current` | `restored` |
|---|---|---|
| What does it say? | This is the database that was in use until now | This is a backup, or I do not know |
| What becomes of each yes? | Goes on | Ends |
| And of each no in the database? | Stays | Stays |
| What if it is the wrong word? | **Somebody who said no can be recorded** | You ask people again without need |

If something beside the stop log shows that the database is older, the server refuses `current` with
`409 older-database`. **Do not rely on that.** If the whole stop log is gone, it cannot see it, and it believes you.

## Clean up

```sh
./stop
```

Then go to the directory above with `cd ..`, and remove the trial with `rm -r consent-try`. To play it again, begin with
[get started](@/docs/getting-started.md#2-start-the-trial).

## For your real server

- **Put the stop log on another disk,** so that the third story does not happen.
- **Try a restore before you need one,** on another machine and with a copy.
- **Keep a backup no longer than you need it.** It still has the calls and people that were deleted since.
- **Write down each deletion and each erasure** in a place outside of this machine.
- **Watch `/ready`.** The status 503 means that every answer is no. [Monitoring](@/docs/monitoring.md) has the alarms.

A server that was off for more than a week can be closed too, if you set how long data are kept. Then the message names the
day of the last entry. If [the clock](@/docs/service.md#clock) of the machine is right, one release opens it.

## If it does not work

- `data/store-key: No such file or directory`: the key was not put back. Without it, the server does not start.
- `stop-log/lock: No such file or directory`: the directory of the stop log is missing. Look first whether its disk is
  mounted. If it is lost, make an empty one.
- [`409 which-database`, `409 older-database`](@/docs/errors.md#which-database): see the two words above.
- [`409 two-stories`](@/docs/two-stories.md): the database and the stop log contradict each other. It has a page of its own.
- [`409 not-closed`](@/docs/errors.md#which-database): the server is open already, and there is nothing to release.

## Next

- [Two stories after a restore](@/docs/two-stories.md): the rare case in which the server asks you once more.
- [All about backups, and a restored database](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#backups-and-a-restored-database):
  the exact rules.
- [Before an update to 0.4](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#before-an-update-to-04):
  there you copy both directories together, and the reason is given.
