# Security policy

## Reporting a vulnerability

**Do not open a public issue for a security problem.**

Report it privately through
[GitHub's security advisories](https://github.com/NormB/consent-server/security/advisories/new):
on this repository, open the Security tab and choose "Report a vulnerability".
Include:

- what the problem is, and in which file or section
- how to reproduce it, or how an attack would go
- what an attacker could do with it
- a name or handle for the credit, if you want one

## Response

These are targets, not guarantees: the project has one maintainer.

| Stage | Target |
|---|---|
| Acknowledgment | 48 hours |
| Initial assessment | 7 days |
| Fix for a critical problem | 30 days |
| Public disclosure | After the fix is released |

## Supported versions

The newest release of each crate gets fixes, and nothing older. Reports about the
[design](docs/design.md), the [specification](docs/spec.md) and the code on `main` are
welcome too.

No independent audit of the project has been made.

## Scope

A report that somebody can do one of these, by the design or in the code, is in
scope:

- **Agree for somebody else** at a level that the design says is out of reach.
- **Get a yes** where the rules, or the lack of a record, ask for a no.
- **Use a yes longer** after a withdrawal than the specification allows.
- **Stop a withdrawal** or a dispute from counting, or undo one.
- **Learn who agreed to what**, or a person's contact, without the right to it.
- **Crash a program**, or make it use memory or time without limit, with input that
  it reads.

Out of scope, because they are known and documented in the
[design](docs/design.md#8-threats-and-what-remains):

- Somebody who holds another person's unlocked telephone.
- A person who was forced or tricked to agree.
- An operator, or somebody with all keys of an operator, who makes up a consent.
- Copies that left the operator before a withdrawal.
- Reports of scanners without a demonstrated effect.

## Verifying a release

[Checking a release](RELEASING.md#checking-a-release) has the commands.

## Disclosure

A fix is released first. The advisory is then published on GitHub, with credit to
the reporter unless they ask not to be named. It names the affected and the fixed
versions and the severity, and no details.

**Install the [latest release](https://github.com/NormB/consent-server/releases/latest). It
contains the current security fixes.**
