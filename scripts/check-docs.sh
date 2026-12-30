#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# Runs the commands of the READMEs and of the pages of the website, and compares what
# they print with the page. Pages joined with + go on from each other. Then it plays
# the call of website/static/try.sh. The programs have to be built before.
#
#   scripts/check-docs.sh [PROGRAMS]      PROGRAMS is their directory, target/debug if
#                                         it is not named
set -euo pipefail
cd "$(dirname "$0")/.."

programs="$(cd "${1:-target/debug}" && pwd)"
docs=website/content/docs
python3 -I scripts/try_it.py "$programs" crates/consent-server/README.md crates/consent-client/README.md \
  "$docs/getting-started.md+$docs/errors.md+$docs/asking.md+$docs/recorder.md+$docs/connect.md+$docs/asterisk.md" \
  "$docs/getting-started.md+$docs/stop.md+$docs/disputes.md+$docs/erase.md+$docs/requests.md+$docs/restore.md+$docs/two-stories.md" \
  "$docs/getting-started.md+$docs/tokens.md+$docs/rules.md+$docs/tls.md" "$docs/getting-started.md+$docs/confirm.md" \
  "$docs/commands.md" "$docs/update.md" "$docs/by-hand.md"

place="$(mktemp -d)"
trap 'rm -rf "$place"' EXIT
script="$PWD/website/static/try.sh"
cd "$place"
PATH="$programs:$PATH" sh "$script" --play
