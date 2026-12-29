# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# An rtpengine for scripts/check-rtpengine.sh, built from the commit of its
# repository that the script names, without its kernel module.
FROM debian:13@sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c AS debian

FROM debian AS build
RUN apt-get update \
    && apt-get install --yes --no-install-recommends \
        build-essential ca-certificates default-libmysqlclient-dev gperf libavcodec-dev \
        libavfilter-dev libavformat-dev libavutil-dev libbcg729-dev libcurl4-openssl-dev \
        libevent-dev libglib2.0-dev libhiredis-dev libiptc-dev libjson-glib-dev libjwt-dev \
        libmosquitto-dev libncurses-dev libopus-dev libpcap-dev libpcre2-dev libspandsp-dev \
        libssl-dev libswresample-dev liburing-dev libwebsockets-dev markdown pkgconf zlib1g-dev \
    && rm -rf /var/lib/apt/lists/*
ARG RTPENGINE_COMMIT
ADD https://github.com/sipwise/rtpengine.git#${RTPENGINE_COMMIT} /rtpengine
RUN make -C /rtpengine/daemon -j"$(nproc)" RTPENGINE_VERSION="git-${RTPENGINE_COMMIT}" rtpengine
# The packages of the libraries that it is linked with. ldd names some in /lib,
# which is /usr/lib, and dpkg knows only that.
RUN ldd /rtpengine/daemon/rtpengine | awk '$2 == "=>" { print $3 }' | xargs readlink --canonicalize-existing \
    | xargs dpkg --search | cut -d: -f1 | sort -u > /packages && test -s /packages

FROM debian
COPY --from=build /packages /packages
RUN apt-get update \
    && xargs --arg-file=/packages apt-get install --yes --no-install-recommends \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /rtpengine/daemon/rtpengine /usr/local/bin/rtpengine
LABEL consent-rtpengine=yes
ENTRYPOINT ["rtpengine", "--config-file=none", "--foreground", "--log-stderr", \
    "--table=-1", "--interface=eth0", "--listen-ng=0.0.0.0:2223", \
    "--port-min=30000", "--port-max=30999", \
    "--recording-dir=/recordings", "--recording-method=pcap"]
