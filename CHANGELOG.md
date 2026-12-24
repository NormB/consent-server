# Changelog

Changes that somebody who uses the project would notice. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions will
follow [Semantic Versioning](https://semver.org/). Each crate has its own
versions. An entry says what changed, then the effect, what to do, the limits and
where to read more. Version 0.0.1 of the crates holds the names and the first code:
there is no server yet.

## [Unreleased]

### Added

- **Website: a page lists the standards and drafts, each with its status.**
  - Effect: It says who wrote a document, whether it has expired, and what is used here. A weekly check reports what changed.
  - Docs: [Standards and drafts](https://consent-server.com/docs/standards/)

## [consent 0.0.1] - 2026-12-23

### Added

- **`consent`: the question "may I?" and its answer.**
  - Effect: `may_i` says yes only if everybody who has to agree has agreed, at the level that the rules ask for.
  - Limit: The caller gives it the records and says what was checked. It stores nothing and checks no signature.
  - Docs: [consent](crates/consent/README.md)

## [consent-client 0.0.1] - 2026-12-23

### Added

- **`consent-client`: how long a yes may be used.**
  - Effect: `HeldYes` counts from when the question was sent, so a yes ends in time after a withdrawal.
  - Limit: Nothing sends the question yet.
  - Docs: [consent-client](crates/consent-client/README.md)

## [consent-server 0.0.1] - 2026-12-23

### Added

- **`consent-server`: `check-rules` reads a file of rules.**
  - Effect: It says what each purpose asks for, and refuses what cannot work.
  - Limit: This is no server yet: it opens no port and stores nothing.
  - Docs: [The file of rules](crates/consent-server/README.md#the-file-of-rules)

[Unreleased]: https://github.com/NormB/consent-server/commits/main
