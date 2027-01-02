+++
title = "Tokens and rights"
description = "Which program needs which right, how to make a token, and how to take one back."
weight = 25

[extra]
group = "run"
+++

A **token** is the password of a program. Its **rights** say what that program may do. Give each program a token of its
own, with only what it needs. Then you see who did what, and you can take back one without the others.

## Which rights do I give?

| I have | It needs | Because it |
|---|---|---|
| A telephone system | `evidence` | Reports calls, who is there, and what they answered |
| A recorder | `ask`, `record` | Asks "may I?", and which part it may keep |
| The program that keeps the recordings | `record`, made with `--recorder NAME` | Hears [which files have to go](@/docs/files.md), and says that they are gone |
| A program that shares or transcribes recordings | `ask` | Asks "may I?" |
| A web page or a menu where people say no | `stop` | Stops a use, and reports "that was not me" |
| A customer system | `contacts` | Puts people and their numbers on file, and erases them |
| A program that receives text messages | `reply` | Hands on [what a person answered](@/docs/confirm.md) |
| Staff who decide | `resolve`, `audit` | Set holds, close disputes, open a closed server |
| Somebody who checks | `audit` | Reads the lists, and can change nothing |
| A program with AI | `ask`, `stop`, made with `--agent` | Can ask and stop, and nothing else |

## Make one

The commands use the trial of [get started](@/docs/getting-started.md). Leave it running, and type them in the folder
`consent-try`. First keep a copy of the file as it is:

```sh
cp tokens.toml tokens-before.toml
umask 077
consent-server token create --tokens tokens.toml --name auditor --right audit > auditor.token
kill -HUP "$(cat server.pid)"
```

**The token is shown once,** and here it goes into a file. `umask 077` makes new files readable for you alone. The server
reads `tokens.toml` only at its start and at the signal in the last line. As a service, that is
`sudo systemctl reload consent-server`.

```sh
consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file auditor.token GET /v1/holds
```

```text
{"count":0,"holds":[],"unconfirmed":{"count":0,"recordings":[]}}
```

Then bring the file to the machine of that program, in a way that nobody else can read, and delete it here.

The server has only a fingerprint of the token. So `tokens.toml` helps nobody to get in, but whoever can write into it can
add a token:

```sh
tail -n 5 tokens.toml
```

```text
[[token]]
name = "auditor"
sha384 = "<letters>"
rights = ["audit"]

```

The name is on file with each yes that this program gets. So `recorder-berlin` helps you later more than `token2`.

## What the server refuses

**One program may not make up a person and then agree for them.** So no token has `evidence` together with `contacts` or
`reply`:

<!-- docs-test: stderr; exit 1 -->
```sh
consent-server token create --tokens tokens.toml --name all-in-one \
  --right evidence --right contacts
```

```text
consent-server: token "all-in-one": one token must not have both evidence and contacts: it could make up somebody who agrees
```

If one program does both, give it two tokens, and use each only for its part. It is better to have two programs.

**A program with AI gets no more than `ask` and `stop`,** if you make its token with `--agent`:

<!-- docs-test: stderr; exit 1 -->
```sh
consent-server token create --tokens tokens.toml --name assistant --agent \
  --right ask --right evidence
```

```text
consent-server: token "assistant": an AI agent may ask and stop, and nothing else: not evidence
```

The server cannot see which program is one with AI. You have to say it.

**A name is there only once.** To change rights, take the token back and make a new one.

## Take one back {#take-back}

Delete its entry in `tokens.toml` with an editor: the four lines that begin with `[[token]]` and have its name. Then send the
signal. In the trial the copy from before does the same:

```sh
cp tokens-before.toml tokens.toml
kill -HUP "$(cat server.pid)"
sleep 1
```

<!-- docs-test: stderr; exit 1 -->
```sh
consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file auditor.token GET /v1/holds
```

```text
consent-client: 401 no-token: the request has no token, or one that this server does not know
```

- **What the program did before stays.** Answers that it reported are still on file. If you do not trust them, somebody has
  to look at each: [disputes](@/docs/disputes.md).
- **A yes that a recorder has already is good for a minute at most.** Then it asks again, and gets 401. That is no yes.

## A token was lost or stolen

1. Make a new one with another name, for example `recorder-2`, and give it to the program.
2. Take the old one back, as above.
3. If somebody else can have used it, look at what was done with it. For the right `ask`, the name of the token is in the
   [list of who was told yes](@/docs/disputes.md#look-at-it).

## If it does not work

- [`401 no-token`](@/docs/errors.md#no-token): the server has not read the file again, or the token was taken back.
- [`403 no-right`](@/docs/errors.md#no-right): the token lacks the right that the message names.
- [`others can use this token`](@/docs/errors.md#token-mode): `chmod 600` for the file with the token.
- `the old rules and tokens stay` in the log: `tokens.toml` or `rules.toml` has a mistake, and the line says which.

## Next

- [Rules](@/docs/rules.md): what may be asked, and who has to agree.
- [All requests](@/docs/requests.md#the-list): which right each one needs.
