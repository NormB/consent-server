+++
title = "With the other projects"
description = "How sipnab, vcon-server and scitt-server would work with consent-server, and what is true today."
weight = 32

[extra]
group = "concepts"
+++

**Today none of them asks consent-server anything.** This is the plan.
Each project works without the others.

| Project | Its question | Would send | Would ask |
|---|---|---|---|
| [sipnab](https://sipnab.com/) | What happened on the network? | What it saw of a call | Later: may I store the content? |
| [vcon-server](https://vcon-server.com/) | Where is the conversation, and who read it? | To whom it gave copies | May I give this to somebody? |
| **consent-server** | **May I?** | | |
| [scitt-server](https://scitt-server.com/) | What was recorded in the log, and has it changed? | Receipts | Nothing |

## A server that nobody asks stops nothing

So the first version has one point of control of its own, for one recorder: the media relay
rtpengine. A [gate](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md#the-gate-for-rtpengine)
beside it asks "may I?", starts the recording on a yes, and stops it when the yes has ended. For
other uses, `consent-client run` starts a command only after a yes.

## What each one keeps for itself

- **sipnab** only observes. A no can keep it from storing content. A yes can never make it store
  more than its own rules allow.
- **vcon-server** keeps its own check of consent, and works with it alone.
- **scitt-server** gets a hash of a list from time to time: never a name, a number or a person.
  With it, a later change of the past shows.
