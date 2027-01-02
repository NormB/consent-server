+++
title = "Monitoring"
description = "Who hears of it when every answer is no: one command, numbers for Prometheus, and alarms to begin with."
weight = 29

[extra]
group = "run"
+++

A server that runs can still say no to everybody, for example because a disk is gone. Nobody records anything then, and
nobody complains. So let a program watch it.

This page goes on from [get started](@/docs/getting-started.md). The commands use the server of the trial.

## The least: ask whether it is ready {#ready}

```sh
consent-client ready --url https://localhost:8445 --ca tls/ca.pem
```

```text
{"ready":true}
```

It needs no token. Let your monitoring do this every minute, and call somebody if it fails twice:

| Exit status | What it means | What to do |
|---|---|---|
| 0 | An answer can be yes | Nothing |
| 1 | **Every answer is no.** `reason` says why | See below |
| 3 | No server answers, or its certificate is not trusted | [Look at the log](@/docs/service.md#what-it-writes-to-the-log) |

| `reason` | What to do |
|---|---|
| `closed` | Read the line with `CLOSED:` in the log, then [backup and restore](@/docs/restore.md) |
| `clock-behind` | [Set the clock right](@/docs/service.md#clock), and let one of your staff confirm it |
| `clock-ahead` | The server was off for more than a week, or its clock is wrong: [the same](@/docs/service.md#clock) |
| `storage-failed` | Look at the disk of the database and at the log, then start the server again |

A program that watches web addresses can ask `GET /ready` by itself. The status is 200, or 503 while every answer is no.

**A load balancer asks `/health` and not `/ready`.** A no, a withdrawal and a dispute count on a server that is not ready too. A
load balancer that takes such a server out keeps them from it. `/health` has the status 200 as long as the server takes requests.
For the same reason a container that is not ready is healthy: a new start does not help, and a person has to look. Its health check
asks `/alive` at the address of the numbers, which answers also while the database is busy.

## Numbers {#metrics}

`--metrics` serves numbers in the text format of [Prometheus](https://prometheus.io/), on an address of this machine only.
Stop the trial, and start it with one more option:

<!-- docs-test: background metrics on -->
```sh
kill "$(cat server.pid)"
while kill -0 "$(cat server.pid)" 2> /dev/null; do sleep 0.1; done
consent-server serve --data data --stop-log stop-log \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume --metrics 127.0.0.1:9095
```

Can an answer be yes? It can if each line has 0:

```sh
curl -s --retry 20 --retry-connrefused --retry-delay 1 http://127.0.0.1:9095/metrics | grep '^consent_not_ready'
```

```text
consent_not_ready{reason="storage-failed"} 0
consent_not_ready{reason="closed"} 0
consent_not_ready{reason="clock-behind"} 0
consent_not_ready{reason="clock-ahead"} 0
```

The unit of a [real server](@/docs/service.md#4-the-unit) and the [container](@/docs/container.md) have the option already, with
this port. It is not 9090, because a Prometheus on the same machine has that one.

**No person, no call and no token is in the numbers.** But every program on this machine can read them, and with few calls they show
each single answer: when it came, whether it was yes or no, and why. They stay on this machine: a Prometheus on another one needs an
agent here, or a tunnel.

## Alarms to begin with {#alarms}

Tell Prometheus where the server is:

```yaml
scrape_configs:
  - job_name: consent-server
    static_configs:
      - targets: ["127.0.0.1:9095"]
rule_files: ["consent.yml"]
```

And save these rules as `consent.yml` beside its configuration:

```yaml
groups:
  - name: consent
    rules:
      - alert: ConsentServerDown
        expr: up{job="consent-server"} == 0
        for: 2m
      - alert: ConsentEveryAnswerIsNo
        expr: max by (instance, reason) (consent_not_ready) == 1
        for: 2m
      - alert: ConsentStopLogBehind
        expr: consent_stops_not_copied > 0
        for: 5m
      - alert: ConsentSomebodyWaits
        expr: consent_oldest_hold_timestamp_seconds > 0 and time() - consent_oldest_hold_timestamp_seconds > 7 * 86400
      - alert: ConsentFilesNotConfirmed
        expr: max by (instance, named) (consent_recordings_unconfirmed) > 0
        for: 1d
      - alert: ConsentCertificateEnds
        expr: consent_tls_certificate_end_timestamp_seconds - time() < 14 * 86400
```

| Alarm | What to do |
|---|---|
| `ConsentServerDown` | Read the last line of the log: [run it as a service](@/docs/service.md#what-it-writes-to-the-log) |
| `ConsentEveryAnswerIsNo` | Do what the table [above](#ready) says for its `reason` |
| `ConsentStopLogBehind` | Look at the disk of the stop log. The stops count, but a restore now would not know them |
| `ConsentSomebodyWaits` | One of your staff has to decide: [the list](@/docs/stop.md#hold) |
| `ConsentFilesNotConfirmed` | For a day nobody has said that a file is gone. With `yes` look at [`watch`](@/docs/files.md) of this recorder, and with `no` [your staff has to look](@/docs/files.md#what-nobody-has-confirmed) |
| `ConsentCertificateEnds` | [Renew it](@/docs/tls.md#renew). After its end nobody can connect, and nobody can stop anything |

## All numbers

Those that end with `_total` count from the start of the server.

| Number | Meaning | Look when |
|---|---|---|
| `consent_not_ready` | 1 if every answer is no, by the [`reason`](#ready) | It is 1 |
| `consent_answers_total` | Answers to "may I?", by `answer`: `yes` or `no` | `yes` stands still in office hours: perhaps nobody is asked any more |
| `consent_no_reasons_total` | The same no, by each `reason` that it has: [what they mean](@/docs/errors.md#reasons) | One jumps after a change of the rules or of the dial plan |
| `consent_refusals_total` | Errors, by their [`code`](@/docs/codes.md) | `bad-request` grows: a program sends something wrong. `no-token` grows: one has an old token |
| `consent_open_disputes` | Disputes that your staff has to close | It grows |
| `consent_holds` | Calls on hold | It grows |
| `consent_oldest_hold_timestamp_seconds` | Since when the oldest of both is there, in seconds since 1970, or 0 | It is more than some days ago |
| `consent_deletions_waiting` | Calls that somebody wants deleted, and that a hold or a dispute keeps | It is not 0 for long: you owe somebody a deletion |
| `consent_recordings_unconfirmed` | Deletions and erasures that no hold keeps, and of which [nobody has said](@/docs/files.md) that the files were looked at. `named` is `no` if the report of the call named no recorder | It is not 0 for long. With `no` your staff has to look |
| `consent_stops_not_copied` | Stops that are not in the stop log yet | It is over 0 |
| `consent_metrics_read_errors_total` | How often these numbers could not be read. The six before this one are missing then | It is over 0 |
| `consent_tls_certificate_end_timestamp_seconds` | When each `certificate`, `ml-dsa` or `classical`, or one that vouches for it ends | It is less than 14 days away |
| `consent_build_info` | The version of the program | After an update |

A number by `reason` or `code` is there only after the first of its kind.

## If it does not work

- **`curl` gets no connection:** the server was started without `--metrics`, or with another address.
- `metrics are served on a loopback address only`: take `127.0.0.1` or `[::1]`.
- `Address already in use`: another program has this port. Take another one, such as `--metrics 127.0.0.1:9096`, and tell Prometheus.

## Next

- [Run it as a service](@/docs/service.md#what-it-writes-to-the-log): the lines in the log that need somebody.
- [Backup and restore](@/docs/restore.md): what to do with a server that is closed.
