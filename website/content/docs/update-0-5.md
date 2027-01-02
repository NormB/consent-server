+++
title = "Update to 0.5"
description = "From 0.4 to 0.5: look at your texts, copy three directories, check them, start, and look once for the files of old deletions."
weight = 31

[extra]
group = "run"
+++

This page is for you if a server of version 0.4 runs already. If you begin now, you do not need it. From 0.3 you can go straight
to 0.5: read [update to 0.4](@/docs/update.md) first, for what your own programs have to know, and then do the steps of this page.

## In short

1. While 0.4 runs, let the new program look at your [texts](#1-look-at-your-texts-while-0-4-runs).
2. Stop the server.
3. Copy the database, the stop log **and** `/etc/consent-server`.
4. Check the copies with the new program.
5. Install 0.5, and start. Read the log once.
6. Let your staff look for the [files of old deletions](#6-look-for-the-files-of-old-deletions).

**Copy first, and install afterwards.** The first start of 0.5 changes the database, and 0.4 cannot read it after that. The package does not
restart a server that runs. But once it is installed, a restart of the machine starts 0.5, also if you have no copy yet.

While the server is stopped, no recorder gets a yes, so take a time with few calls. The commands use the directories of
[run it as a service](@/docs/service.md). If yours are others, change them.

## 1. Look at your texts while 0.4 runs

From 0.5 on **a transcript needs a yes to the recording too.** So each text that asks for `transcribe` has to ask for `record`. Get
[the program from its archive](@/docs/install.md#program), do not install it yet, and give it a name of its own. It finds the texts
that do not:

<!-- docs-test: skip it changes the machine -->
```sh
sudo install -m 755 consent-server-*/consent-server /usr/local/bin/consent-server-new
consent-server-new --version
sudo -u consent consent-server-new check-rules /etc/consent-server/rules.toml
```

```text
warning: prompt "transcript-en", version 1: it names transcribe and not record. Who says yes to it needs a yes to record too, or there is no transcript
```

There is no such line? Then go on. Otherwise write a new text that asks for both, give it a new version, and [change the rules](@/docs/rules.md#change)
now: 0.4 takes them too. Calls from before the update keep the old rule, so no transcript that you have loses its yes.

## 2. Is the server open?

Ask it, as on [is it ready?](@/docs/service.md#5-is-it-ready). The answer has to be `{"ready":true}`. If it is `false`,
[open it](@/docs/restore.md) with 0.4 first.

## 3. Stop it, and copy three directories

<!-- docs-test: skip it changes the machine -->
```sh
sudo systemctl stop consent-server
sudo install -d -m 700 /root/before-0.5
sudo cp -a /var/lib/consent-server/data /root/before-0.5/data
sudo cp -a /srv/consent-stop-log/log /root/before-0.5/stop-log
sudo cp -a /etc/consent-server /root/before-0.5/etc
```

**All at the same moment, while the server is stopped.** They are the way back, and not your usual [backup](@/docs/restore.md). Why the third one?
A token that you make with `--recorder` in 0.5 stands in `tokens.toml`, and 0.4 does not start with such a file. The copies have your keys, so
nobody else should be able to read them. Keep the package or the program of 0.4 too.

## 4. Check them with the new program

`verify` changes nothing. It reads every entry and compares both directories:

<!-- docs-test: skip it needs the data of 0.4 -->
```sh
sudo -u consent consent-server-new verify \
  --data /var/lib/consent-server/data --stop-log /srv/consent-stop-log/log
```

```text
ok: <number> entries, <number> of them with their text, <number> signed records
key: <letters>
```

If the line does not begin with `ok`, do not go on. Start 0.4 again, and look what the message says.

## 5. Install it, and start

**With the package,** [download it](@/docs/install.md#debian), and then:

<!-- docs-test: skip it changes the machine -->
```sh
sudo rm /usr/local/bin/consent-server-new
sudo apt install ./consent-server_*.deb
sudo systemctl start consent-server
journalctl -u consent-server -n 30
```

**Without it,** put the new program in the place of the old one:

<!-- docs-test: skip it changes the machine -->
```sh
sudo mv /usr/local/bin/consent-server-new /usr/local/bin/consent-server
sudo systemctl start consent-server
journalctl -u consent-server -n 30
```

One of the lines is this:

```text
consent-server: the database was one of 0.4 and has the new format now
```

The change is done whole or not at all. If the machine loses its power in the middle, the next start does it again. **Three other lines come only
at this start, and only if they concern you.** Keep them:

| The line has | What it means | What to do |
|---|---|---|
| `STOP holds for a number now` | STOP came from a number, and somebody else has it too. None of them gets messages now | Only START from that number ends it. Ask these people in another way |
| `people agreed to a transcript of all their calls and not to the recording` | It is enough for their old calls, and not for new ones | Ask them for both in their next call |
| `calls deleted before the update` | Nobody knows who recorded them | [Step 6](#6-look-for-the-files-of-old-deletions) |

Ask the server once more: `{"ready":true}`. **Update `consent-client` on the other machines after the server,** and not before: 0.4 refuses what is
new in 0.5, such as `key` in the report of a call.

## 6. Look for the files of old deletions

From 0.5 on the server knows which recordings have to go, and [waits until somebody says that they are gone](@/docs/files.md#what-nobody-has-confirmed).
0.4 deleted its own data of a call, and did not keep who had recorded it. **So each call that was deleted with 0.4 waits for your staff now.**
No program hears of it. The server cannot say that a file is gone if nobody has looked.

Did your recorder delete the files at that time, or did your staff? Then look once whether that is so, and confirm all of them. It needs a token
with the rights `audit` and `resolve`. This is the list:

<!-- docs-test: skip there is no such server -->
```sh
cat > staff <<'END'
#!/bin/sh
# staff METHOD ADDRESS [JSON]: sends a request as staff
exec consent-client request --url https://consent.example.internal:8445 --ca ca.pem \
  --token-file staff.token "$@"
END
chmod +x staff
./staff GET /v1/holds > holds.json
jq -r '.unconfirmed.recordings[] | select(.recorder == null) | [.day, .session, .state] | @tsv' holds.json
```

Look for files with these names. **If there are none, or after you have deleted them,** confirm what is in the list:

<!-- docs-test: skip there is no such server -->
```sh
jq -c '.unconfirmed.recordings[] | select(.recorder == null)' holds.json > looked-at
while read -r one; do
  ./staff POST "/v1/recordings/$(echo "$one" | jq -r .session)/looked-at" \
    "$(echo "$one" | jq -c '{what: .state, place, by: "Ann"}')" < /dev/null
done < looked-at
```

Each answer has `"done":true`. The list shows 1000 calls at most, and `count` says how many there are. If there are more, do both again.

Until then the number `consent_recordings_unconfirmed{named="no"}` is not 0. An [alarm](@/docs/monitoring.md#alarms) on it would ring.

## What your programs have to know

A program that takes every error for a no is safe with all of this, but it can do more:

| Answer | When | What to do |
|---|---|---|
| `source-missing` in `reasons` | A transcript, and nobody said yes to the recording | Ask for both |
| `503 not-ready` in the place of a `404` | The server is closed, and it does not have the call of this no. It kept nothing | Send it again after the release |
| A yes for less is refused, for example with `late` | It ends the yes for more all the same. A refused one to the recording also ends the yes to the transcript: `source-withdrawn` | Ask again. After `late`, wait more than 10 seconds |
| `not-covered`, and after a restore `no-record` or `withdrawn` | A yes for less to the recording also limits the transcript, and all else that is made from it | Ask for both again if you need more |
| `no-record` for somebody who had agreed | Your staff confirmed the clock, and this person had also agreed to less | Ask this person again |
| `started`, `not-stopped` | Somebody sent START | Nothing |
| `can-be-lost` at a hold | A release lost something, and the call was deleted since then, or its recorder has not confirmed an erasure | [Look at the call](@/docs/two-stories.md) |

New, if you want it:

- [`key` in the report of a call](@/docs/requests.md#new-session): the same report can be sent twice.
- [Delete a call without its ten digits](@/docs/requests.md#delete-call).
- [Have the files deleted after the call](@/docs/files.md). It needs `--name` at the server and `recorder` in each report. **If you do not use it,
  each deletion waits for your staff,** as in step 6.

If an earlier version released a backup with `restored`, each `legitimate_interests` ended then for whoever had a file. For a new file of somebody
whom the backup knew, that holds from the next such release.

## The way back

Only if you cannot go on with 0.5. **What people took back since the update is not in the copies.** So first write down, from your own
records, everything since then that took something back or keeps something:

- each no, each stop, each objection, and each yes for less, such as "a summary only"
- each ["that was not me"](@/docs/disputes.md), and what your staff decided about it
- each hold
- each deletion and each erasure

<!-- docs-test: skip it changes the machine -->
```sh
sudo systemctl stop consent-server
sudo install -d -m 700 /root/from-0.5
sudo mv /var/lib/consent-server/data /root/from-0.5/data
sudo mv /srv/consent-stop-log/log /root/from-0.5/stop-log
sudo mv /etc/consent-server/tokens.toml /root/from-0.5/tokens.toml
sudo cp -a /root/before-0.5/data /var/lib/consent-server/data
sudo cp -a /root/before-0.5/stop-log /srv/consent-stop-log/log
sudo cp -a /root/before-0.5/etc/tokens.toml /etc/consent-server/tokens.toml
```

**All three, never one alone.** With the old database and the new stop log, 0.4 answers no to everything. Then:

1. Put the program that you had back. With the package: `sudo apt install --allow-downgrades ./` and the name of the old package.
2. If you gave the server `--name`, take it out of the unit again. 0.4 does not know it. Your other machines need the old `consent-client` and the old
   reports too: 0.4 refuses a report with `key`, and then no new call is known.
3. Start the server. **Let no recorder ask yet.**
4. Send again what you wrote down.
5. Now let the recorders ask.

## When all is well

After some days, delete the copies in `/root/before-0.5`. They still have the calls and people that were deleted since. If you went back, the data of 0.5
are in `/root/from-0.5`, with your keys. Only they have the yeses that were given in the meantime. Delete them too when you need them no more.

## If it does not work

- `verify` prints another line than `ok`: do not update. Your data are as they were.
- `the database is not one of this version of consent-server`: this is the program of 0.4, and the database is one of 0.5. Look at
  `consent-server --version`. An old program in `/usr/local/bin` [goes before that of the package](@/docs/install.md#from-by-hand).
- ``unknown field `recorder` ``: 0.4 was started with the `tokens.toml` of 0.5. Put the old one back.
- The server starts, and every answer is no: read the line that begins with `CLOSED:` in the log, and [backup and restore](@/docs/restore.md).

## Next

- [Changelog](@/docs/changelog.md): everything that is new, with what you have to do.
- [Delete the files afterwards](@/docs/files.md).
