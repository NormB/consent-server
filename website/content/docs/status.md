+++
title = "Status"
description = "What is built, what is not, and what comes next."
weight = 51

[extra]
group = "project"
+++

**A young project.** The server has levels 0, 1 and 2, and there is one recorder that stops. It is new:
nobody outside the project has used it, and no independent audit has been made.

## Published

| Crate | On crates.io |
|---|---|
| consent-server | [0.4.2](https://crates.io/crates/consent-server/0.4.2) |
| consent-client | [0.4.2](https://crates.io/crates/consent-client/0.4.2) |
| consent | [0.4.1](https://crates.io/crates/consent/0.4.1) |

```bash
cargo install --locked consent-server
cargo install --locked consent-client
```

This needs Linux or another Unix, Rust 1.89 or later and a C compiler. For Linux on x86_64 and aarch64 there are ready programs,
Debian packages and a container image: [install](@/docs/install.md). Every file was built and published
by a workflow of the repository, and
[can be checked](https://github.com/NormB/consent-server/blob/main/RELEASING.md#checking-a-release).

**Install the [latest release](https://github.com/NormB/consent-server/releases/latest). It contains the current
security fixes.** Use the versions of all three crates that the table names.

A database of an earlier version gets the new format at the first start of 0.4, and 0.3 cannot open it any more.
Stop the server, and back up the data and the whole directory of the stop log before. If the server is closed, open it
with 0.3 first.

## Built

| Part | What works |
|---|---|
| [`consent-server`](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md) | The server: HTTPS with post-quantum key exchange, one SQLite file, records signed with ML-DSA, a code through a known contact, withdrawal, a reference for callers without a name, dispute, the list of who relied on a yes, an end of stored data by age, deletion with a receipt, holds, what is kept of a call without a yes, and a stop log against restored backups |
| [`consent-client`](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md) | A command and a library that ask, and that let a yes end in time. A gate that lets the media relay rtpengine record only while there is a yes |
| [`consent`](https://github.com/NormB/consent-server/blob/main/crates/consent/README.md) | The model and the decision, without network, files or clock |

Each rule of the [specification](@/docs/spec.md) that is built names its test. The tests of the gate run
with a real rtpengine, built from its branch `master`. The calls are made by the tests.

## Signed numbers

**The check of signed numbers (STIR/SHAKEN, level 1) was verified against our own test authority. It
was not yet tried on a carrier's line.** We do not know which carriers pass the signature on.

- The check follows [RFC 8224](https://www.rfc-editor.org/rfc/rfc8224.html) to
  [RFC 8226](https://www.rfc-editor.org/rfc/rfc8226.html) and
  [RFC 8588](https://www.rfc-editor.org/rfc/rfc8588.html). It reads the trust lists in the form in
  which the administrator of the United States publishes them.
- The [emulation](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md#an-emulation-for-tests)
  makes test calls: signed with A, B and C, unsigned, for another number, replayed, expired, from an
  unknown authority, and with a broken signature. Each of them is a test.
- An emulation is always marked. No yes from it counts for a server that runs without it.

## Not built

| Part | What that means today |
|---|---|
| The word of a carrier that it has checked a number | Only a token that the server checks itself counts |
| Fetching the trust lists | You fetch them once a day, with a command of your own |
| A login or an identity document | Nothing reaches level 3 |
| A program that sends messages | You name one. Without it, only staff with a login reach level 2 |
| Texts to contacts in other languages than English | They cannot be changed yet |
| A gate for other recorders | rtpengine only. For other uses `consent-client run` starts a command after a yes |
| A second server | If the server is down, each answer is no, and recordings end within their age limit |
| Encryption of the whole database file | Contacts and Call-IDs are sealed. Ids of people, times and purposes are not |
| Metrics | There is a page that says whether the server is ready |

## Next

A try on the line of a carrier, and what the [design](@/docs/design.md#10-versions) has after that. No dates are promised.
