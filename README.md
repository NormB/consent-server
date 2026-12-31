# consent-server

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/lockup-dark.svg">
  <img src="assets/brand/lockup-light.svg" alt="consent-server" height="48">
</picture>

[![CI](https://github.com/NormB/consent-server/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/NormB/consent-server/actions/workflows/ci.yml)
[![OpenSSF Scorecard](https://api.securityscorecards.dev/projects/github.com/NormB/consent-server/badge)](https://scorecard.dev/viewer/?uri=github.com/NormB/consent-server)

Before a program records, uses, shares or keeps a conversation, it asks: "May I?"

**State: first version.** The server, a client, and a gate that lets the media relay
rtpengine record only while there is a yes. It is new, and no independent audit has been
made.

```bash
cargo install --locked consent-server
cargo install --locked consent-client
```

install the newest versions from [crates.io](https://crates.io/crates/consent-server). It needs Rust
1.89 or later and a C compiler. From 0.4.2 on, each [release](https://github.com/NormB/consent-server/releases)
also has programs that need no compiler, for Linux on x86_64 and aarch64: archives and Debian packages.
The server is a container image too, `ghcr.io/normb/consent-server`.
[Without a compiler](crates/consent-server/README.md#without-a-compiler) has the steps. [Get started](https://consent-server.com/docs/getting-started/)
plays a call on your own machine, without a telephone system.

> [!IMPORTANT]
> **A yes from this project will not make a recording lawful.** It says that consent
> of the quality you asked for is on file. Which consent the law asks for, and whether
> consent is enough, depends on where you and the other people are. You are
> responsible for that. This is not legal advice.

## The question

The server says yes only if enough of the people in the call have agreed: all of them,
or just one where the law asks for no more and you have set it so. It must also have
been checked well enough who they are, and nobody may have said no or taken it back.
If it does not know, the answer is no.

How many have to agree is a setting for each purpose. `parties = "all"` is the
default. `parties = "one"` is for places where the consent of one person is enough.
You choose: the server does not guess the law.

**"I am John", says Jane.** Two things are kept apart: *the line* and *the person
John*. Jane can agree that the line she is on is recorded. She cannot agree for John
unless John's own contact confirms it:

| Level | What is checked | What stays possible |
|---|---|---|
| 0 | Nothing: she says so | Her yes counts for this line in this call, never as John's |
| 1 | The telephone company signed the number, and it is John's own number on file | She has John's telephone, or a careless company signs |
| 2 | John's telephone or app, known before the call, was shown the request and sent back a code from this call | She has John's unlocked telephone, or talks him into it |
| 3 | A login or a digital identity document | She can unlock that too, or John is forced |

The operator sets the level for each use. The defaults are 0 for recording and 2 for
sharing, training and keeping. Voices can be cloned, so a voice that sounds like John
never counts.

## What is built

| Part | Today |
|---|---|
| [`consent`](crates/consent/README.md) | The model and the decision, without network, files or clock |
| [`consent-client`](crates/consent-client/README.md) | A command and a library that ask, and the [gate for rtpengine](crates/consent-client/README.md#the-gate-for-rtpengine) |
| [`consent-server`](crates/consent-server/README.md) | The server, with levels 0, 1 and 2: one program and one SQLite file |

Connections need a post-quantum key exchange (ML-KEM, FIPS 203), and each record is signed
with ML-DSA (FIPS 204). [Status](https://consent-server.com/docs/status/) says what is not
built.

**Signed numbers (STIR/SHAKEN) were verified against our own test authority, and not yet on
a carrier's line.**

## What it is not

- **Not a judge of the law.** No means that consent is not on file. It does not mean
  that the act is unlawful.
- **Not a register of other legal grounds.** Who has to record by law does not ask
  this server. What you keep of call data for an invoice can be named beside a no, and
  the server does not judge it.
- **Not an identity provider**, a customer database or a marketing tool.
- **Not a lie detector.** It says how a claim was checked, never that somebody is
  honest.

## Documents

- [Design](docs/design.md): how it works and why, the threats, and what it cannot do
- [Specification](docs/spec.md): the exact rules for version 1, each with its test
- [Changelog](CHANGELOG.md)
- The same as a site: [consent-server.com](https://consent-server.com/)

## Standards and drafts

Resources, and no endorsement. A draft is work in progress and no standard, and an expired one
has no standing at all. This project is not affiliated with the IETF or the authors.
[Standards and drafts](https://consent-server.com/docs/standards/) says what each one says
and what is used here, with the RFCs and the other standards.

<!-- Made from website/data/standards.toml by scripts/standards.py write. -->

Compared with the sources on 23 December 2026.

| Status | Document | Date |
|---|---|---|
| Individual draft | [vCon Lawful Basis](https://datatracker.ietf.org/doc/draft-howe-vcon-lawful-basis/03/), `draft-howe-vcon-lawful-basis-03` | 1 December 2026 |
| **EXPIRED** | [Voice Conversation (vCon) Consent Attachment](https://datatracker.ietf.org/doc/draft-howe-vcon-consent/00/), `draft-howe-vcon-consent-00` | 21 July 2025 |
| **EXPIRED** | [Voice Conversation (vCon) Consent Attachment](https://datatracker.ietf.org/doc/draft-vcon-consent/00/), `draft-vcon-consent-00` | 7 July 2025 |
| Individual draft | [vCon Lifecycle Management using SCITT](https://datatracker.ietf.org/doc/draft-howe-vcon-lifecycle/02/), `draft-howe-vcon-lifecycle-02` | 1 November 2026 |
| Working group draft | [Privacy Primer for vCon Developers](https://datatracker.ietf.org/doc/draft-ietf-vcon-privacy-primer/02/), `draft-ietf-vcon-privacy-primer-02` | 1 November 2026 |
| Working group draft | [The JSON format for vCon - Conversation Data Container](https://datatracker.ietf.org/doc/draft-ietf-vcon-vcon-core/05/), `draft-ietf-vcon-vcon-core-05` | 31 October 2026 |
| Working group draft | [The vCon - Conversation Data Container - Overview](https://datatracker.ietf.org/doc/draft-ietf-vcon-overview/02/), `draft-ietf-vcon-overview-02` | 1 October 2026 |
| **EXPIRED** | [vCon Extension for SIP Signaling and STIR/SHAKEN Data](https://datatracker.ietf.org/doc/draft-howe-vcon-sip-signaling/00/), `draft-howe-vcon-sip-signaling-00` | 4 April 2026 |
| Working group draft | [The JSON vCon - Contact Center Extension](https://datatracker.ietf.org/doc/draft-ietf-vcon-cc-extension/02/), `draft-ietf-vcon-cc-extension-02` | 1 July 2026 |
| Individual draft | [Use Cases and Requirements for Redaction in VCON](https://datatracker.ietf.org/doc/draft-rosenberg-vcon-redaction/00/), `draft-rosenberg-vcon-redaction-00` | 29 September 2026 |
| **EXPIRED** | [vCon Agent Session](https://datatracker.ietf.org/doc/draft-howe-vcon-agent-session/00/), `draft-howe-vcon-agent-session-00` | 20 May 2026 |
| Individual draft | [Consent Receipt Binding for Task-Scoped Authorization](https://datatracker.ietf.org/doc/draft-zeng-osap-consent-receipts/00/), `draft-zeng-osap-consent-receipts-00` | 21 November 2026 |
| **EXPIRED** | [Using SIP Event Package and CONSENT Request for Media Recording](https://datatracker.ietf.org/doc/draft-wu-sipping-media-recording/00/), `draft-wu-sipping-media-recording-00` | 12 June 2006 |
| **EXPIRED** | [The Session Initiation Protocol (SIP) CONSENT Method](https://datatracker.ietf.org/doc/draft-camarillo-sip-consent-method/00/), `draft-camarillo-sip-consent-method-00` | 1 March 2006 |
| Working group draft | [Personal Assertion Token (PASSporT) Extension for Signature-based Handling of Asserted information using toKENs (SHAKEN)](https://datatracker.ietf.org/doc/draft-ietf-stir-8588bis/04/), `draft-ietf-stir-8588bis-04` | 17 December 2026 |
| Individual draft | [Post-Quantum Readiness and Cryptographic Agility for PASSporT](https://datatracker.ietf.org/doc/draft-peterson-stir-pq-agility/00/), `draft-peterson-stir-pq-agility-00` | 10 December 2026 |

<!-- End of the table. -->

## Building

The toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo build
scripts/check-rust.sh        # format, clippy, documentation, tests
scripts/check-rtpengine.sh   # the gate with a real rtpengine, in a container
```

[CONTRIBUTING.md](CONTRIBUTING.md#setting-up) says which tools the checks need.

## Contributing

- A flaw in the design or in the server is the most useful thing to report now: in an issue, or,
  if it is a security problem, as [SECURITY.md](SECURITY.md) describes.
- [CONTRIBUTING.md](CONTRIBUTING.md) says how to propose a change. Every commit
  is signed and carries a DCO sign-off.
- [GOVERNANCE.md](GOVERNANCE.md) says who decides, and
  [MAINTAINERS.md](MAINTAINERS.md) lists the maintainers.
- [AI_POLICY.md](AI_POLICY.md) says how AI coding agents take part in the work,
  and which gates every change passes.

## Related projects

- [sipnab](https://sipnab.com/) reads SIP calls: what happened on the network?
- [vcon-server](https://vcon-server.com/) stores conversation records, encrypted: where
  is the conversation, and who read it?
- [scitt-server](https://scitt-server.com/) is a log that can only grow: what was
  recorded, and has it changed?

consent-server is designed to work with them, and none of them asks it anything yet.
The design does not need them.

## Support the project

[![Sponsor](https://img.shields.io/badge/Sponsor-%E2%9D%A4-db61a2?logo=githubsponsors&logoColor=white)](https://github.com/sponsors/NormB)

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT License](LICENSE-MIT)

at your option.
