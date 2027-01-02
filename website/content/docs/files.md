+++
title = "Delete the files afterwards"
description = "How the program that keeps your recordings hears of a deletion, a hold or an erasure after the call."
weight = 13

[extra]
group = "guides"
+++

The server has no recordings. It knows whose files have to go, and the program that keeps them has to ask.
**`consent-client watch` asks every 5 seconds, and starts a command of yours for each call that changed.**

## In short

| The word | What it means | What your command does |
|---|---|---|
| `deleted` | Somebody asked for the deletion of the call, and no hold and no dispute keeps it. The call can still go on | Deletes each file of this call, also the copies |
| `held` | There is a hold or a dispute | Deletes nothing, and hands nothing on |
| `check` | Something changed: a no, the end of a hold, a new answer | Asks [which part may be kept](@/docs/recorder.md#keep), if it has a file |

If somebody in the call was [erased](@/docs/erase.md), [that has a way of its own](#erased).

**In doubt a file stays.** A call on hold is never `deleted` in the list. Right before each deletion `watch` asks the server
once more about this call.

## Try it

The commands use the trial of [get started](@/docs/getting-started.md). The server needs a name for this, and the recorder a
token of its own. Stop the trial, and start it with one more option:

```sh
umask 077
consent-server token create --tokens tokens.toml --name files --right record --recorder relay-1 > files.token
consent-server token create --tokens tokens.toml --name staff --right resolve --right audit > staff.token
```

<!-- docs-test: background consent-server: ready -->
```sh
kill "$(cat server.pid)"
while kill -0 "$(cat server.pid)" 2> /dev/null; do sleep 0.1; done
consent-server serve --data data --stop-log stop-log \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume --name trial
```

A call has to say who records it. That is `recorder` in its report. A file stands for the recording:

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}], "recorder": "relay-1"}' | jq -r .session > call
mkdir recordings
echo sound > "recordings/$(cat call).wav"
```

The command gets the word and the name of the call as its last two arguments. It ends with 0 if it is done:

```sh
cat > files <<'END'
#!/bin/sh
# files WORD SESSION: does with the files of this call what the server says
case "$1" in
  deleted) rm -f "recordings/$2.wav" && echo "deleted" ;;
  held) echo "on hold, nothing is deleted" ;;
  check) echo "changed: ask what may be kept" ;;
  *) exit 1 ;;
esac
END
cat > watch <<'END'
#!/bin/sh
# watch: looks once at what changed for relay-1
exec consent-client watch --url https://localhost:8445 --ca tls/ca.pem \
  --token-file files.token --server trial --recorder relay-1 \
  --state watch.json --once -- ./files
END
chmod +x files watch
./watch
```

```text
changed: ask what may be kept
```

Now your staff deletes the call:

```sh
./phone POST "/v1/sessions/$(cat call)/end" > ended.json
consent-client request --url https://localhost:8445 --ca tls/ca.pem --token-file staff.token \
  POST "/v1/sessions/$(cat call)/delete" '{"by": "Ann", "reason": "asked by letter"}' > deleted.json
./watch
ls recordings | wc -l
```

```text
deleted
0
```

`watch` has told the server that the file is gone. Whoever asks about this call from now on sees `recording_removed`.

## Set it up

- **Give each server a name with `--name`,** [in its unit](@/docs/service.md#4-the-unit) and never in the data, and tell `watch` this name with
  `--server`. It does nothing at the word of another one. So a copy of the data that you start for a test needs another name: then no file goes because of it.
- **Give each recorder a token of its own,** with `--right record --recorder NAME`. Only with that it can say that a file is gone.
- **Let `watch` run [as a service](#service),** without `--once`. It ends with an error if somebody has to look: the server has another name, was
  [restored](#restored) or is an older copy, or the token is not good. So let your monitoring tell you when it has ended.
- **Keep the file of `--state`.** It has how far the list was read, and what is not done yet. Without it `watch` cannot see that the server was
  [restored](#restored). A command that fails is started again after a minute.
- **After a backup of the recordings was put back,** start it once with `--from-start`. It reads the whole list, but what was confirmed
  before is not in it. So ask about each file that came back, with [`/agreed`](@/docs/requests.md#agreed). If the answer is
  `404 unknown-session`, the server knows nothing of this call any more, for example because the deletion is older than `record_days`. That is no word
  to delete it, and none to keep it: leave the file where it is, and let your staff look.

A command can be started twice for the same call, so a file that is gone already is no error.

### As a service {#service}

`watch` runs where the recordings are. Save this as `/etc/systemd/system/consent-watch.service` there, with your own names, and start it with
`sudo systemctl enable --now consent-watch`:

```ini
[Unit]
Description=Deletes recordings when consent-server says so
Wants=network-online.target
After=network-online.target
RequiresMountsFor=/srv/recordings

