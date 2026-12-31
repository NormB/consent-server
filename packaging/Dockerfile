# The image of consent-server: the static program of the release archive on a base
# without a shell or a package manager. `scripts/programs.py image` builds it
# from what `scripts/programs.py build consent-server` made for each platform, so
# nothing is compiled or run here.
#
# The base has the certificate authorities that the check of signed numbers needs, and
# the user 65532.
FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5
ARG TARGETARCH
COPY --chmod=u=rwx,go=rx ${TARGETARCH}/bin/ /usr/local/bin/
COPY --chmod=u=rwX,go=rX ${TARGETARCH}/doc/ /usr/share/doc/consent-server/
# An empty directory each. A new named volume takes its owner from here.
COPY --chown=65532:65532 --chmod=0700 empty/ /var/lib/consent-server/
COPY --chown=65532:65532 --chmod=0700 empty/ /var/lib/consent-stop-log/
USER 65532:65532
WORKDIR /var/lib/consent-server
VOLUME /var/lib/consent-server
VOLUME /var/lib/consent-stop-log
EXPOSE 8445
# Needs `--metrics 127.0.0.1:9095`. It says that the server answers, and not that it is
# ready: a closed one needs a person, and a new start does not open it.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10m --start-interval=2s CMD ["/usr/local/bin/consent-health"]
ENTRYPOINT ["/usr/local/bin/consent-server"]
