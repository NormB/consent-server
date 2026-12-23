# consent-server

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/lockup-dark.svg">
  <img src="assets/brand/lockup-light.svg" alt="consent-server" height="48">
</picture>

[![CI](https://github.com/NormB/consent-server/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/NormB/consent-server/actions/workflows/ci.yml)
[![OpenSSF Scorecard](https://api.securityscorecards.dev/projects/github.com/NormB/consent-server/badge)](https://scorecard.dev/viewer/?uri=github.com/NormB/consent-server)

Before a program records, uses, shares or keeps a conversation, it asks: "May I?"

**State: in design. There is no server yet, and nothing to install.** This repository
has the [design](docs/design.md), a [specification](docs/spec.md) with numbered rules,
and the first code: the model, the decision, and how long a yes may be used.

> [!IMPORTANT]
> **A yes from this project will not make a recording lawful.** It says that consent
> of the quality you asked for is on file. Which consent the law asks for, and whether
> consent is enough, depends on where you and the other people are. You are
> responsible for that. This is not legal advice.

## The question

The server will say yes only if everybody who has to agree has agreed to that use, it
was checked well enough who they are, and nobody has taken it back. If it does not
know, the answer is no.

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
| [`consent-client`](crates/consent-client/README.md) | How long a yes may be used. Nothing sends the question yet |
| [`consent-server`](crates/consent-server/README.md) | A command that checks a file of rules. No server |

What comes next:

1. **0.1:** the server with levels 0 and 2, withdrawal and dispute, and one recorder
   that really stops when the answer is no.
2. **0.2, directly after:** level 1, the check of the telephone companies' signatures
   (STIR/SHAKEN).

No dates are promised.

## What it will not be

- **Not a judge of the law.** No means that consent is not on file. It does not mean
  that the act is unlawful.
- **Not a register of other legal grounds.** Who has to record by law does not ask
  this server.
- **Not an identity provider**, a customer database or a marketing tool.
- **Not a lie detector.** It says how a claim was checked, never that somebody is
  honest.

## Documents

- [Design](docs/design.md): how it is meant to work, the threats, and what it cannot do
- [Specification](docs/spec.md): the exact rules for version 1, and which are built
- [Changelog](CHANGELOG.md)
- The same as a site: [consent-server.com](https://consent-server.com/)

## Building

The toolchain is pinned in `rust-toolchain.toml`.

```sh
cargo build
scripts/check-rust.sh   # format, clippy, documentation, tests
```

[CONTRIBUTING.md](CONTRIBUTING.md#setting-up) says which tools the checks need.

## Contributing

- A flaw in the design is the most useful thing to report now: in an issue, or,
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
