+++
title = "Documentation"
description = "How to try consent-server, what it does, and the exact rules."
sort_by = "weight"
template = "section.html"
page_template = "page.html"
+++

These pages are for people who run a telephone system and want to ask before they record. You need to know a
terminal and a configuration file, and nothing about consent or its laws.

**Begin with [get started](@/docs/getting-started.md).** It plays a call on your own machine, and
[what the script did](@/docs/by-hand.md) has the same step by step. If a message stops
you, look into [when something goes wrong](@/docs/errors.md), and for a word into the
[glossary](@/docs/glossary.md).

**For real calls** you need three things: [ask people, and report the answer](@/docs/asking.md),
[a recorder that asks and stops](@/docs/recorder.md), and [your telephone system](@/docs/connect.md).
There are whole guides for [Asterisk](@/docs/asterisk.md), and for [Kamailio](@/docs/kamailio.md) and
[OpenSIPS](@/docs/opensips.md) with rtpengine. If you build a [voice bot](@/docs/voice-bots.md), begin there.

**When somebody wants out:** [stop, delete, hold](@/docs/stop.md), ["that was not me"](@/docs/disputes.md), and
[a person asks to be erased](@/docs/erase.md). **When it is not sure who is on the line:**
[a person confirms by their own telephone](@/docs/confirm.md).

**For a server that stays:** [install](@/docs/install.md), [run it as a service](@/docs/service.md) or
[in a container](@/docs/container.md), [certificates and keys](@/docs/tls.md),
[tokens and rights](@/docs/tokens.md), [rules](@/docs/rules.md), and [backup and restore](@/docs/restore.md).

Do you have a server already? Then read [update to 0.5](@/docs/update-0-5.md), and from 0.3 also [update to 0.4](@/docs/update.md).

**To look something up:** [all requests](@/docs/requests.md), [all error codes](@/docs/codes.md), and
[commands and options](@/docs/commands.md).
