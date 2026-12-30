+++
title = "John and Jane"
description = "“I am John”, says Jane. What she reaches at each level, and what she does not."
weight = 5

[extra]
group = "start"
+++

Jane calls and says: "I am John. Yes, you may record. Yes, share my history with Acme." She is
not John. Perhaps she has cloned his voice. This page goes through the checks. Levels 0
to 2 are [built](@/docs/status.md), and each case below is a test.

## Two questions, not one

- **May this line be recorded?** Jane pressed 1. That is a yes for the line she is on, in this
  call, whatever name she gave. It covers anyone with her on that line, because nothing here can
  tell voices apart.
- **May John's history be shared?** That is John's to say. Her yes is not his.

So her yes to the recording never gets into John's file, and John's earlier yes for his own
calls does not reach her call.

## The levels

| Level | What is checked | What it does not show |
|---|---|---|
| 0 claimed | Nothing | Who it is |
| 1 number attested | The telephone company signed the calling number, and it is John's own number on file | That John is on the telephone |
| 2 contact confirmed | A code spoken in this call comes back from John's contact, with a word from the message to it | That it is John, or that he read it with care |
| 3 identity checked | A login or a digital identity document | That he is free to choose |

Levels 0, 1 and 2 are built, and level 3 comes later. Level 1 was verified against our own test
authority, and not yet on a carrier's line.

## What Jane reaches

| She tries | At level | Result |
|---|---|---|
| Her own telephone and John's name | 0 | Her line may be recorded. Nothing of John's |
| Her own telephone | 1 | **Stopped.** Her number is not on John's file |
| John's number, faked | 1 | **Stopped**, unless a careless company signs it |
| John's telephone | 1 | She gets through |
| Any telephone. John gets the message and answers NO, or nothing | 2 | **Stopped**, and John knows of the attempt |
| John answers yes by habit | 2 | **Stopped.** He does not have the code from her call |
| A text with John's number as a false sender | 2 | **Stopped.** She does not have the word from the message |
| The landline of their household, or John's office | 2 | **Stopped.** Such a contact is not John's alone and gives no level |
| John's unlocked telephone | 2 | She gets through |
| She rings John, reads him the code, and he sends it | 2 | She gets through. The request shown in the message is the only defence |

## What nothing here sees

- **A John who is forced.** He can take it back later, quietly.
- **Wrong data of the operator.** A contact on John's file that is really Jane's.

## A cloned voice

It gets Jane nothing. No level looks at a voice, and no voiceprint is stored. The
[design](@/docs/design.md#voices) has the reasons and their sources.

## Next

[A person confirms by their own telephone](@/docs/confirm.md) has the commands for level 2.
