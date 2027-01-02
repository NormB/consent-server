+++
title = "Certificates and keys"
description = "A certificate for a private network or from a public authority, how to renew it, and which key is where."
weight = 23

[extra]
group = "run"
+++

Every program talks to the server over TLS. TLS encrypts the connection. The **certificate** shows that this is your
server, and not somebody who says yes in its place. An **authority** is whoever signed the certificate, and a program has to
know which one to trust.

## Which certificate do I need?

| Your case | What to take |
|---|---|
| Only your own machines talk to the server | [One that you make yourself](#private). This is the usual case |
| You have certificates of a public authority, such as Let's Encrypt | [That one](#public). It works for programs that you do not manage too |
| You want both | [Two at once](#two) |

The commands use the trial of [get started](@/docs/getting-started.md). Leave it running, and type them in the folder
`consent-try`.

## For a private network {#private}

`cert create` makes everything. Give each name and address under which the server is reached:

```sh
consent-server cert create --name localhost --name consent.example.internal \
  --name 192.0.2.5 --dir new-tls
ls new-tls
```

```text
ca.pem
cert.pem
key.pem
```

| File | What it is | Who needs it |
|---|---|---|
| `cert.pem` | The certificate | The server, in `--tls-cert` |
| `key.pem` | Its private key. **Whoever has it can pretend to be your server** | The server alone, in `--tls-key` |
| `ca.pem` | What the others need to check the certificate | Every program that talks to the server, in `--ca`. It is no secret |

There are two certificates in these files. One has a key of the usual kind. The other one has a key for ML-DSA, which is
meant to hold against a future quantum computer. The server gives each program the one that it can check.

**A certificate ends.** This one is good for 90 days, or as long as you say with `--days`, up to 825:

```sh
openssl x509 -in new-tls/cert.pem -noout -enddate
```

```text
notAfter=<date>
```

Put that day into your calendar, or let your monitoring look at it. After it no program connects, so no recorder gets a yes.

## Renew it without a stop {#renew}

`cert create` makes a new authority each time. The programs do not know it yet. So first they learn the new one, and
then the server changes. **In the other order every recorder stops.**

**First, give every program both authorities.** One file can have them one after the other:

```sh
cp tls/ca.pem old-ca.pem
cat old-ca.pem new-tls/ca.pem > both-ca.pem
consent-client request --url https://localhost:8445 --ca both-ca.pem \
  --token-file phone.token GET /health
```

```text
{"ready":true}
```

The server still has the old certificate, and the program takes it. On real machines, copy this file to each of them now, and
restart the programs that read it only at their start.

**Then change the certificate.** Both files, and then the signal to read them:

```sh
cp new-tls/cert.pem new-tls/key.pem tls/
kill -HUP "$(cat server.pid)"
sleep 1
consent-client request --url https://localhost:8445 --ca both-ca.pem \
  --token-file phone.token GET /health
```

```text
{"ready":true}
```

As a service, that is `sudo systemctl reload consent-server`. A program that has only the old authority is refused now:

<!-- docs-test: stderr; exit 3 -->
```sh
consent-client request --url https://localhost:8445 --ca old-ca.pem \
  --token-file phone.token GET /health
```

```text
consent-client: no answer: io: invalid peer certificate: BadSignature
```

With some programs the message is `UnknownIssuer`. The remedy is the same: give it the new `ca.pem`.

**At the end, take the old authority away,** when all programs have the new one:

```sh
cp new-tls/ca.pem tls/ca.pem
./phone GET /health
```

```text
{"ready":true}
```

### If the new files do not fit

Here only one of the two files is new, because somebody forgot the key:

```sh
consent-server cert create --name localhost --dir third-tls
cp tls/cert.pem good-cert.pem
cp third-tls/cert.pem tls/cert.pem
kill -HUP "$(cat server.pid)"
sleep 1
grep 'old certificate stays' server.log
./phone GET /health
```

```text
consent-server: the old certificate stays: tls/key.pem: private key 1 has no certificate of its own in tls/cert.pem
{"ready":true}
```

**The server keeps the old certificate, and goes on.** But it would not start again with these files. So put the good one back:

```sh
cp good-cert.pem tls/cert.pem
kill -HUP "$(cat server.pid)"
```

## From a public authority {#public}

Give the server the certificate **with the ones between it and the authority**. With Let's Encrypt that is `fullchain.pem`, and not
`cert.pem`:

```text
--tls-cert /etc/consent-server/tls/fullchain.pem --tls-key /etc/consent-server/tls/privkey.pem
```

The programs need no `--ca` then. Without it, `consent-client` trusts the authorities of the system.

- **The user of the server has to be able to read the key, and nobody else.** Let's Encrypt keeps it for `root`. So copy both files
  after each renewal, with the owner `consent` and the mode 600, and then reload the server.
- **The connection is encrypted in the same way.** Protection against a future quantum computer is in the key exchange, and
  that does not depend on the certificate. Only the proof who the server is stays of the usual kind: as far as we know, no public
  authority signs with ML-DSA.

## Two at once {#two}

Name both options twice, in the same order:

```text
--tls-cert public/fullchain.pem --tls-key public/privkey.pem
--tls-cert tls/cert.pem --tls-key tls/key.pem
```

The second one has to be made with `--algorithm ml-dsa-65`, because two certificates of one kind are refused.

**`consent-client` then gets the one with ML-DSA.** So it needs `--ca` with both authorities, before you start the server
with two certificates. Otherwise it says `UnknownIssuer`.

## Which key is where {#keys}

| File | What it does | If somebody steals it | If you lose it |
|---|---|---|---|
| `tls/key.pem` | Shows that this is your server | They can pretend to be your server, and say yes. Make a new certificate, and take the old authority away everywhere | Make a new certificate |
| `data/signing-key.pem` | Signs each answer that is on file | They can make up answers that look like yours | The server does not start. Take it from your backup |
| `data/store-key` | Encrypts the contacts in the database | With the database, they can read the contacts | The server does not start. Take it from [your copy](@/docs/restore.md#what-to-copy) |
| `*.token` | The password of one program | They can do what this program may do. [Take the token back](@/docs/tokens.md#take-back) | Make a new one |

`data/signing-public-key.pem` is no secret. With it anybody can check the signatures. Keep a copy in another place: then you can
show later that nobody changed the key together with the records.

**The database as a whole is not encrypted.** Whoever can read the disk sees times, purposes and your ids of people. So encrypt
the disk, and take ids that say nothing.

## Old programs

A program without ML-KEM, the key exchange against quantum computers, cannot connect.
[An old curl, or another program](@/docs/errors.md#old-tls) says what you can do. There is an option to let it in,
`--allow-classical-tls`. Then whoever records such a connection today may read it one day.

## If it does not work

- `others than its owner can use this secret`: `chmod 600` for the file with the key, and it has to belong to the user of the
  server.
- [`UnknownIssuer`](@/docs/errors.md#unknown-issuer): the program has another authority than the one that signed the certificate.
- [`certificate not valid for name`](@/docs/errors.md#wrong-name): make a new certificate with this name in `--name`.
- `old certificate stays`: see [above](#if-the-new-files-do-not-fit).

## Next

- [Tokens and rights](@/docs/tokens.md): which program may do what.
- [All rules about certificates](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#certificates).
