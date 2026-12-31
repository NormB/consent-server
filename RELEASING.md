# Releasing a crate

This page says how a release is made: who does what, and how anyone can check the
result. **Version 0.0.1 of each crate is uploaded by hand**, because crates.io asks for
that (below). It holds the name and the first code. Every later version is published by
the workflow and by nothing else.

Each crate has its own version and its own tag, `<crate>-v<version>`, for
example `consent-v0.1.0`. A signed tag on a commit of `main` starts
`.github/workflows/release.yml`; nothing else does. The workflow

1. checks that the tag, the version in the manifest and the section in
   [CHANGELOG.md](CHANGELOG.md) agree, that every check has passed on this very tree, and
   that the last nightly run of each check on `main` was on this tree too and is green
   (`scripts/release_gate.py`)
2. builds the crate file and `SHA256SUMS`
3. for `consent-server` and `consent-client`, builds the programs, the Debian packages and
   the container image and tests them (`.github/workflows/programs.yml`): a call is played
   with the archives, in the image and under systemd, on both platforms
4. attests with [Sigstore](https://www.sigstore.dev/) which commit and workflow
   all the files came from
5. for `consent-server`, uploads the image to `ghcr.io/normb/consent-server` without a tag,
   and attests it
6. publishes the crate on crates.io and compares the checksum crates.io gives
   with the attested one
7. for `consent-server`, gives the image the version as its tag
8. creates a GitHub release with the crate file, the programs, their packages and SBOMs, the
   checksums and the attestation

The upload to crates.io is the step that cannot be undone, so everything that is built is
built before it. If a program or the image fails, nothing is published: at most an image
without a tag is in the registry, which nobody is told of. After the upload only steps 7
and 8 are left, and both can be run again.

A pull request that changes the crates or the packages runs step 3 too, and publishes
nothing.

A version on crates.io can never be replaced. It can be yanked: projects that
use it already keep it, and new ones do not get it. An owner can delete a whole
crate, but only under the [conditions of crates.io](https://crates.io/policies),
for example within 72 hours of its first version, so a release is planned as if
it were for good.

## The programs

`scripts/programs.py` builds them, on your machine as in the workflow, and
`scripts/try-programs.sh` tests them. They are static, with musl: such a program has no
oldest glibc to run on, and it is the whole content of the image. They are compiled in the
container image of Rust that the script names by its digest, without a network. The version
of Rust there has to be that of `rust-toolchain.toml`: change both together.
`consent-server` has mimalloc in place of the allocator of musl, with which each answer takes about
half as much processor time again.

The Debian packages are made from the content of the archives, with what is in
`packaging/`. The package of the server makes its user and two directories. It starts
nothing, and an update does not restart a server that runs: a new version can change the
format of the database, and the way back is a backup from before. It deletes no data, also
when it is purged.

The SBOM lists the crates that `cargo tree` finds in the program, with their checksums and
licenses. The C code of AWS-LC, of SQLite and of mimalloc is part of the crates `aws-lc-sys`,
`libsqlite3-sys` and `libmimalloc-sys`; Rust's standard library and musl are not listed.

## What a version promises

The crates `consent` and `consent-client`, the commands and the interface over HTTPS
follow the rules of
[Cargo](https://doc.rust-lang.org/cargo/reference/semver.html) for 0.x: a change that
breaks a caller needs 0.2.0. For a command, that is a change of an option or of the
meaning of an exit status. New ones may come, and text for people may change. What is in the library
`consent-server` can change at any time: it is there for tests.

A database made by 0.1.0 opens with each later 0.x, or the changelog says how to take it
over. Its journal and its signed records can still be checked then. A program refuses a
database of a format that it does not know.

## Settings, made once

### On GitHub

The repository is public. Under Settings, Environments, there is an
environment `crates-io` whose deployment branches and tags allow only tags of
the form `*-v*`. It has no required reviewer: whoever can push a signed tag that
GitHub verifies, on a commit of `main`, makes a release.

The image needs no setting before the first release that has one. The workflow makes the
package `consent-server` with its own short-lived token. **After that release, look at the
package once**, under Packages in the profile of the owner: it has to be public (Package
settings, Change visibility) and linked to this repository. GitHub makes a new package
private. If the job "image without a tag" is refused, give this repository the role Write
under Manage Actions access, and run the failed jobs again.

### On crates.io, for the first version of each crate

crates.io accepts a trusted publisher only for a crate that
[exists already](https://crates.io/docs/trusted-publishing), so the owner of
the crate publishes the first version by hand:

1. Sign in to crates.io with the GitHub account that will own the crate, and
   confirm an email address under Account Settings.
2. Under Account Settings, API Tokens, make a token with the scope
   `publish-new` only, for this crate name only, that expires in a day.
3. In a fresh clone, make the signed tag but do not push it (step 3 of the next
   section), then publish from that commit:

   ```sh
   git status --porcelain   # prints nothing
   cargo login              # asks for the token
   cargo publish --locked -p consent
   cargo logout
   ```

   Then revoke the token.
4. On the page of the crate: Settings, Trusted Publishing, Add, GitHub, with

   | Field | Value |
   |---|---|
   | Repository owner | `NormB` |
   | Repository name | `consent-server` |
   | Workflow filename | `release.yml` |
   | Environment | `crates-io` |

5. In the same settings, turn on the option that allows publishing by trusted
   publishers only, so that no API token can publish the crate from then on.
6. Push the tag. The workflow finds the version on crates.io, compares its
   checksum with the file it built from the tagged commit, uploads nothing, and
   makes the attestation and the GitHub release.

## Each release

1. In a pull request: set the version in the crate's `Cargo.toml` and in those that
   depend on it, update `Cargo.lock`, and move the entries of `[Unreleased]` in CHANGELOG.md that
   concern the crate under a heading of the form
   `## [consent 0.1.0] - 2027-01-31`. Only the sentence about security fixes
   (CONTRIBUTING.md, "Changelog entries") can stand before the first entry: what
   users must know first is the first entry. Read it once more as a user would.
2. Merge it when CI passes. Then start each nightly check by hand, because the last ones ran on
   what was there before: `gh workflow run ci.yml --ref main`, and the same for each other file in
   `NIGHTS` of `scripts/release_gate.py`. Merge nothing else until the tags are pushed. If several
   crates are released, `consent` goes first.
3. Tag that commit and push the tag:

   ```sh
   git switch main && git pull
   git tag -s consent-v0.1.0 -m "consent 0.1.0"
   git push origin consent-v0.1.0
   ```

4. Watch the workflow to the end. Nothing asks before the upload. If it stops because a
   nightly check is red, missing or was on another tree, it names the command that runs this
   one on `main`. When that is green, run the failed job again. Nothing is on crates.io before.

5. In a pull request, change the state and the version of the crate in
   `website/data/crates.toml`. `scripts/website.py build` then names each place on
   the site and in README.md that has the old version. Update the pages for what
   changed, above all `status.md`, and SECURITY.md.

A release tag cannot be moved or deleted: the rules of the repository refuse
it. If the workflow fails, there are two cases:

- The cause was outside the repository, such as a site that did not answer: run
  the failed jobs again. If the job "crates.io" failed after its upload, run all jobs
  again instead: the first one then sees that the version is there. A version
  that is on crates.io with the same checksum is not uploaded twice, and a tag of
  the image that is there already is not changed.
- The cause is in the tagged commit: fix it on `main` and release the next
  version. The failed one is never published; say so in its section of
  CHANGELOG.md.

If a published version is broken, yank it
(`cargo yank -p consent --version 0.1.0`) and release the next one.

## Checking a release

With the [GitHub CLI](https://cli.github.com/), and the files of the GitHub
release in the current directory:

```sh
sha256sum -c SHA256SUMS
gh attestation verify consent-0.1.0.crate --repo NormB/consent-server \
  --bundle consent-0.1.0.intoto.jsonl \
  --signer-workflow NormB/consent-server/.github/workflows/release.yml
```

This works for each file of the release: put the name of an archive or a package in the
place of the crate file. The container image, which needs no file:

```sh
gh attestation verify oci://ghcr.io/normb/consent-server:0.4.2 --repo NormB/consent-server \
  --signer-workflow NormB/consent-server/.github/workflows/release.yml
```

The file cargo downloads from crates.io is the same one: `Cargo.lock` of a
project that uses the crate names the same SHA-256.
