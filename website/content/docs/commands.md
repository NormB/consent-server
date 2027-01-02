+++
title = "Commands and options"
description = "What each command of consent-server and consent-client is for, and all its options in their own words."
weight = 43

[extra]
group = "reference"
+++

There are two programs. `consent-server` is the server. `consent-client` asks it, and other machines need only this one.

## I want to ...

| I want to | Command |
|---|---|
| Try it without a telephone system | [`sh try.sh`](@/docs/getting-started.md) |
| Make the database and its keys | [`consent-server init`](#init) |
| Make a certificate | [`consent-server cert create`](#cert) |
| Give a program a token | [`consent-server token create`](#token) |
| See what my rules mean | [`consent-server check-rules`](#check-rules) |
| Run the server | [`consent-server serve`](#serve) |
| Know whether a backup can be read | [`consent-server verify`](#verify) |
| Ask "may I?" once | [`consent-client ask`](#ask) |
| Run a recorder only while there is a yes | [`consent-client run`](#run) |
| Let rtpengine record only while there is a yes | [`consent-client gate`](#gate) |
| Have the files deleted whose call was deleted | [`consent-client watch`](#watch) |
| Stop a use, or delete a call | [`consent-client withdraw`](#withdraw) |
| Know whether the server can say yes, for a script | [`consent-client ready`](#ready) |
| Send any other request | [`consent-client request`](#request) |
| Check signed calling numbers | [`consent-server check-trust`](#check-trust), and [`stir-test`](#stir-test) for tests |

Each program says its version with `--version`. The texts below are what `--help` prints. Some words in them are explained in the
[glossary](@/docs/glossary.md).

## How a command ends

| Exit status | `consent-server` | `consent-client` |
|---|---|---|
| 0 | It is done | A yes, it is done, or the server is ready |
| 1 | It is refused or failed. The message says why | A no, it is refused, or the server is not ready |
| 2 | The command line is wrong | The command line is wrong, or a file that it names |
| 3 | | **No answer.** The server cannot be reached, or its certificate is not trusted |

**Only 0 is a yes.** A script that looks for 1 alone takes a server that is down for a yes.

Answers go to standard output, and messages to standard error.

## consent-server

### init {#init}

Once, before the first start. [Run it as a service](@/docs/service.md#2-make-a-user-and-the-directories) shows where to put both
directories.

```sh
consent-server init --help
```

```text
Make the database, the keys and the stop log

Usage: consent-server init [OPTIONS] --data <DIR> --stop-log <DIR>

Options:
      --data <DIR>             The directory with the database and the keys
      --stop-log <DIR>         The directory of the stop log. It belongs on another volume, which is not in the backup of the database: with it the server sees that a database is an old copy
      --algorithm <ALGORITHM>  The algorithm of FIPS 204 that signs every record [default: ml-dsa-65] [possible values: ml-dsa-65, ml-dsa-87]
  -h, --help                   Print help
```

### cert create {#cert}

[Certificates and keys](@/docs/tls.md) has the way for each case.

```sh
consent-server cert create --help
```

```text
Write cert.pem for --tls-cert, key.pem for --tls-key, and ca.pem, which clients take with --ca. Each has two parts: a classical one first, for clients that have no ML-DSA in TLS, and a post-quantum one, with ML-DSA-65 of FIPS 204. Nobody else trusts these certificates. The keys that signed them are not kept. A file that is there already is never overwritten

Usage: consent-server cert create [OPTIONS] --name <NAME> --dir <DIR>

Options:
      --name <NAME>
          The name or the IP address of the server, as in its address. Can be repeated. With localhost the loopback addresses are in it too

      --dir <DIR>
          The directory for the files

      --days <DAYS>
          For how many days the certificate is good, at most 825

          [default: 90]

      --algorithm <ALGORITHM>
          Which certificates to make

          Possible values:
          - both:      One with ECDSA P-256 and one with ML-DSA-65, in the same files
          - ml-dsa-65: Post-quantum: ML-DSA-65 (FIPS 204). A client without it cannot connect
          - ml-dsa-87: Post-quantum: ML-DSA-87. A client without it cannot connect
          - es256:     Classical: ECDSA with P-256

          [default: both]

  -h, --help
          Print help (see a summary with '-h')
```

### token create {#token}

[Tokens and rights](@/docs/tokens.md) has a table with who needs what.

```sh
consent-server token create --help
```

```text
Make a token, print it, and add its hash to the file. The server reads the file at its start and at a SIGHUP. To take a token back, remove its entry

Usage: consent-server token create [OPTIONS] --tokens <FILE> --name <NAME> --right <RIGHT>

Options:
      --tokens <FILE>
          The file of tokens

      --name <NAME>
          Who gets the token. The name is with each decision

      --right <RIGHT>
          What it is good for. Can be repeated. No token has evidence and one of contacts and reply

          Possible values:
          - evidence: Reports calls and key presses. For the switchboard
          - reply:    Delivers the answers of contacts
          - ask:      Asks "may I?"
          - record:   Sees which calls a gate is to record, and when the needed consent was there
          - stop:     Withdraws and disputes
          - contacts: Changes contacts, and erases people
          - resolve:  Closes disputes, and opens the server after a restore
          - audit:    Reads the journal, and who relied on a record

      --agent
          It is for a program with AI: it can ask and stop, and nothing else

      --recorder <NAME>
          It is for this recorder alone, by the name that the reports of its calls give. Only with this it can say that a file is gone

  -h, --help
          Print help (see a summary with '-h')
```

### check-rules {#check-rules}

It changes nothing. [Rules](@/docs/rules.md).

```sh
consent-server check-rules --help
```

```text
Read a file of rules, say what each purpose asks for, and warn about weak ones

Usage: consent-server check-rules <FILE>

Arguments:
  <FILE>  The rules, in TOML

Options:
  -h, --help  Print help
```

### serve {#serve}

At the signal SIGHUP it reads the certificates, the rules and the tokens again. SIGTERM or Ctrl-C ends it.

```sh
consent-server serve --help
```

```text
Answer questions until the process gets SIGINT or SIGTERM. At a SIGHUP the certificates, the rules and the tokens are read again

Usage: consent-server serve [OPTIONS] --data <DIR> --stop-log <DIR> --rules <FILE> --tokens <FILE>

Options:
      --data <DIR>
          The directory with the database and the keys
      --stop-log <DIR>
          The directory of the stop log. It belongs on another volume, which is not in the backup of the database: with it the server sees that a database is an old copy
      --rules <FILE>
          The rules, in TOML
      --tokens <FILE>
          The file of tokens that `token create` writes
      --listen <LISTEN>
          The address to listen on [default: 127.0.0.1:8445]
      --metrics <ADDRESS>
          Serve numbers about the server at /metrics on this loopback address, over plain HTTP. No person and no call is in them
      --tls-cert <PEM>
          The certificate of the server in PEM, with those that vouch for it. The file can have two, one with ML-DSA (FIPS 204) and a classical one, or the option is there twice. Each client gets the one that it can check
      --tls-key <PEM>
          The private key of each certificate in the file of --tls-cert. Only its owner can read this file. The option is there as often as --tls-cert, in the same order
      --allow-classical-tls
          Let clients in that offer no key exchange with ML-KEM (FIPS 203), and TLS 1.2. Whoever records such a connection may read it one day with a quantum computer
      --allow-http
          Serve plain HTTP, on a loopback address only, for a proxy with TLS on this machine. While the server is down, any local program can take its port and say yes in its place
      --message-command <PROGRAM>
          The program that sends a message to a contact. It gets a JSON object with `channel`, `contact` and `text` on standard input. Without it nothing reaches level 2 but staff
      --stir-trust <DIR>
          Check signed calling numbers (STIR/SHAKEN) with the trust lists in this directory. The README says which files it has and where they come from
      --stir-cert-host <HOST>
          A host from which the certificates of signers are fetched, over https. Can be repeated. No other one is asked
      --allow-classical-tls-to-cert-hosts
          Fetch these certificates also from hosts without ML-KEM. They are public, and checked against the trust list
      --stir-test-trust <DIR>
          FOR TESTS ONLY: check signed numbers with the lists that `stir-test create` made. They say nothing about anybody. Every answer and every record is marked as a test, and no yes of it counts for a server without this option
      --name <NAME>
          The name of this server, for whoever deletes files at its word. It has to be another one for each copy of the data, so give it here and nowhere in the data. Without it there is no list of changes
      --allow-stop-log-on-same-volume
          Start although the stop log is on the volume of the database. A restored backup of that volume can then bring back what was withdrawn
      --checkpoint-interval <SECONDS>
          How often to sign how far the journal is, in seconds [default: 600]
  -h, --help
          Print help
```

**Four of these options make something weaker:** `--allow-classical-tls`, `--allow-http`, `--allow-stop-log-on-same-volume` and
`--allow-classical-tls-to-cert-hosts`. Each start warns of them. `--stir-test-trust` is for tests, and never for real calls.

### verify {#verify}

The server has to be stopped, or you check a copy. [Make a backup](@/docs/restore.md#make-a-backup).

```sh
consent-server verify --help
```

```text
Check the journal and its signatures, and change nothing. The server must be stopped

Usage: consent-server verify [OPTIONS] --data <DIR>

Options:
      --data <DIR>        The directory with the database
      --stop-log <DIR>    The directory of the stop log, to compare it too. This needs the store key
      --public-key <PEM>  The public key of the server in PEM, from another place than beside the database: whoever can change both could sign everything anew
  -h, --help              Print help
```

### check-trust {#check-trust}

For [signed numbers](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#signed-numbers).

```sh
consent-server check-trust --help
```

```text
Say what the trust lists for signed numbers are: who keeps them, and until when they are good

Usage: consent-server check-trust <DIR>

Arguments:
  <DIR>  The directory with the lists

Options:
  -h, --help  Print help
```

### stir-test {#stir-test}

Only for tests. [An emulation](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#an-emulation-for-tests)
has the commands.

```sh
consent-server stir-test --help
```

```text
An emulation of signed numbers (STIR/SHAKEN), for tests and laboratories: an authority of our own, which no telephone company knows

Usage: consent-server stir-test <COMMAND>

Commands:
  create    Make a test authority, a service provider that it vouches for, one whose certificate was taken back, and one of an authority that nobody knows
  identity  Print the value of an Identity header for a call. A real check refuses it
  serve     Have the certificates of the test authority for the server, until the process ends
  help      Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

## consent-client

### request {#request}

[All requests](@/docs/requests.md) has an example for each. The first seven options are the same for every command of this program.
`ready` has only the first five.

```sh
consent-client request --help
```

```text
Send any request of the interface, and print the answer

Usage: consent-client request [OPTIONS] --url <URL> --token-file <FILE> <METHOD> <PATH> [BODY]

Arguments:
  <METHOD>  GET, POST, PUT or DELETE
  <PATH>    The address after the name of the server, such as /v1/sessions
  [BODY]    The body, in JSON [default: {}]

Options:
      --url <URL>
          The server, for example https://localhost:8445
      --ca <PEM>
          Trust only the certificates in this PEM file, and not the authorities of the system. The file ca.pem of `consent-server cert create` is one
      --allow-classical-tls
          Allow TLS without ML-KEM (FIPS 203), and TLS 1.2. Whoever records such a connection may read it one day with a quantum computer
      --require-post-quantum-certificate
          Take only certificates with ML-DSA (FIPS 204): that of the server and those that vouch for it. As far as we know no public authority issues them, so this goes with --ca
      --allow-http
          Allow an http URL, for a server on this machine only. While the server is down, any local program can take its port and say yes in its place
      --token-file <FILE>
          A file with the token, which only its owner can read
      --allow-test
          FOR TESTS ONLY: take a yes of a server that runs with an emulation of signed numbers (`consent-server serve --stir-test-trust`). It says nothing about anybody. Without this it is a no with the reason `test`
  -h, --help
          Print help
```

### ready {#ready}

For a script or a [monitor](@/docs/monitoring.md#ready).

```sh
consent-client ready --help | head -n 3
```

```text
Say whether the server can answer yes to anybody, for a script or a monitor. It needs no token

Usage: consent-client ready [OPTIONS] --url <URL>
```

### ask {#ask}

The seven options from above, and these:

```sh
consent-client ask --help | sed -n '/^ *--purpose/,$p'
```

```text
      --purpose <PURPOSE>
          The use, such as record or share
      --session <SESSION>
          The conversation, by the name that the server gave it
      --used-by <USED_BY>
          The program that will use the yes. It is in the list of who relied on it [default: consent-client]
      --recipient <RECIPIENT>
          For sharing: with whom
      --summary
          A summary is enough
  -h, --help
          Print help
```

### run {#run}

`-- COMMAND` is what it runs. [What a recorder does](@/docs/recorder.md#let-a-program-do-it) has an example.

The seven options from above, and these:

```sh
consent-client run --help | sed -n '/^ *--purpose/,$p'
```

```text
      --purpose <PURPOSE>
          The use, such as record or share
      --session <SESSION>
          The conversation, by the name that the server gave it
      --used-by <USED_BY>
          The program that will use the yes. It is in the list of who relied on it [default: consent-client]
      --recipient <RECIPIENT>
          For sharing: with whom
      --summary
          A summary is enough
  -h, --help
          Print help
```

### gate {#gate}

[Connect a telephone system](@/docs/connect.md#rtpengine) says what it needs.

The seven options from above, and these:

```sh
consent-client gate --help | sed -n '/^ *--recorder/,$p'
```

```text
      --recorder <RECORDER>
          The name of this gate. The switchboard gives it with each call, as `recorder`
      --rtpengine <RTPENGINE>
          The address of the control protocol "ng" of rtpengine [default: 127.0.0.1:2223]
      --recording-dir <DIR>
          The recording-dir of rtpengine, on this machine. Its recording-method is pcap
      --out <DIR>
          Where recordings go, with only what the needed consent covers
      --purpose <PURPOSE>
          The purpose to ask for [default: record]
      --allow-ng-on-network
          Allow an rtpengine that is not on this machine. The protocol ng has no protection: anybody on the way can start and stop recordings
      --stop-only
          Only stop the recordings that an earlier gate left open, and end. For the service manager, after the gate has ended
  -h, --help
          Print help
```

### watch {#watch}

[Delete the files afterwards](@/docs/files.md) shows it.

The seven options from above, and these:

```sh
consent-client watch --help | sed -n '/^ *--server/,$p'
```

```text
      --server <NAME>
          The name of the server, as its option --name gives it. Nothing is done at the word of another one
      --recorder <RECORDER>
          The name of the recorder, as the reports of its calls give it. The token has to be for it
      --purpose <PURPOSE>
          The purpose to ask about before a file goes [default: record]
      --state <FILE>
          The file that keeps how far the list was read and what is not done yet
      --from-start
          Read the list from its beginning, as after a backup of the recordings was put back
      --after-restore <EPOCH>
          Go on after the database of the server was restored, when somebody has looked: a yes that was said after the backup is lost, and the list begins again. The message names the EPOCH
      --once
          Look once and end. The exit status is 1 if something is left to do
      --on-erased <PROGRAM>
          The program for a call in which somebody was erased. It gets the session, and on standard input a JSON object with `intervals` and the lines in `erased`. Without it such a call is reported
  -h, --help
          Print help
```

### withdraw {#withdraw}

Either `--session` and `--party`, or `--reference` and `--date`. [Stop, delete, hold](@/docs/stop.md).

The seven options from above, and these:

```sh
consent-client withdraw --help | sed -n '/^ *--session/,$p'
```

```text
      --session <SESSION>
          The conversation, for somebody who is on the line
      --party <PARTY>
          The place of the line in the conversation, from 0
      --reference <REFERENCE>
          The ten digits that were given in the call
      --date <DATE>
          The day of the call, as 2026-12-23
      --delete
          The recordings of the conversation are to be deleted too
  -h, --help
          Print help
```

## Next

- [All requests](@/docs/requests.md) and [all error codes](@/docs/codes.md).
- [Run it as a service](@/docs/service.md).
