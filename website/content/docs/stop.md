+++
title = "Stop, delete, hold"
description = "Somebody takes back their yes, or wants the call deleted. And a call that you must not delete yet."
weight = 15

[extra]
group = "guides"
+++

This page is for whoever answers when somebody writes: "I do not want you to use that call any more." It is also for
whoever builds the web page or the menu where people can say so themselves.

## In short

| Somebody wants | What you send | What it does |
|---|---|---|
| No more use of the call | A **stop** (the program calls it *withdrawal*) | From the next question on, the answer is no |
| The call deleted too | A stop with `delete` | The same, and the server removes what it has about the call |
| Your lawyer needs the call | A **hold** | Nothing about it is removed until you end the hold |

**The server has no recordings.** It removes its own data, and tells every program that asks to delete what it has.
Whether a recorder has done so, you have to look up there.

## Three more tokens {#tokens}

The commands use the trial of [get started](@/docs/getting-started.md). Leave it running, and type them in the
folder `consent-try`. A [token](@/docs/glossary.md#token) is the password of a program. The trial has one for the
telephone system and one for the recorder. Here come three more:

```sh
umask 077
consent-server token create --tokens tokens.toml --name website \
  --right stop > website.token
consent-server token create --tokens tokens.toml --name staff \
  --right resolve --right audit > staff.token
consent-server token create --tokens tokens.toml --name customers \
  --right contacts > customers.token
kill -HUP "$(cat server.pid)"
```

`umask 077` makes the new files readable for you alone, because `consent-client` refuses a token that others can read.
The last line tells the server to read the file of tokens again. It goes on running. If there is no file `server.pid`,
you started the server by hand: stop it with Ctrl-C, and start it again.

| Token | For | It may |
|---|---|---|
| `website` | Your web page, or a menu on the telephone | Stop a use, and report "that was not me" |
| `staff` | People who decide | Set and end a hold, close a dispute, read the lists |
| `customers` | The program with your customers | Put a person on file, and erase them |

One small script sends a request with any of them:

```sh
cat > as <<'END'
#!/bin/sh
# as NAME METHOD ADDRESS [JSON]: sends a request with the token of NAME
name=$1
shift
exec consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file "$name.token" "$@"
END
chmod +x as
./as staff GET /health
```

```text
{"ready":true}
```

## A call to work with

Two people, both say yes, and the call ends. The answer to a yes has a **reference**, ten digits for this line:

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "human"}]}' > call.json
jq -r .session call.json > call
./press 0 true > answer.json
./press 1 true > other.json
./phone POST "/v1/sessions/$(cat call)/end"
jq -r .reference answer.json > reference
cat reference
./may-i | jq -c '{allow, reasons}'
```

```text
{}
<ten digits>
{"allow":true,"reasons":null}
```

A real telephone system reads these digits to the caller. Without them, nobody can find the call later: the server does
not know who called.

## Stop the use

The caller has the ten digits and the day of the call. That is all they need, and they do not have to say who they are:

```sh
consent-client withdraw --url https://localhost:8445 --ca tls/ca.pem \
  --token-file website.token \
  --reference "$(cat reference)" --date "$(date -u +%F)"
```

```text
{"done":true,"reached":"conversation","second_copy":true}
```

- `done`: the stop counts from now on.
- `reached`: for what. `conversation` is this call. `person` is every call of somebody whom the server knows.
- `second_copy`: the stop is in the [stop log](@/docs/glossary.md#stop-log) too, so an old backup cannot undo it. If
  it is `false`, the stop counts all the same, but one of your staff has to look at the server.

The recorder gets a no at its next question:

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"withdrawn","party":0}]}
```

Party 1 did not take anything back. One is enough for a no, because in the trial everybody has to agree.

**The day is that of the call in UTC,** as `YYYY-MM-DD`. Near midnight it can be the day before or after. With wrong
digits or a wrong day the answer is this:

<!-- docs-test: stderr; exit 1 -->
```sh
consent-client withdraw --url https://localhost:8445 --ca tls/ca.pem \
  --token-file website.token \
  --reference "$(cat reference)" --date 2026-01-01
```

```text
consent-client: 404 unknown-reference: there is no call with this reference on this day
```

**While the call goes on,** no digits are needed. The telephone system reports a no, as with `./press 0 false`.

## Delete the call

The same command with `--delete`. It can be sent after a stop, or at once:

```sh
consent-client withdraw --url https://localhost:8445 --ca tls/ca.pem \
  --token-file website.token \
  --reference "$(cat reference)" --date "$(date -u +%F)" --delete
```

```text
{"done":true,"own_data":{"state":"removed"},"reached":"conversation","second_copy":true}
```

`own_data` is what became of the data in the server:

