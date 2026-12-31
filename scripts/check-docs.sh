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
  "$docs/getting-started.md+$docs/monitoring.md" \
  "$docs/commands.md" "$docs/update.md" "$docs/by-hand.md"

place="$(mktemp -d)"
trap 'rm -rf "$place"' EXIT
script="$PWD/website/static/try.sh"
cd "$place"
PATH="$programs:$PATH" sh "$script" --play

# The example in Python, against the server. Plain HTTP, because an older Python has no ML-KEM.
ask=("python3" "-I" "$OLDPWD/examples/ask.py")
"$programs/consent-server" init --data data --stop-log stop-log
printf 'version = 1\n[purpose.record]\nabout = "participant"\nparties = "one"\n[[prompt]]\nid = "p"\nversion = 1\npurposes = ["record"]\n' > rules.toml
umask 077
"$programs/consent-server" token create --tokens tokens.toml --name phone --right evidence > phone.token
"$programs/consent-server" token create --tokens tokens.toml --name recorder --right ask > recorder.token
"$programs/consent-server" serve --data data --stop-log stop-log --rules rules.toml --tokens tokens.toml \
  --listen 127.0.0.1:0 --allow-http --allow-stop-log-on-same-volume 2> server.log &
server=$!
trap 'kill "$server" 2> /dev/null || true; rm -rf "$place"' EXIT
timeout 30 sh -c 'until grep -q "^consent-server: ready$" server.log; do sleep 0.1; done'
url="$(grep -o 'http://127[0-9.:]*' server.log | head -n 1)"
"${ask[@]}" report --url "$url" --token-file phone.token > call
timeout 3 "${ask[@]}" record --url "$url" --token-file recorder.token "$(cat call)" > said 2>&1 || true
if grep -q RECORDING said || ! grep -q '^no: ' said; then cat said >&2; exit 1; fi
curl -fsS -H "Authorization: Bearer $(cat phone.token)" -d '{"party": 0, "answers": {"record": true}, "by": "key-press",
  "at": "'"$(date -u +%Y-%m-%dT%H:%M:%SZ)"'", "prompt": {"id": "p", "version": 1, "language": "en"}}' \
  "$url/v1/sessions/$(cat call)/evidence" > /dev/null
timeout 3 "${ask[@]}" record --url "$url" --token-file recorder.token "$(cat call)" > said 2>&1 || true
[ "$(cat said)" = "$(printf 'RECORDING\nSTOPPED')" ] || { cat said >&2; exit 1; }
