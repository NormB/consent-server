+++
title = "Run it in a container"
description = "The same server with Docker: two directories, a certificate, tokens, and what a health check says and what not."
weight = 30

[extra]
group = "run"
+++

If you run your services with Docker, take the image `ghcr.io/normb/consent-server`. It is for amd64 and arm64, and has the
server only. To ask it you also need `consent-client`, which [install](@/docs/install.md) puts on your machine, and `jq`.

[What the script did](@/docs/by-hand.md) explains what each file is for. This page is shorter. Work in a new, empty directory.

## 1. Make what it needs

The server keeps two directories: `data` for the database, and `stop-log` for each no, a second time. **For real calls
`stop-log` belongs on another disk.** The commands run in the container and as your own user, so the files belong to you:

<!-- docs-test: skip it needs the published image -->
```sh
mkdir -m 700 data stop-log
cat > in-container <<'END'
#!/bin/sh
# in-container COMMAND...: runs consent-server once, in the image
exec docker run --rm --user "$(id -u):$(id -g)" \
  -v "$PWD/data:/var/lib/consent-server" -v "$PWD/stop-log:/var/lib/consent-stop-log" \
  ghcr.io/normb/consent-server:0.5.0 "$@"
END
chmod +x in-container
./in-container cert create --name localhost --dir tls
./in-container init --data data --stop-log /var/lib/consent-stop-log/log
```

There is no tag `latest`: always name a version.

Then the rules, and a token for each program:

<!-- docs-test: skip it needs the published image -->
```sh
cat > data/rules.toml <<'END'
version = 1

[purpose.record]
about = "participant"
parties = "all"

[[prompt]]
id = "record-en"
version = 1
purposes = ["record"]

[keep]
call_days = 30
record_days = 365
END
umask 077
./in-container token create --tokens tokens.toml --name phone --right evidence > phone.token
./in-container token create --tokens tokens.toml --name recorder \
  --right ask --right record > recorder.token
```

## 2. Run it

<!-- docs-test: skip it needs the published image -->
```sh
docker run -d --name consent --restart on-failure:5 --stop-timeout 30 \
  --read-only --cap-drop ALL --security-opt no-new-privileges \
  --user "$(id -u):$(id -g)" \
  -v "$PWD/data:/var/lib/consent-server" -v "$PWD/stop-log:/var/lib/consent-stop-log" \
  -p 127.0.0.1:8445:8445 ghcr.io/normb/consent-server:0.5.0 \
  serve --name main --data data --stop-log /var/lib/consent-stop-log/log \
  --rules rules.toml --tokens tokens.toml --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --listen 0.0.0.0:8445 --metrics 127.0.0.1:9095 --allow-stop-log-on-same-volume
```

`--listen 0.0.0.0:8445` is the address inside the container. `-p 127.0.0.1:8445:8445` makes it reachable from this machine
only. **Leave the last option out when `stop-log` is on another disk.** It is for a try with one disk.
`--name` is for [a program that deletes files](@/docs/files.md) after the call. A copy of the data needs another name. That program runs where the files
are, and not in this container.

<!-- docs-test: skip it needs the published image -->
```sh
consent-client request --url https://localhost:8445 --ca data/tls/ca.pem \
  --token-file phone.token GET /health
```

```text
{"ready":true}
```

From here on it is the server of [get started](@/docs/getting-started.md): report a call as the telephone system, and ask as the
recorder.

## With Compose

Save this as `compose.yaml` beside `data`:

```yaml
services:
  consent:
    image: ghcr.io/normb/consent-server:0.5.0
    command: >-
      serve --name main --data data --stop-log /var/lib/consent-stop-log/log
      --rules rules.toml --tokens tokens.toml
      --tls-cert tls/cert.pem --tls-key tls/key.pem
      --listen 0.0.0.0:8445 --metrics 127.0.0.1:9095
    user: "${CONSENT_USER:?}"
    volumes:
      - ./data:/var/lib/consent-server
      - /srv/consent-stop-log:/var/lib/consent-stop-log
    ports:
      - "127.0.0.1:8445:8445"
    read_only: true
    cap_drop: [ALL]
    security_opt: ["no-new-privileges:true"]
    restart: on-failure:5
    stop_grace_period: 30s
```

Here the stop log is on a disk that is mounted at `/srv/consent-stop-log`. The file `.env` says as which user it runs. Stop the first container, because one
database has one server:

<!-- docs-test: skip it needs the published image -->
```sh
echo "CONSENT_USER=$(id -u):$(id -g)" > .env
docker rm --force consent
docker compose up --detach --wait
```

## Update {#update}

**A new tag changes the database at its first start,** and the old image may not read it after that. So copy first:

1. Read the [changelog](@/docs/changelog.md), and for a step from 0.4 to 0.5 [its page](@/docs/update-0-5.md): your texts, and the lines of the first start.
2. Stop the server: `docker compose stop`.
3. Copy `data` **and** the directory of the stop log, both now. The rules and the tokens are in `data` here.
4. Write the new version into `compose.yaml`, and start it: `docker compose up --detach --wait`.
5. Read `docker compose logs consent` once.

The way back is the old tag with both copies, never with one alone.

## What to know

- **Healthy is not ready.** The health check of the image says that the server answers. A server that is
  [closed](@/docs/glossary.md#closed) is healthy, and every answer is no. It needs a person, and a new start does not help. So
  let your monitoring ask [`/ready`](@/docs/monitoring.md#ready) too, and a load balancer `/health`.
- The health check asks `/alive` at the address of the metrics, which never waits for the database. Without `--metrics 127.0.0.1:9095` the container is unhealthy.
- Kubernetes ignores the health check of an image. Give it `/usr/local/bin/consent-health` as an `exec` probe.
- **Never run two containers on one database.** The second one does not start.
- After a change of the rules, the tokens or the certificate: `docker kill --signal HUP consent`. Then look at `docker logs consent`.
- For a [backup](@/docs/restore.md#make-a-backup), stop the container, copy `data`, and start it again.
- A named volume works too, without `--user`. The program then runs as the user 65532.
- [Messages to a person's telephone](@/docs/confirm.md) need a program beside the server. The image has none, so build an image of
  your own on this one, with a static program in it.
- The image has no shell. `docker exec` can run `consent-server` and `consent-health`, and nothing else.

## Check where the image came from

<!-- docs-test: skip it needs an account at GitHub -->
```sh
gh attestation verify oci://ghcr.io/normb/consent-server:0.5.0 --repo NormB/consent-server \
  --signer-workflow NormB/consent-server/.github/workflows/release.yml
```

## If it does not work

`docker logs consent` has the reason in its last lines.

- `Permission denied`: `data` or `stop-log` belongs to another user. Give the same `--user` to each command.
- [`the stop log is on the volume of the database`](@/docs/errors.md#same-volume): both directories are on one disk.
- `port is already allocated`: another container or program has port 8445. Take another number on the left side of `-p`.
- Everything else: [when something goes wrong](@/docs/errors.md).

## Next

- [Certificates and keys](@/docs/tls.md), [tokens and rights](@/docs/tokens.md), [rules](@/docs/rules.md).
- [Connect a telephone system](@/docs/connect.md).
