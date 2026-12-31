# Contributing to consent-server

The project is young, and much can still change. The most useful
contribution today is a flaw found in the [design](docs/design.md) or the server: a way in which
somebody could agree for another person, or in which a no would not hold. Code is
welcome too; for anything larger than a small fix, open an issue first, so
that the discussion comes before the work.

Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).
[GOVERNANCE.md](GOVERNANCE.md) says who decides what.

A security problem never goes in an issue: see [SECURITY.md](SECURITY.md).

## Setting up

You need git, Python 3 and [rustup](https://rustup.rs/), on Linux or another
Unix. Turn on the commit hooks and install the tools the checks use:

```sh
git config core.hooksPath .githooks
scripts/tools.sh ~/.local/bin actionlint cargo-deny cargo-nextest gitleaks lychee typos zizmor
```

`scripts/tools.sh` has binaries for Linux on x86_64 and aarch64, each checked
against a SHA-256 in that file. Elsewhere, install the same versions another
way. The hooks leave out a check whose tool is missing and say so; CI runs
all of them.

## Making a change

1. Write the test first, run it, and read why it fails.
2. Make the change.
3. Run what CI runs:

   ```sh
   scripts/check-repo.sh   # text, secrets, spelling, links, scripts, workflows
   scripts/check-rust.sh   # format, clippy, documentation, tests, oldest Rust, cargo-deny
   scripts/check-rtpengine.sh   # the gate with a real rtpengine; needs Docker
   ```

   For a change to `packaging/`, or to how the programs are built, run
   `scripts/programs.py build consent-server`, the same with `consent-client`, and
   `scripts/try-programs.sh archives`. They need Docker and `dpkg-deb`. The workflow
   "Programs" also tests the container image and the Debian packages.
4. If somebody who uses the project would notice the change, add an
   [entry](#changelog-entries) under `[Unreleased]` in
   [CHANGELOG.md](CHANGELOG.md).
5. Commit with a signature and a sign-off (below).
6. Run `scripts/before-pr.sh`. It runs the checks of a pull request on your machine, as far
   as the change can break them, and says what failed. For a change to the source of a
   crate it also changes your lines one place at a time, and fails when no test notices
   (`scripts/mutants.sh`). That needs `cargo-mutants`; on aarch64,
   `cargo install --locked cargo-mutants@27.1.0` builds it.
7. Open a pull request against `main`. The owner pushes with `scripts/before-pr.sh --push`
   before that. It leaves a record on the commit, and GitHub does not run the same again.

A pull request is merged as one commit, whose message is the title and text of
the pull request. Say there what changed and why.

### What runs when

| When | What |
|---|---|
| Before a pull request | `scripts/before-pr.sh`, on the machine of the author: the same, and whether a test notices a fault in the changed lines |
| Each change of a pull request | What the change can break. The gate with rtpengine and the commands of the docs run if their files changed. For the owner's: the sign-offs, the text and the record of `scripts/before-pr.sh --push`, without which it fails |
| After the merge | Nothing a second time, if the checks passed on the very same tree. Otherwise `repository` and `rust` |
| Every night on `main` | All of it, 500 random restores of a backup, and each sequence of up to three answers (`CONSENT_LENGTH=3`, without it two) |
| A release | A build of the crate. It needs a tree whose checks passed on x86_64, on the owner's machine or on GitHub, and green nightly runs |

A step that is new in a workflow has to be in `scripts/before-pr.sh` too, or
`scripts/test_before_pr.py` fails. `scripts/proven_tree.py` says when a tree counts as checked. What it cannot read counts as
not checked. A nightly workflow also runs by hand: `gh workflow run ci.yml --ref main`.

What the reviewer looks for:

- Each change of behavior has a test that fails without it.
- A function that is there already is used, not written again. `scripts/check_duplicates.py`
  finds copies; those that stay are in `scripts/duplicates.txt`.
- Each rule in [docs/spec.md](docs/spec.md) that is marked as built names its test.
- What is unknown, missing or unclear ends in a no.
- `unsafe` code is refused, and clippy's pedantic lints pass.
- `crates/consent` only computes. Its `clippy.toml` refuses files, network, clock and programs there.
- Comments and documentation say what the code does now, in plain words.
- A claim about a standard names the document and the section.

## Fuzzing

`fuzz/` has a target for each reader of what others send: the `Identity` headers of a
call and the certificates that they name, the lists of the policy administrator, the
answers of rtpengine, recordings, the stop log, receipts and the answers of contacts. It
is no part of the workspace, and needs `cargo-fuzz` and the nightly Rust in
`fuzz/rust-toolchain.toml`:

```sh
scripts/fuzz.sh list
scripts/fuzz.sh run identity 60   # one target, for a minute
```

CI runs all of them for five minutes when a pull request of somebody else than the owner
changes what they read, and for an hour each night. For the owner's, `scripts/before-pr.sh`
runs each for half a minute. No target reads the requests over HTTPS, the files of rules and
tokens, the database, or the answers that `consent-client` gets from the server.

An input that crashes a target may show a fault that an attacker can use. Report it as
[SECURITY.md](SECURITY.md) says, and not in a pull request.

## Changelog entries

An entry is an outline for somebody who decides whether to take a new version:

```markdown
### Added

- **`consent-server`: `check-rules` reads a file of rules.**
  - Effect: It says what each purpose asks for, and refuses what cannot work.
  - Do: Nothing.
  - Limit: No server uses the file yet.
  - Docs: [The file of rules](crates/consent-server/README.md#the-file-of-rules)
```

- An entry says what the program does now. A release with security fixes has the sentence
  "This release contains security fixes. Install it." before its first heading, and nothing more about them.
- The lead is one bold sentence of at most 15 words, and names the crate.
- The labels are `Effect`, `Do`, `Limit` and `Docs`, each at most once,
  with at most 25 words. `Effect` is always there.
- The headings are `Added`, `Changed`, `Deprecated`, `Removed`, `Fixed` and
  `Security`.

`scripts/check_changelog.py` checks this.

## The website

`website/` holds the site consent-server.com, built with
[Zola](https://www.getzola.org/). The guides and the reference are in
`website/content/docs/`. The pages for the specification, the design and the
changelog are made from `docs/` and `CHANGELOG.md`, so change them there. To build and
check it, then look at it:

```sh
scripts/tools.sh ~/.local/bin zola
python3 -I scripts/website.py build
zola --root website serve
```

The page of standards and drafts, and the table in README.md, are made from
`website/data/standards.toml`. After a change there, run `python3 -I scripts/standards.py write`. The
workflow "Standards and drafts" fails once a week if a draft or an RFC has changed at its
source: read what is new, then change the entry, and `checked` if all entries were compared.

The site has no inline script or style, and loads nothing from another site.

The pages say what is true today. `scripts/try_it.py` runs the commands in the READMEs of the server and of
the client, and in the pages of the site that are named in `scripts/check-docs.sh`, with the
programs built from the tree. What they print is compared with the page. The script says how a page marks a
command that fails on purpose, keeps running or cannot run.

## Signing off commits

Each commit carries a
[Developer Certificate of Origin](https://developercertificate.org/) sign-off:
a line with which you state that you have the right to submit the change under
the licenses of this project. CI refuses a pull request with a commit that
lacks it.

The line names your GitHub noreply address, because a commit message is public
for good. GitHub shows that address under Settings, Emails, when "Keep my
email addresses private" is on.

```sh
git config user.email '<ID>+<login>@users.noreply.github.com'
git commit -S -s
```

`-s` adds the line; `-S` signs the commit with your
[SSH or GPG key](https://docs.github.com/en/authentication/managing-commit-signature-verification),
which the pre-push hook requires. For commits you already made:

```sh
git rebase --exec 'git commit --amend --no-edit --reset-author -S -s' origin/main
```

Two kinds of commit pass without the line, if GitHub verified their signature:
those of the repository owner, who holds the rights already, and those of
bot accounts such as Dependabot. In the owner's own clone the commit hook is told so with
`git config dco.exempt true`.

## What a commit may hold

[AI_POLICY.md](AI_POLICY.md) says how AI coding agents take part in the work.

`scripts/scan_forbidden.py` reads every file, commit message and pull request
text. It refuses:

- email addresses, except those reserved for examples (`example.com`) and the
  noreply address of a sign-off
- IP addresses, except those reserved for documentation (RFC 5737) and
  loopback
- names of people, paths on a private machine, private keys and access tokens
- credit to an AI tool
- "quantum-proof" and "quantum-safe" outside quotation marks: say
  "post-quantum", with FIPS 203 or FIPS 204
- "legally valid consent", "proves consent" and "consent-compliant" outside
  quotation marks: say what is on file, and how the person was checked
- a Rust, Python, shell, JavaScript or SCSS file without the license header:

  ```text
  SPDX-License-Identifier: MIT OR Apache-2.0
  SPDX-FileCopyrightText: The consent-server contributors
  ```

## Dependencies

Few, and each for a reason. `deny.toml` lists the licenses a dependency may
have; GPL, LGPL and AGPL are not among them. New versions are taken as soon as
they are released: Dependabot proposes them once a week, and CI has to pass.

Actions in workflows are pinned by commit. The tools in `scripts/tools.sh` are
pinned by SHA-256 and updated by hand, and so are the container images that
`scripts/programs.py` and `scripts/try-programs.sh` name. OSV-Scanner looks for known vulnerabilities in
the lock file, and CodeQL reads the code, every night and on the pull requests of others.
Before a pull request of the owner, `scripts/before-pr.sh` runs OSV-Scanner.

## License of contributions

Unless you say otherwise, a contribution you submit is under both licenses of
this project, [MIT](LICENSE-MIT) and [Apache 2.0](LICENSE-APACHE), without
other terms.