| `state` | What it means | What to do |
|---|---|---|
| `removed` | It is gone | Nothing |
| `later` with `not-over` | The call was not reported as over. It is removed within about ten minutes after its end | See that your telephone system [reports the end](@/docs/asking.md#8-the-call-ends) |
| `later` with `closed` | The server is [closed](@/docs/glossary.md#closed). It is removed after the release | [Look at the server](@/docs/restore.md) |
| `held` | It has to stay for now. `why` is `legal-hold`, `billing` or `dispute` | Tell the person, and see [below](#hold) |

In all of these cases the answer to "may I?" is no:

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, reasons}'
```

```text
{"allow":false,"reasons":[{"code":"deleted","detail":"somebody of this conversation asked for its deletion"}]}
```

**`deleted` tells the recorder to delete its files of this call.** So a recorder has to ask about a call again, also long
after it. [What a recorder does](@/docs/recorder.md) has the request for that.

Three things stay:

- **A short note that there was a yes:** the text, its version, the day, and codes. The codes serve to find it again for
  somebody who brings the ten digits or the number.
- **A yes for all calls,** if somebody gave one. It belongs to the person and not to this call. Then the answer has
  `"all_calls":"still-agreed"` and says how to take it back.
- **Your backups.** The server does not reach them. Delete them when you do not need them any more.

## Hold: do not delete this yet {#hold}

Sometimes a call has to stay, for example because of a lawsuit. Take a new call, and let one of your staff put it on
hold:

```sh
./phone POST /v1/sessions '{"parties": [{"kind": "human"}, {"kind": "machine"}]}' > call.json
jq -r .session call.json > call
./press 0 true > answer.json
./phone POST "/v1/sessions/$(cat call)/end"
./as staff POST "/v1/sessions/$(cat call)/hold" \
  '{"by": "Ann", "reason": "legal-hold", "note": "case 17"}'
```

```text
{}
{"held":true,"second_copy":true}
```

`reason` is `legal-hold`, `billing` or `dispute`. `by` says who decided. Whoever asks for the deletion hears the reason,
but not the note.

**A hold is no yes.** It only keeps the data. The recorder sees it beside every answer about this call:

```sh
./may-i | jq -c '{allow, held}'
```

```text
{"allow":true,"held":true}
```

`"held":true` means: delete nothing of this call, and hand nothing on. The caller agreed before, so `allow` is still true.

Now the caller asks for the deletion:

```sh
consent-client withdraw --url https://localhost:8445 --ca tls/ca.pem \
  --token-file website.token \
  --reference "$(jq -r .reference answer.json)" --date "$(date -u +%F)" --delete
```

```text
{"done":true,"own_data":{"state":"held","why":"legal-hold"},"reached":"conversation","second_copy":true}
```

The use stops at once. The data stay until the hold ends:

<!-- docs-test: exit 1 -->
```sh
./may-i | jq -c '{allow, held, reasons: [.reasons[].code]}'
```

```text
{"allow":false,"held":true,"reasons":["deleted"]}
```

### Look at the list each day

**No hold ends by itself.** So one of your staff should look at this list each day:

```sh
./as staff GET /v1/holds | jq
```

```text
{
  "count": 1,
  "holds": [
    {
      "by": "Ann",
      "kind": "hold",
      "note": "case 17",
      "reason": "legal-hold",
      "session": "ses_<letters>",
      "since": "<time>"
    }
  ],
  "unconfirmed": {
    "count": 1,
    "recordings": [
      {
        "day": "<day>",
        "place": "<letters>:<number>:ses_<letters>",
        "recorder": null,
        "session": "ses_<letters>",
        "state": "deleted"
      }
    ]
  }
}
```

It has the open [disputes](@/docs/disputes.md) too. The oldest is first. `unconfirmed` are calls whose files have to go, and
[nobody has said yet](@/docs/files.md#what-nobody-has-confirmed) that they are gone.

### End it

```sh
./as staff POST "/v1/sessions/$(cat call)/hold/end" \
  '{"by": "Ann", "note": "case closed"}'
```

```text
{"held":false,"second_copy":true}
```

The deletion that was asked for is not forgotten. Send it again, and the answer says what became of it:

```sh
consent-client withdraw --url https://localhost:8445 --ca tls/ca.pem \
  --token-file website.token \
  --reference "$(jq -r .reference answer.json)" --date "$(date -u +%F)" --delete
```

```text
{"done":true,"own_data":{"state":"removed"},"reached":"conversation","second_copy":true}
```

## On your own web page

Your web page sends the same as `POST /v1/withdrawals`, with `reference`, `call_date`, and `delete` if they want that.
Three things to know:

- **Send `client` too:** a word that stands for the visitor, for example a code made from their address. The server then
  counts wrong tries for each visitor: 10 in a minute, and 30 for the whole page. After that the answer is 429 for a
  while.
- **Keep the token on your server.** It must not be in the page that the browser loads.
- **Show what `own_data` says.** "Your data are deleted" is wrong when the answer is `later` or `held`.

## If it does not work

- [`404 unknown-reference`](@/docs/errors.md#unknown-reference): look at the ten digits and at the day.
- [`409 held`](@/docs/errors.md#held): the call is on hold already.
- [`401`](@/docs/errors.md#no-token): the server does not know the new tokens yet. Do
  `kill -HUP "$(cat server.pid)"` again.
- [`403 no-right`](@/docs/errors.md#no-right): this token may not do that. The table of tokens is above.

## Next

- [A person asks to be erased](@/docs/erase.md): when they mean all that you have about them, and not one call.
- ["That was not me"](@/docs/disputes.md): when somebody else said the yes.
