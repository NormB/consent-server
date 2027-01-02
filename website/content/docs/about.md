+++
title = "What it does, and what not"
description = "Who it is for, what you get, what it cannot do, and what it works with."
weight = 4

[extra]
group = "start"
+++

consent-server is for people who run a telephone system and want to record calls, or do something with the
recordings, only as far as the people in the call have agreed. It is one program with one database, on your
own machine.

## What you get

- **An answer before each use.** Yes or no, with the reason. "Probably" does not exist: if a rule, an answer or
  the server itself is missing, it is a no. There is no setting for the opposite.
- **A yes that ends.** A yes to a recording lasts 60 seconds, then the recorder asks again. For other uses a
  program asks before each one.
- **A yes for exactly one thing.** Whoever agrees to the recording has not agreed that you share it or train
  with it. Each [purpose](@/docs/glossary.md#purpose) has a yes of its own.
- **An easy way to stop.** Whoever says stop, or gives the ten digits that they heard in the call, ends its
  use. Nobody asks them who they are.
- **A yes of the right person.** "I am John" is a claim. For a use that needs John, John's own telephone or app
  has to confirm it. [John and Jane](@/docs/john-and-jane.md) goes through the ways to cheat.
- **A list of who was told yes.** If somebody says "that was not me", you see every program that relied on it.
- **Records that show a later change.** Each answer is signed, and one command checks all of them.

## What you have to build

The server hears nothing of a call by itself. **Your telephone system has to report it:** who is in the call, each
key that somebody presses, who joins or leaves, and the end. Each report is one HTTPS request with a little JSON.
There is no ready module for that yet. The scripts `phone` and `press` in
[what the script did](@/docs/by-hand.md#5-make-three-small-scripts) are examples of such requests, and [ask people, and report the answer](@/docs/asking.md) goes through all of them.

**Your recorder has to ask, and to obey.** [For rtpengine](@/docs/connect.md#rtpengine) a ready program does it. For
others you can start with [`consent-client run`](@/docs/recorder.md).

## You decide how many have to agree

`parties = "all"` is the default: everybody in the call. `parties = "one"` is for places where the consent of
one person is enough. A no of anybody still counts. Which of the two is right for you is a question of the law
where you and the other people are, and the server does not guess it.

## What it cannot do

- **Stop a recorder that does not ask.** The recording needs a program that asks and obeys. There is
  [one for rtpengine](@/docs/connect.md#rtpengine),
  and `consent-client run` starts any other command only after a yes.
- **Call back copies.** After a no, nobody who asks gets a yes. What was handed on before is out of reach.
- **Decide about what was recorded before a no.** Keep it or delete it: that is a question of the law and of your own
  rules. [More about it](@/docs/getting-started.md#before-the-no).
- **Tell who is speaking.** It does not compare voices, because voices can be copied. Several people on one
  line are one line.
- **Tell if somebody was free to choose.** It keeps which text was played, not whether it was fair.
- **Judge the law.** A no means that consent is not on file. It does not mean that the act is unlawful.
  Whoever has to record by law must not make that depend on this server.
- **Go on without the server.** If it is down, every answer is a no, and recordings end within their 60 seconds.

## What it works with

| You have | Today |
|---|---|
| rtpengine, with Kamailio or OpenSIPS | The gate starts and stops the recording. The guides for [Kamailio](@/docs/kamailio.md) and [OpenSIPS](@/docs/opensips.md) have the configuration. They were tried with test calls, not yet with real telephones |
| rtpengine, with another SIP proxy | The gate starts and stops the recording. Your proxy has to report the call and the keys: there is no ready module for that |
| Asterisk | [The guide](@/docs/asterisk.md) has the dial plan. It asks both people, and Asterisk records while there is a yes. It was tried with test calls, not yet with real telephones |
| A voice bot, with LiveKit Agents or your own | [The guide](@/docs/voice-bots.md) has a file for Python that asks, and that lets the voice through only while there is a yes. It was tried with a local LiveKit server, not yet with a real telephone |
| FreeSWITCH or another PBX | Your dial plan can send the reports, and start a recorder with `consent-client run`. There is no tried guide yet, but [a script to begin with](@/docs/connect.md) |
| A program of your own | It sends JSON over HTTPS, or uses the library for Rust |
| sipnab, vcon-server, scitt-server | None of them asks this server yet. [With the other projects](@/docs/other-projects.md) has the plan |

[Status](@/docs/status.md) has the list of what is built and what is not.

## Next

- [Get started](@/docs/getting-started.md): play a call on your own machine.
- [What a yes means](@/docs/what-a-yes-means.md): what stays your responsibility.
