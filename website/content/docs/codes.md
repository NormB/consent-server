+++
title = "All error codes"
description = "Every code that a request can get, what it means, and what to do."
weight = 42

[extra]
group = "reference"
+++

If a request is refused, the answer has a status from 400 on, and a fixed word in `code`. `consent-client` prints both, as in
`409 late`. Your program should look at `code`, because the text in `detail` can change.

**The messages of your first hour,** with a command that causes each, are on [when something goes wrong](@/docs/errors.md). A no is
no error: its [reasons](@/docs/errors.md#reasons) are there too.

## Three rules for a program

1. **An error is never a yes.** Do not begin, and stop at the end of the time that you still have.
2. **A no and a stop can count although the answer is an error.** The server files them if it can read who said no to what.
   Then the answer has `records` or `reached` beside `code`.
3. **Send the same request again only after `no-body`, 429, 500, 502 and 503.** After any other one it would be refused again.

## Who are you?

| Code and status | What it means | What to do |
|---|---|---|
| <code id="no-token">no-token</code> 401 | The server does not know this token | [Make one, or reload](@/docs/tokens.md) |
| <code id="no-right">no-right</code> 403 | The token may not do this | Take [the right one](@/docs/tokens.md#which-rights-do-i-give) |

## The request is wrong

| Code and status | What it means | What to do |
|---|---|---|
| <code id="bad-request">bad-request</code> 400 | It is no JSON, a member is missing, or one is not known | The text names it, and what can stand there |
| <code id="no-body">no-body</code> 400 | The request did not arrive whole | Send it again |
| <code id="too-long">too-long</code> 413 | The body has more than 64 KiB | Send less |
| <code id="not-found">not-found</code> 404 | There is no such address, or not with this method | Compare it with [the list](@/docs/requests.md#the-list) |
| <code id="bad-name">bad-name</code> 400 | A name or a text is empty, too long, or has more than one line | The text says which, and how long it may be |
| <code id="bad-number">bad-number</code> 400 | A number has to begin with `+` and the code of the country | Write `+12025550123` |
| <code id="bad-time">bad-time</code> 400 | This is no time or no day | Write `2027-01-31T14:02:31Z` or `2027-01-31` |
| <code id="bad-purpose">bad-purpose</code> 400 | This is no name for a use | Take one from your rules |
| <code id="bad-recipient">bad-recipient</code> 400 | A recipient is one word, such as `acme` | Take the word from your rules |
| <code id="bad-days">bad-days</code> 400 | A yes lasts 1 to 365 days | Change `days` |
| <code id="bad-person">bad-person</code> 400 | The id of a person has 1 to 64 letters, digits, `_`, `.` and `-` | Take another id |
| <code id="twice">twice</code> 400 | A contact is there twice | Send it once |
| <code id="bad-key">bad-key</code> 400 | The `key` of the report is too short, is made from the Call-ID, or has no Call-ID beside it | [Take a random one](@/docs/requests.md#new-session) |
| <code id="too-many">too-many</code> 400, 409 | More than 64 lines, 16 Call-IDs, 16 contacts or 8 `Identity` headers. 409: line 65 stands for all who came later | Send fewer. For a call with more than 64 lines each answer is no |

## It is not there

| Code and status | What it means | What to do |
|---|---|---|
| <code id="unknown-session">unknown-session</code> 404 | There is no call with this name. It is too old, or from before a restore | It is no yes. Report the call anew, if it still goes on |
| <code id="unknown-party">unknown-party</code> 404 | The call has no line with this number | Count from 0 |
| <code id="unknown-person">unknown-person</code> 404 | This person is not on file, or was erased | Put them on file, or leave `taken_for` out |
| <code id="unknown-reference">unknown-reference</code> 404 | No call has these ten digits on this day | [Look at the day too](@/docs/errors.md#unknown-reference) |
| <code id="unknown-decision">unknown-decision</code> 404 | There is no such answer to renew | Ask a new question |
| <code id="unknown-confirmation">unknown-confirmation</code> 404 | There is no such confirmation in this call | Compare both names |
| <code id="unknown-dispute">unknown-dispute</code> 404 | There is no such dispute | Look into `GET /v1/holds` |
| <code id="unknown-objection">unknown-objection</code> 404 | There is no such objection | Compare the name |

## A yes that is not taken

| Code and status | What it means | What to do |
|---|---|---|
| <code id="late">late</code> 409 | The yes, or the call with a signed number, was more than 10 seconds before or after now | [Look at both clocks](@/docs/errors.md#late), and ask again |
| <code id="said-before">said-before</code> 409 | There is a no that was said later, or nearly at the same time | [Ask again](@/docs/errors.md#said-before) |
| <code id="not-in-text">not-in-text</code> 409 | The text that was played does not ask for this use | [Correct the rules or the text](@/docs/errors.md#not-in-text) |
| <code id="purpose-not-configured">purpose-not-configured</code> 400 | There is no rule for this use | [Add one](@/docs/rules.md), if you want to allow it |
| <code id="not-a-person">not-a-person</code> 409 | The line is that of a program, or nobody said that it is a person | [Say who it is](@/docs/asking.md#7-a-person-or-a-program) |
| <code id="left">left</code> 409 | This line has left the call | Whoever comes back is a new line |
| <code id="session-ended">session-ended</code> 409 | The call is over | Ask in the next call |
| <code id="not-linked">not-linked</code> 409 | A yes for all calls needs a line that is surely this person's | [Let them confirm it](@/docs/confirm.md) |
| <code id="not-staff">not-staff</code> 409 | This person is not marked as staff, or not logged in on this line | Put them on file with `"staff": true` |
| <code id="key-used">key-used</code> 409 | The `key` of this report has begun a call already, and this is not the same report within a minute, or somebody named the call since | [A new key](@/docs/requests.md#new-session) for each call |
| <code id="known">known</code> 409 | It was said already who is on this line | Nothing. It cannot be changed |

## Ask a person by a message

| Code and status | What it means | What to do |
|---|---|---|
| <code id="no-operator">no-operator</code> 409 | The rules do not say who asks | Write `operator` into [the rules](@/docs/rules.md) |
| <code id="no-messages">no-messages</code> 409 | The server has no program for messages | Start it with `--message-command` |
| <code id="no-person">no-person</code> 400, 409 | Nobody said for whom this line is taken | Report `taken_for` |
| <code id="no-contact">no-contact</code> 409 | No contact of this person counts | [Four reasons](@/docs/confirm.md#if-it-does-not-work) |
| <code id="bad-items">bad-items</code> 400 | There are 1 to 8 uses in one message | Change `items`, or send `"link": true` |
| <code id="bad-channel">bad-channel</code> 400 | Only `new-call` can be chosen | Leave `channel` out |
| <code id="too-old">too-old</code> 409 | The call is so old that its numbers were removed | Nothing can be confirmed for it any more |
| <code id="too-many-messages">too-many-messages</code> 429 | This person got 3 messages in the last hour | Wait |
| <code id="message-not-sent">message-not-sent</code> 502 | Your message program did not take the message | Look into the log of the server |
| <code id="no-trust-list">no-trust-list</code> 409 | The server does not check signed numbers | Start it with `--stir-trust` |

## Stops, holds and disputes

| Code and status | What it means | What to do |
|---|---|---|
| <code id="bad-withdrawal">bad-withdrawal</code> 400 | A stop needs `session` and `party`, or `reference` and `call_date`. A deletion needs the reference | If `reached` is there, the stop counts. Send the deletion with the reference |
| <code id="bad-objection">bad-objection</code> 400 | An objection needs the same | Send it again |
| <code id="too-many-tries">too-many-tries</code> 429 | Too many wrong references | Wait a minute. [Send `client`](@/docs/stop.md#on-your-own-web-page) |
| <code id="held">held</code> 409 | The call is on hold already, or a hold stops an erasure | [End the hold](@/docs/stop.md#hold) |
| <code id="not-held">not-held</code> 409 | The call is not on hold | Nothing |
| <code id="removed">removed</code> 409 | The data of this call were removed already | Nothing |
| <code id="no-calls">no-calls</code> 400 | It was somebody else: in which calls? | Send `calls` |
| <code id="which-lines">which-lines</code> 409 | Two lines of a call have the same name | [Send `lines`](@/docs/disputes.md#more-than-one-line-has-the-name) |
| <code id="bad-lines">bad-lines</code> 400 | One of the `lines` does not have this name, or its call is not in `calls` | Look into the dispute |
| <code id="changed">changed</code> 409 | Something else came for this recording since the entry of the list | [Read the list again](@/docs/requests.md#changes) |
| <code id="bad-place">bad-place</code> 400 | This place is none that the list gave | Send it back as it came |
| <code id="not-yours">not-yours</code> 403 | The token is for another recorder, or for none | [Make one with `--recorder`](@/docs/files.md#set-it-up) |
| <code id="closed">closed</code> 409 | This dispute was closed before | Nothing |
| <code id="overruled">overruled</code> 409 | This objection was overruled before | Nothing |

## The server itself

| Code and status | What it means | What to do |
|---|---|---|
| <code id="not-ready">not-ready</code> 503 | The server is [closed](@/docs/glossary.md#closed). A no and a stop count all the same | [One of your staff has to look](@/docs/restore.md). Then send it again. An answer without `second_copy` kept nothing: then send a no again too |
| <code id="no-name">no-name</code> 409 | The server has no name, and a recorder could not tell it from a copy | [Start it with `--name`](@/docs/files.md#set-it-up) |
| <code id="not-closed">not-closed</code> 409 | The server is open, and needs no release | Nothing |
| <code id="which-database">which-database</code> 409 | A release without a good stop log has to say which database this is | [Read this first](@/docs/restore.md) |
| <code id="older-database">older-database</code> 409 | You said `current`, but the database is older than what is known | [Read this first](@/docs/restore.md) |
| <code id="two-stories">two-stories</code> 409 | The database and the stop log contradict each other. Nothing was done | [Copy the database, and send the numbers back](@/docs/two-stories.md) |
| <code id="ask-again">ask-again</code> 409 | A release took this person off file. The call is no for good | [Put them on file again](@/docs/two-stories.md#3-put-your-people-on-file-again). The line gets the name then |
| <code id="unread-acts">unread-acts</code> 409 | Some stops can be read in no copy | Look for a better copy. If there is none, name the numbers in `give_up` |
| <code id="storage-failed">storage-failed</code> 500 | The disk or the database failed | Look into the log. Is the disk full? |
| <code id="failed">failed</code> 500 | The server could not finish this request | Look into the log |

## Next

- [All requests](@/docs/requests.md): what each one needs.
- [When something goes wrong](@/docs/errors.md): messages before the server runs, and of the connection.
