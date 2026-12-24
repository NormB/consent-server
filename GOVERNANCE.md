# Governance

## Who does what

| Role | Who | What they do |
|---|---|---|
| Maintainer | The accounts in [MAINTAINERS.md](MAINTAINERS.md): today one | Decides what is built and by which rules changes are merged, handles security reports, enforces the [Code of Conduct](CODE_OF_CONDUCT.md) |
| Committer | Nobody besides the maintainer today | Merges reviewed pull requests |
| Contributor | Anyone whose pull request is merged | Follows [CONTRIBUTING.md](CONTRIBUTING.md): the test first, the hooks turned on, each commit signed and signed off |

Anyone may open an issue or a pull request.

## Becoming a committer

A contributor with several merged pull requests may ask for it in an issue. The
maintainer decides. [Getting commit access](MAINTAINERS.md#getting-commit-access)
has the conditions.

## How decisions are made

- A change is a pull request against `main`.
- A change to the design, a new crate or a change to what a yes needs starts as an
  issue.
- While there is one maintainer, the maintainer decides, in the open, on the
  issue or the pull request.

## Relation to the IETF

The design uses what working groups of the IETF publish, above all on vCon, STIR
and SCITT. The project is independent: not a product, a reference implementation or
a statement of the IETF.

## If the maintainer is not available

These are facts about the project as it is, not plans:

- There is one maintainer and no named successor.
- The code is under the [MIT](LICENSE-MIT) and [Apache 2.0](LICENSE-APACHE)
  licenses, so anyone may fork it and continue without asking.
- What is public is in three places, all under the maintainer's accounts: the
  [repository](https://github.com/NormB/consent-server), the site
  [consent-server.com](https://consent-server.com/), from GitHub Pages, and the crates
  on crates.io.

## Changing this document

By pull request, like any other file.
