+++
title = "Status"
description = "What is built, what is not, and what comes next."
weight = 51

[extra]
group = "project"
+++

**First version.** 0.1 is the server with levels 0 and 2 and one recorder that stops. It is new:
nobody outside the project has used it, and no independent audit has been made.

## Built

| Part | What works |
|---|---|
| [`consent-server`](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md) | The server: HTTPS with post-quantum key exchange, one SQLite file, records signed with ML-DSA, a code through a known contact, withdrawal, a reference for callers without a name, dispute, the list of who relied on a yes, and a stop log against restored backups |
| [`consent-client`](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md) | A command and a library that ask, and that let a yes end in time. A gate that lets the media relay rtpengine record only while there is a yes |
| [`consent`](https://github.com/NormB/consent-server/blob/main/crates/consent/README.md) | The model and the decision, without network, files or clock |

Each rule of the [specification](@/docs/spec.md) that is built names its test. The tests of the gate run
with a real rtpengine, 12.5.1 of Debian 13. The calls are made by the tests.

## Not built

| Part | What that means today |
|---|---|
| The check of signed numbers (STIR/SHAKEN) | Nothing reaches level 1, and no rule can ask for it. It is next |
| A login or an identity document | Nothing reaches level 3 |
| A program that sends messages | You name one. Without it, only staff with a login reach level 2 |
| Texts to contacts in other languages than English | They cannot be changed yet |
| A gate for other recorders | rtpengine only. For other uses `consent-client run` starts a command after a yes |
| A second server | If the server is down, each answer is no, and recordings end within their age limit |
| Encryption of the whole database file | Contacts and Call-IDs are sealed. Ids of people, times and purposes are not |
| Metrics | There is a page that says whether the server is ready |

## Next

**0.2:** level 1, the check of the signatures of the telephone companies.

The [design](@/docs/design.md#10-versions) has what comes after that. No dates are promised.
