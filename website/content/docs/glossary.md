+++
title = "Glossary"
description = "Each word of these pages in two or three sentences."
weight = 6

[extra]
group = "start"
+++

## The people and the programs

### Operator

Whoever runs the server and is responsible for the recordings. That is probably you, or your company.

### Telephone system

The program that connects your calls, such as a PBX or a SIP proxy. It tells the server who is in a call
and which key somebody pressed. Some pages and error messages call it the *switchboard*.

### Recorder

Every program that writes a call to a file. It has to ask before it begins, and to stop after a no.

### Gate

A small program beside a recorder that asks for it. It starts the recording after a yes and stops it when the
yes ends. This project has one for the media relay
[rtpengine](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md#the-gate-for-rtpengine).

### Contact

A mobile number or an app of a person that you had on file **before** the call. The server can have a message
sent to it, to find out whether the person on the line is really the one whose name was said.
[How that works](@/docs/confirm.md).

## A call

### Session

One call, or one conversation. The server gives it a random name that begins with `ses_`, and every request
about this call has it. Some pages say *conversation*.

### Party

Whoever is on one line of a call: a person (`human`), a program (`machine`) or not known (`unknown`). The
parties of a call are counted from 0. A program does not have to agree. As long as one party is `unknown`, the
answer is no.

### Participant and person

The *participant* is whoever is on the line now, with or without a name. The *person* is somebody you knew
before the call, such as a customer. A yes of the participant is never a yes of the person whose name was
said. [John and Jane](@/docs/john-and-jane.md) shows why.

## The question and the answer

### Purpose

What you want to do with a call: `record`, `transcribe`, `share`, `train` or `keep`. You can name others.
Each one needs a rule and a yes of its own.

### Rule

What a purpose needs before the answer is yes: whose yes, how many of them, and how surely it was them. You
write the rules into the file `rules.toml`. A purpose without a rule is always a no. [How to](@/docs/rules.md).

### Prompt

The text that your telephone system plays when it asks, such as "May we record this call?". The file of rules
has its name and version. If you change the wording, give it a new version, so that you can show later what
somebody agreed to.

### Decision

One answer to "may I?", yes or no. A yes has a name that begins with `dec_`. The server keeps a list of which
program was told yes, and because of whose answer.

### Age limit

How long a program may use a yes, `max_age_s` in the answer. For a recording it is 60 seconds, then the program
asks again. So a no counts soon, even if no message arrives.

### Level

How surely the server knows who answered:

| Level | What was checked |
|---|---|
| 0 | Nothing. Somebody on this line said so |
| 1 | The telephone company signed the calling number, and it is on file for this person |
| 2 | A code that was spoken in this call came back from the person's own telephone or app |

A recording needs level 0 unless you say more. For sharing a recording, 2 is the default. There is no level for
a voice that sounds right, because voices can be copied.

### STIR/SHAKEN

The way in which telephone companies sign a calling number, mostly in North America. Level 1 rests on it.

## When somebody says no

### Refusal and withdrawal

A *refusal* is a no to the question. A *withdrawal* takes back a yes that was given before. Both end every use
at the next question.

### Reference

Ten digits that the caller hears in the call. With them and the date of the call, they can stop the use of this
call later, and have it deleted, without saying who they are. Each line gets its own. If a line says yes more than
once, each of its references is good. [How to use it](@/docs/stop.md).

### Dispute

Somebody says "that was not me". Every answer about this line or person is no until one of your staff has
looked at it and closed the dispute. [How to](@/docs/disputes.md).

### Hold

One of your staff says that a call must not be deleted yet, for example because of a lawsuit. A hold allows no
use. It only stops the deletion. [How to](@/docs/stop.md#hold).

### Objection

You can keep some data of a call, such as the numbers for an invoice, for other reasons than consent. If your
reason is an interest of your own, somebody can object to it.

### Erasure

Everything that names a person is removed from the server. What is left does not name them. Their calls are not
deleted by it. [How to](@/docs/erase.md).

## What the server keeps

### Record

One answer of somebody: a yes, a no or a withdrawal, with the time and the text that was played. The server
signs each one. Its name begins with `rec_`.

### Journal

The list of all that the server did, in order. Each entry contains a fingerprint of the one before it, so a
later change can be found. The entries name nobody.

### Stop log

A second place in which each no is written, on another disk than the database. An old backup of the database
does not know who said no after it was made. The server compares the two when it starts, and does again what is
missing.

### Closed

If the stop log is missing or does not fit the database, the server cannot be sure that a yes still holds. Then
every answer is no, until one of your staff has looked and has opened the server with a *release*.
A no still counts meanwhile.
[How to](@/docs/restore.md#stop-log-lost).

### Token

The password of a program. Each token has *rights*: what this program may do. The server stores only a
fingerprint of it, so a lost token cannot be shown again. Make a new one. [How to](@/docs/tokens.md).

## Encryption

### TLS, certificate, `ca.pem`

TLS encrypts the connection. The certificate shows a program that it talks to your server and not to somebody
else. `ca.pem` is what the program needs to check that certificate. [How to](@/docs/tls.md).

### Post-quantum, ML-KEM, ML-DSA

Ways to encrypt (ML-KEM) and to sign (ML-DSA) that are meant to hold against a future quantum computer. The
server uses them from the start. An old program may not know them: see
[a client was refused](@/docs/errors.md#old-tls).

## Next

- [Get started](@/docs/getting-started.md): see most of these things on your own machine.
- [Specification](@/docs/spec.md): the exact rules, for those who write programs.
