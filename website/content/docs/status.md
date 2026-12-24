+++
title = "Status"
description = "What is built, what is not, and what comes next."
weight = 51

[extra]
group = "project"
+++

**In design. There is no server yet.** Version 0.0.1 of the three crates holds the names and the
first code. No independent audit of the design or the code has been made.

## Built

| Part | What works |
|---|---|
| [`consent`](https://github.com/NormB/consent-server/blob/main/crates/consent/README.md) | The model and the decision: rules, records, evidence, levels, and the answer with its reasons. It has no network, no files and no clock |
| [`consent-client`](https://github.com/NormB/consent-server/blob/main/crates/consent-client/README.md) | How long a yes may be used, counted from when the question was sent |
| [`consent-server`](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md) | A command that reads a file of rules, says what each use asks for, and refuses what cannot work |

Each rule of the [specification](@/docs/spec.md) that is built names its test.

## Not built

| Part | What that means today |
|---|---|
| The server | Nothing can be asked over the network |
| The store | No consent is kept anywhere |
| Messages with a code | Nothing can reach level 2 by itself |
| The check of signed numbers (STIR/SHAKEN) | Nothing can reach level 1 |
| The recorder | Nothing is stopped |

## Next

1. **0.1:** the server with levels 0 and 2, withdrawal and dispute, and one recorder that really
   stops.
2. **0.2, directly after:** level 1, the check of the signatures of the telephone companies.

The [design](@/docs/design.md#10-versions) has what comes after that. No dates are promised.
