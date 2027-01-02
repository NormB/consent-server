+++
title = "Update to 0.4"
description = "From 0.3 to 0.4: copy both directories, check them, change the program, and what your own programs have to know."
weight = 31

[extra]
group = "run"
+++

This page is for you if a server with an earlier version runs already. If you begin now, you do not need it.

**From 0.3 go straight to 0.5:** read here what your own programs have to know, and do the steps of [update to 0.5](@/docs/update-0-5.md).
**If you have 0.4, go to that page too,** and with 0.4.0 read [from 0.4.0 to 0.4.1](#to-0-4-1) before. Which version do you have?

```sh
consent-server --version
```

```text
consent-server <version>
```

## In short

1. Stop the server.
2. Copy the database **and** the stop log, both at once.
3. Check them with the new program.
4. Change the program, and start.

**There is no way back without the two copies.** The first start of 0.4 changes the database, and 0.3 cannot read it after
that. While the server is stopped, no recorder
gets a yes, so take a time with few calls.

The commands use the directories of [run it as a service](@/docs/service.md). If yours are others, change them.

## 1. Get the new program, and do not use it yet

Take [the program from its archive](@/docs/install.md#program), and give it a name of its own for now. Do not take the package for this
step, because the old program would still be the one that starts. After the update you can
[change to the package](@/docs/install.md#from-by-hand):

<!-- docs-test: skip it changes the machine -->
```sh
sudo install -m 755 consent-server-0.5.0-*/consent-server /usr/local/bin/consent-server-new
consent-server-new --version
```

## 2. Is the server open?

Ask it, as on [is it ready?](@/docs/service.md#5-is-it-ready). The answer has to be `{"ready":true}`. **If it is `false`, open it with
0.3 first.** Then go on here. If you cannot, read
[before an update](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#before-an-update-to-04): there is
more to do.

## 3. Stop it, and copy both directories

<!-- docs-test: skip it changes the machine -->
```sh
sudo systemctl stop consent-server
sudo install -d -m 700 /root/before-0.4
sudo cp -a /var/lib/consent-server/data /root/before-0.4/data
sudo cp -a /srv/consent-stop-log/log /root/before-0.4/stop-log
```

**Both at the same moment, while the server is stopped.** This is the only time when the two belong together: they are the way back,
and not your usual [backup](@/docs/restore.md). They have the key to the contacts too, so nobody else should be able to read them.

## 4. Check them with the new program

`verify` changes nothing. It reads every entry and compares both directories:

<!-- docs-test: skip it needs the data of 0.3 -->
```sh
sudo -u consent consent-server-new verify \
  --data /var/lib/consent-server/data --stop-log /srv/consent-stop-log/log
```

```text
ok: <number> entries, <number> of them with their text, <number> signed records
key: <letters>
```

If the line does not begin with `ok`, do not go on. Start 0.3 again, and look what the message says.

## 5. Change the program, and start

<!-- docs-test: skip it changes the machine -->
```sh
sudo mv /usr/local/bin/consent-server-new /usr/local/bin/consent-server
sudo systemctl start consent-server
journalctl -u consent-server -n 20
```

One of the lines is this:

```text
consent-server: the database was one of 0.3 and has the new format now
```

The change is done whole or not at all. If the machine loses its power in the middle, the next start does it again. Then ask the
server once more: `{"ready":true}`. Update `consent-client` on the other machines too.

## What your programs have to know

These answers are new in 0.4. A program that takes every error for a no is safe with all of them, but it can do more:

| Answer | When | What to do |
|---|---|---|
| `409 said-before` | A yes was reported, and a no was said later or nearly at the same time | [Ask again](@/docs/errors.md#said-before) |
| `"held": true` | The call is on hold, or there is a dispute | [Delete nothing of it](@/docs/recorder.md#keep) |
| `409 which-lines` | Your staff closes a dispute, and two lines had the same name | [Send `lines`](@/docs/disputes.md#more-than-one-line-has-the-name) |
| `409 which-database` | Your staff opens a closed server | [Say which one it is](@/docs/restore.md) |
| `409 two-stories` | The same, and the database and the stop log contradict each other | [Copy the database, and send the numbers back](@/docs/two-stories.md) |

And three requests are new:

- [`POST /v1/sessions/ID/parties/LINE/left`](@/docs/requests.md#leave): somebody has left, and nobody has to ask them any more. Without it
  they count as still there.
- [`since` and `leg`](@/docs/requests.md#join), when somebody joins: for reports that come late or twice.
- [`GET /v1/holds`](@/docs/requests.md#holds): what waits for your staff. Let somebody look at it each day.

**Some yeses that are on file end with the update.** The recorder hears it at its next question. Ask these people again.

**A no for all calls has no end from 0.4 on.** If you know of somebody who said one longer ago than a year and the days of `record_days`, ask
them again.

## From 0.4.0 to 0.4.1 {#to-0-4-1}

The format of the database stays the same. What changes is what a yes on file is good for: **the last one says for how much.**
After "a summary only", a program that asks for the whole call hears `not-covered`, also if the same person agreed to everything
before. No command lists the calls that this concerns. So do this while 0.4.0 still runs:

1. **Back up:** stop the server, copy both directories as in [step 3](#3-stop-it-and-copy-both-directories), and start it again.
2. **Look who can be concerned,** in your own records of what you asked: whoever said "a summary only", or a yes for fewer days or
   without `days`, and has another yes for more.
3. **Recordings that must stay:** put a [hold](@/docs/stop.md#hold) on each of these calls. A recorder can remove what is no longer
   agreed to, and a hold stops that. It is no yes, and one of your staff has to end it.
4. Change the program and start, as in [step 5](#5-change-the-program-and-start). The line about the new format does not come. If you take
   the package, [remove the old program and its unit](@/docs/install.md#from-by-hand), or the old version goes on.
5. **If you need more than they said last, ask these people again.** A new yes counts from then on.

`consent-client` did not change. The [exact rules](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#for-how-much)
are in the README.

## The way back

Only if you cannot go on with 0.4. **What people took back since the update is not in the copies.** So first write down each stop, each
deletion and each erasure since then, from your own records.

1. Stop the server.
2. Put both copies back, `data` and `stop-log`. One of them alone does not work.
3. Put the program of 0.3 back, and start it. **Let no recorder ask yet.**
4. Send again what you wrote down.
5. Now let the recorders ask.

## When all is well

After some days, delete the two copies in `/root/before-0.4`. They still have the calls and people that were deleted since.

## If it does not work

- `verify` prints another line than `ok`: do not update. Your data are as they were.
- The server starts, and `/health` says `false`: read the line that begins with `CLOSED:` in the log, and
  [backup and restore](@/docs/restore.md).
- The server does not start: the last line in the log says why.

## Next

- [Changelog](@/docs/changelog.md): everything that is new, with what you have to do.
- [All error codes](@/docs/codes.md).
