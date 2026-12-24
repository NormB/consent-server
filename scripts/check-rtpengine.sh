#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# Runs the tests of the gate against a real rtpengine, the package of Debian 13, in a
# container of its own. Needs Docker and cargo-nextest.
set -euo pipefail
cd "$(dirname "$0")/.."

name="consent-rtpengine-$$"
# rtpengine writes here, and the gate moves its files.
place="$(mktemp -d)"
trap 'docker rm --force "$name" >/dev/null 2>&1 || true; rm -rf "$place"' EXIT
mkdir "$place/recordings"

docker build --quiet --tag consent-rtpengine crates/consent-client/tests/rtpengine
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
