#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# Runs the tests of the gate against a real rtpengine, in a container of its own. It is
# built from the newest commit on the branch master of rtpengine. To try another commit,
# such as one that an earlier run has named, set RTPENGINE_COMMIT to it in full.
# Needs Docker and cargo-nextest.
set -euo pipefail
cd "$(dirname "$0")/.."

name="consent-rtpengine-$$"
# rtpengine writes here, and the gate moves its files.
place="$(mktemp -d)"
trap 'docker rm --force "$name" >/dev/null 2>&1 || true; rm -rf "$place"' EXIT
mkdir "$place/recordings"

rtpengine="${RTPENGINE_COMMIT:-$(git ls-remote --exit-code https://github.com/sipwise/rtpengine.git refs/heads/master | cut -f1)}"
echo "check-rtpengine: rtpengine $rtpengine"
docker build --quiet --tag consent-rtpengine --build-arg RTPENGINE_COMMIT="$rtpengine" \
  crates/consent-client/tests/rtpengine
# What the tag named before.
docker image prune --force --filter label=consent-rtpengine >/dev/null
docker run --detach --name "$name" --user "$(id -u):$(id -g)" \
  --publish 127.0.0.1::2223/udp --volume "$place/recordings:/recordings" consent-rtpengine
port="$(docker port "$name" 2223/udp | head -1)"
host="$(docker inspect --format '{{range .NetworkSettings.Networks}}{{.Gateway}}{{end}}' "$name")"
for _ in $(seq 50); do
  [ -d "$place/recordings/pcaps" ] && break
  sleep 0.1
done
docker exec "$name" rtpengine --version

# One after the other: they share the one rtpengine and its directory.
CONSENT_TEST_RTPENGINE="$port $place/recordings" CONSENT_TEST_HOST="$host" \
  cargo nextest run --package consent-client --test gate --locked --no-fail-fast --test-threads 1
echo "check-rtpengine: ok"