[Service]
# Who may delete the files, and nobody else.
User=recordings
StateDirectory=consent-watch
ExecStart=/usr/bin/consent-client watch --url https://consent.example.internal:8445 \
  --ca /etc/consent-client/ca.pem --token-file /etc/consent-client/files.token \
  --server main --recorder relay-1 --state /var/lib/consent-watch/state.json \
  -- /usr/local/bin/recording-files
Restart=on-abnormal

[Install]
WantedBy=multi-user.target
```

**Not `Restart=on-failure`.** While the server is away, `watch` waits by itself. It ends only if somebody has to look, and a new start would hide
that. Let your monitoring watch the unit, for example with `OnFailure=`.

### With rtpengine {#rtpengine}

The [gate](@/docs/connect.md#rtpengine) puts its recordings into `--out`, and each name begins with the name of the call and a `-`. One call can have
several files. So this is the command of the unit above, `recording-files`:

```sh
cat > recording-files <<'END'
#!/bin/sh
# recording-files WORD SESSION: for the files that the gate has put into /srv/recordings
cd /srv/recordings || exit 1
case "$1" in
  deleted) rm -f "$2"-*.pcap && echo "$2: deleted" ;;
  held | check) ls "$2"-*.pcap 2> /dev/null && echo "$2: $1, somebody has to look" || true ;;
  *) exit 1 ;;
esac
END
chmod +x recording-files
```

What is still in the closed folder of the gate is no work for you: the gate asks the server itself before it hands a file on.

## After a restore of the server {#restored}

`watch` ends, and starts no command:

```text
consent-client: the database of the server was restored, or it is another one. Nothing is done until somebody has looked and starts this with --after-restore=<letters>
```

A yes that was said after the backup is lost. For your command, such a call looks as if nobody had agreed, and it would cut the file. So first look:

1. Is it the right server, and has your staff [opened it again](@/docs/restore.md)?
2. From when is the backup? For the calls since then you may want a copy of the files, or a [hold](@/docs/stop.md#hold) on the call.
3. [Is a dispute open?](#restored-dispute) Then look for old files that you still need.
4. Start `watch` with the option as the message names it. It forgets what waited, and reads the list from its beginning.
   Deletions and noes are in it, because the [stop log](@/docs/restore.md) has them.

The option is good for this one restore. After the next one the message names another word.

### If a dispute is open {#restored-dispute}

The restored database keeps the same files for it as before, until your staff close it. **One kind of file can go all the same:** it had
to go already, by a deletion or an erasure that nobody has confirmed, and its call is too old ([`record_days`](@/docs/rules.md#how-long-it-is-kept)).
The dispute does not name a call whose data is gone, or whose line has lost the name. So look for it in your own records. If you need the file,
copy it to another place before you start `watch`.

## Somebody was erased {#erased}

The person has asked you to forget them, and the voice in the file is theirs. The other people in the call have their own
yes. **What that means for the file the server does not decide.** `intervals` say when there was consent, and `erased` in the same answer
has the lines of those who were erased.

| You have | What `watch` does |
|---|---|
| A program that can decide, with `--on-erased PROGRAM` | It starts it with the name of the call. On standard input there is a JSON object with `intervals` and `erased`. Exit status 0 says that it is done |
| None | It writes a line about the call to its log, starts your command once with `check`, and waits |

In the second case one of your staff looks at the file, and then [tells the server](@/docs/requests.md#recording-looked-at).

## What nobody has confirmed

[`GET /v1/holds`](@/docs/requests.md#holds) has it in `unconfirmed`, with the day of the call. If `recorder` is `null`, the report of the call did
not say who records, and no program hears of it. One of your staff has to look for the file. The number
[`consent_recordings_unconfirmed`](@/docs/monitoring.md#metrics) says how many there are.

An entry that nobody has confirmed stays. One that was confirmed goes after `record_days`, and after 90 days at the earliest. **So if you do not use
`watch`, each deletion waits here for your staff,** and the number only grows. After an [update from 0.4](@/docs/update-0-5.md#6-look-for-the-files-of-old-deletions)
the deletions from before it are here too.

## If it does not work

- [`409 no-name`](@/docs/codes.md#no-name): start the server with `--name`.
- [`403 not-yours`](@/docs/codes.md#not-yours): the token is for another recorder, or for none.
- `this is the server ..., and --server says ...`: it is another server. Look at the address and at `--name` in its unit.
- `it is an older copy`: the server knew more before. Look which machine answers at this address.
- `the server does not say any more that it has to go`: something came in between, such as a hold. Nothing was deleted.

## Next

- [Stop, delete, hold](@/docs/stop.md): where a deletion comes from.
- [All requests](@/docs/requests.md#changes): the list itself, for a program of your own.
- [Which part may be kept](@/docs/recorder.md#keep).
