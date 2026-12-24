# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# An rtpengine for scripts/check-rtpengine.sh, without its kernel module.
FROM debian:13@sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c
RUN apt-get update \
    && apt-get install --yes --no-install-recommends rtpengine-daemon \
    && rm -rf /var/lib/apt/lists/*
ENTRYPOINT ["rtpengine", "--config-file=none", "--foreground", "--log-stderr", \
    "--table=-1", "--interface=eth0", "--listen-ng=0.0.0.0:2223", \
    "--port-min=30000", "--port-max=30999", \
    "--recording-dir=/recordings", "--recording-method=pcap"]
