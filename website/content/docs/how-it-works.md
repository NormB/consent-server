+++
title = "How it works"
description = "One call from the first word to the last copy."
weight = 3

[extra]
group = "start"
+++

This page follows one call. [Ask people](@/docs/asking.md) and [what a recorder does](@/docs/recorder.md) have the
commands for the call itself. The [glossary](@/docs/glossary.md) explains the words, and
[status](@/docs/status.md) says what is not built yet.

## Before the call

The operator writes down a rule for each use:

```toml
version = 1

[purpose.record]
about = "participant"

[purpose.share]
about = "person"
```

Recording needs the yes of whoever is on the line. Sharing needs that of a known person,
confirmed through their own contact. A use that is not in the file is never allowed. How many
people have to agree is a setting too, `parties`: all of them unless you say `"one"`.

## The call

1. **Somebody calls.** The switchboard tells the server who is on the line: people, programs,
   or not known.
2. **The text is played:** "May we record this call? You and anyone with you on this line. Press
   1 for yes." The caller presses 1. The server files the yes, with the version of the text.
3. **The recorder asks: may I?** Yes, for 60 seconds. Only now does the recording begin.
4. **It asks again** before the time is over, as long as the call lasts.
5. **A colleague joins.** By default everybody has to agree, so the answer is no until the
   colleague has. The recording stops and begins again. With `parties = "one"` it goes on, unless
   the colleague says no.
6. **The caller says stop.** The recording stops, and each later question gets a no.

## After the call

- The caller has a **reference**, ten digits that were spoken in the call. With it, they can stop
  the use of this conversation, and have it deleted, without saying who they are.
  [The commands](@/docs/stop.md).
- Somebody wants to **share** the recording with another company. This is about a person, so the
  known contact of that person is asked first. The [case of John and Jane](@/docs/john-and-jane.md)
  shows why.
- **"That was not me."** All use stops, and the operator gets the list of programs that were told
  yes. [What your staff does then](@/docs/disputes.md).

## If the server is down

A yes that a program holds lives to its end. Then the answer is no, and the recording stops.
There is no setting to go on. Whoever has to record by law must not depend on this server.
