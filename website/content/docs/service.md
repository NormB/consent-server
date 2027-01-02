+++
title = "Run it as a service"
description = "A server that starts with the machine: install, directories, a unit for systemd, and what to watch."
weight = 22

[extra]
group = "run"
+++

This page sets up a server that stays. It needs a Linux machine with systemd, a user who may use `sudo`, and **a
second disk** for the stop log. A small one is enough. If you have not seen the server answer yet, begin with
[get started](@/docs/getting-started.md).

## In short

| What | Where on this page |
|---|---|
| The programs | `/usr/bin` with the package, `/usr/local/bin` without |
| Rules, tokens, certificate | `/etc/consent-server` |
| The database and its keys | `/var/lib/consent-server/data` |
| The [stop log](@/docs/glossary.md#stop-log): each no, a second time | `/srv/consent-stop-log/log`, on the other disk |
| The user under which it runs | `consent`, who can do nothing else |

You can choose other places. Then change them in every command and in the unit.

## 1. Install the programs

[Install](@/docs/install.md) has the ways. On Debian and Ubuntu take the package: it makes the user, two of the directories and
the unit too. If you build with cargo, copy the programs to where every user finds them:
`sudo install ~/.cargo/bin/consent-server ~/.cargo/bin/consent-client /usr/local/bin/`.

## 2. Make a user and the directories

**With the package,** the user is there already. Without it, make it now:

<!-- docs-test: skip it changes the machine -->
```sh
sudo useradd --system --home-dir /var/lib/consent-server \
  --shell /usr/sbin/nologin consent
```

Mount the second disk at `/srv/consent-stop-log`, and see that it is in `/etc/fstab`. Then, with or without the package:

<!-- docs-test: skip it changes the machine -->
```sh
sudo install -d -m 700 -o consent -g consent \
  /etc/consent-server /var/lib/consent-server /srv/consent-stop-log
sudo -u consent consent-server init \
  --data /var/lib/consent-server/data --stop-log /srv/consent-stop-log/log
```

**The stop log has a directory of its own on that disk,** `log`. If the disk is not mounted one day, this directory is
missing, and the server does not start. That is what you want: without the stop log it could not know who said no.

## 3. Rules, tokens, certificate

Three files, each with a page of its own:

<!-- docs-test: skip it changes the machine -->
```sh
sudo -u consent consent-server cert create \
  --name consent.example.internal --dir /etc/consent-server/tls
sudo -u consent consent-server token create --tokens /etc/consent-server/tokens.toml \
  --name recorder-1 --right ask --right record
sudo -u consent tee /etc/consent-server/rules.toml > /dev/null <<'END'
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
END
sudo -u consent consent-server check-rules /etc/consent-server/rules.toml
```

- **[Certificates and keys](@/docs/tls.md):** `consent.example.internal` stands for the name under which your other machines
  reach this one.
- **[Tokens and rights](@/docs/tokens.md):** the second command prints a token once. Put it into a file on the machine of the
  recorder. Do the same for each program.
- **[Rules](@/docs/rules.md):** what may be asked, and who has to agree.

## 4. The unit

A unit tells systemd how to run a program. **The package has installed it.** Without the package, take it from the archive of the server:

<!-- docs-test: skip it changes the machine -->
```sh
sudo install -m 644 consent-server-0.5.0-*/systemd/consent-server.service /etc/systemd/system/
```

If you built with cargo, [download it](https://github.com/NormB/consent-server/blob/main/packaging/systemd/consent-server.service).
This is the line that starts the server:

```ini
ExecStart=/usr/bin/consent-server serve \
  --data /var/lib/consent-server/data \
  --stop-log /srv/consent-stop-log/log \
  --rules /etc/consent-server/rules.toml \
  --tokens /etc/consent-server/tokens.toml \
  --tls-cert /etc/consent-server/tls/cert.pem \
  --tls-key /etc/consent-server/tls/key.pem \
  --listen 127.0.0.1:8445 --metrics 127.0.0.1:9095 $CONSENT_OPTIONS
```

**To change it, do not edit the file,** because the next version brings a new one. `sudo systemctl edit consent-server` makes a file of your own.
To add an option, two lines are enough. This one gives the server a name, which [a program that deletes files](@/docs/files.md) needs:

```ini
[Service]
Environment="CONSENT_OPTIONS=--name main"
```

To change what is there already, write `[Service]`, then a line with only `ExecStart=`, which takes the old one away, and then your own. What you can need:

- **`--listen`** is where it listens. `127.0.0.1` is this machine alone. If your recorder is on another machine, write the
  address of this machine in your private network, such as `192.0.2.5:8445`. Do not open it to the internet.
- **`RequiresMountsFor`** waits for both disks.
- **`--allow-stop-log-on-same-volume` is not here.** The trial needed it because it has one disk.
- **The unit lets the program write only into its two directories,** and gives it no privilege of the machine. A program of
  [`--message-command`](@/docs/confirm.md) runs under the same rules.

Start it, now and with each start of the machine:

<!-- docs-test: skip it changes the machine -->
```sh
sudo systemctl daemon-reload
sudo systemctl enable --now consent-server
systemctl status consent-server
```

## 5. Is it ready?

`status` says that the program runs. **It does not say that it answers yes to anybody.** For that, ask it. On a machine
with `ca.pem`:

<!-- docs-test: skip there is no server with this name -->
```sh
consent-client ready --url https://consent.example.internal:8445 --ca ca.pem
```

```text
{"ready":true}
```

It needs no token. The command ends with 0 for `true`. If it is `false`, the server is [closed](@/docs/glossary.md#closed), or not
sure of itself: it runs, but every answer is no. Then the command ends with 1, and with 3 if no server answers. Let your monitoring
do this every minute, and call somebody if it fails twice.
[Monitoring](@/docs/monitoring.md) has more: numbers, alarms, and what to do for each.

## What it writes to the log

`journalctl -u consent-server` shows it. No line has a name or a number of a caller. These need somebody:

| Line begins with | What it means | What to do |
|---|---|---|
| `CLOSED:` | Every answer is no | [Look which disk or file is missing](@/docs/restore.md#stop-log-lost) |
| `consent-server: every answer is no until a release:` | The same, while it runs | The same |
| `consent-server: the database was behind the stop log` | An old database was put back, or the machine crashed | [What is different now](@/docs/restore.md#database-lost) |
| `consent-server: the old rules and tokens stay:` | Your change was not taken, and the reason is there | [Correct the file](@/docs/rules.md#change), and reload |
| `consent-server: the old certificate stays:` | The same, for the certificate | [Correct it](@/docs/tls.md#renew), and reload |
| `CERTIFICATE ENDS:`, `CERTIFICATE EXPIRED:` | From 30 days before the end, at each start, after a reload and once a day. After the end nobody can connect | [Renew it](@/docs/tls.md#renew) |
| `warning:` with `open disputes` and `holds` | Somebody has to decide | [Look at the list](@/docs/stop.md#hold) |
| `warning:` | A setting is weaker than it could be | Read it once, and decide |

The other lines at the start are harmless. They say how records are signed, which encryption is used, and at which address
it listens.

## The clock {#clock}

**The server trusts the clock of its machine.** From it come the times of each yes and each no. So let the machine get its time from the network
(NTP). On most systems with systemd, `timedatectl` says `System clock synchronized: yes`.

If the clock is earlier than the last entry in the journal, the server is not sure of it. Then every answer is no, and `/ready` has the status 503.
A no still counts. Do this at once, and do not wait until the clock has reached that entry:

1. Set the clock right.
2. Let one of your staff confirm it, with the token that has the right `resolve`:
   `POST /v1/release` with `{"by": "Ann", "reason": "the clock is right now"}`.

If the clock had been **ahead,** some times on file are later than now. The release then does this:

| What has such a time | What happens |
|---|---|
| A call that began then, or in which somebody joined, left or said yes then | Every answer about it is no, for good. `in_doubt` in the answer names it, and it is on hold with the reason [`two-stories`](@/docs/two-stories.md#4-look-at-the-calls) |
| Another call with the same Call-ID, if it was not over before | The same |
| A yes for all calls | It ends. Ask again |
| A [question to a person's telephone](@/docs/confirm.md) without an answer | It ends. Ask again, and if three messages went out then, wait an hour |
| A telephone number that a person confirmed | It stays, and counts as confirmed at the release |

**What a release cannot find:** a clock that was behind, one that was wrong for longer than it was ahead, and one that nobody confirmed. Treat the
calls of that time as calls without a yes. If the clock was ahead and you have `[keep]` in the rules, data can have been removed too early, and are gone.

Your telephone system has a clock of its own. It sends its times in `at` and `since`, so keep that one right too.

## Change something

| What you changed | What to do |
|---|---|
| Rules, tokens or certificate | `sudo systemctl reload consent-server`. It goes on running |
| The unit, for example another address | `sudo systemctl edit consent-server`, then `sudo systemctl restart consent-server` |
| The programs | [Update](@/docs/install.md#update): a backup, the new package, and a restart |

After a reload look at the log. **`systemctl reload` says nothing if the server refuses the new file.** It goes on with the old
one.

While the server restarts, a recorder goes on with the yes that it has, for a minute at most.

## If it does not work

- `log/lock: No such file or directory`: the disk of the stop log is not mounted.
- [`the stop log is on the volume of the database`](@/docs/errors.md#same-volume): the same, if the directory `log` is there on
  the first disk by mistake.
- `Failed at step NAMESPACE`: `/srv/consent-stop-log` is not there.
- `sudo: consent-server: command not found`: without the package, on some systems `sudo` does not look into `/usr/local/bin`. Write
  `/usr/local/bin/consent-server`.
- `Permission denied`: a file belongs to `root`. Make files with `sudo -u consent`, as above, or
  `sudo chown -R consent:consent /etc/consent-server`.
- [`others than its owner can use this secret`](@/docs/tls.md#if-it-does-not-work): the file with the key can be read by
  others.
- [`Connection refused`](@/docs/errors.md#connection-refused) from another machine: look at `--listen`, and at the firewall.
- [`certificate not valid for name`](@/docs/errors.md#wrong-name): the name in the address is not in the certificate.

## Next

- [Certificates and keys](@/docs/tls.md), [tokens and rights](@/docs/tokens.md), [rules](@/docs/rules.md).
- [Backup and restore](@/docs/restore.md): do this before the first real call.
- [Monitoring](@/docs/monitoring.md): who hears of it when something is wrong.
- [Connect a telephone system](@/docs/connect.md).
