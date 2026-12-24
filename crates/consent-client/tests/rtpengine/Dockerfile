# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# An rtpengine for scripts/check-rtpengine.sh, without its kernel module.
FROM debian:13@sha256:3cda3ca472ce45507a5109c6a3907093e24d9ae67d55954c9a07a45665dafba2
RUN apt-get update \
    && apt-get install --yes --no-install-recommends rtpengine-daemon \
    && rm -rf /var/lib/apt/lists/*
ENTRYPOINT ["rtpengine", "--config-file=none", "--foreground", "--log-stderr", \
    "--table=-1", "--interface=eth0", "--listen-ng=0.0.0.0:2223", \
    "--port-min=30000", "--port-max=30999", \
    "--recording-dir=/recordings", "--recording-method=pcap"]
