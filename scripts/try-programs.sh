#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# Tests what scripts/programs.py built, in target/programs, as a user takes it.
#
#   scripts/try-programs.sh archives   unpacks the archives for this machine, then
#                                      plays the call of website/static/try.sh
#   scripts/try-programs.sh image      sends the image through a registry on this
#                                      machine, and plays a call with docker run.
#                                      Needs docker, skopeo and jq
#   scripts/try-programs.sh debian     installs both packages on this machine, starts
#                                      the unit, plays a call and removes them. Needs
#                                      sudo, and leaves files there: only for a machine
#                                      that is thrown away
set -euo pipefail
cd "$(dirname "$0")/.."

built="$PWD/target/programs"
tmp="$(mktemp -d)"
cleanup=()
finish() {
  # The last thing first: an image stays as long as a container of it is there.
  for ((at = ${#cleanup[@]} - 1; at >= 0; at--)); do eval "${cleanup[at]}" >/dev/null 2>&1 || true; done
  rm -rf "$tmp"
}
trap finish EXIT
fail() { echo "try-programs: $*" >&2; exit 1; }

case "$(uname -sm)" in
  "Linux x86_64") target=x86_64-unknown-linux-musl arch=amd64 ;;
  "Linux aarch64") target=aarch64-unknown-linux-musl arch=arm64 ;;
  *) fail "nothing is built for this machine" ;;
esac

unpack() { # crate -> its directory in $tmp
  tar -xzf "$built/release/$1"-[0-9]*-"$target.tar.gz" -C "$tmp"
  mv "$tmp/$1"-[0-9]*-"$target" "$tmp/$1"
  for file in LICENSE-MIT LICENSE-APACHE LICENSES-crates.txt LICENSES-rust-library.html README.md; do
    [ -s "$tmp/$1/$file" ] || fail "the archive of $1 has no $file"
  done
  if [ "$1" = consent-server ]; then
    [ -s "$tmp/$1/systemd/consent-server.service" ] || fail "the archive has no systemd unit"
  fi
  jq -e --arg name "$1" '.metadata.component.name == $name and (.components | length > 10)' \
    "$built/release/$1"-[0-9]*-"$target.cdx.json" >/dev/null || fail "the SBOM of $1 is wrong"
  "$tmp/$1/$1" --version
  if readelf --program-headers "$tmp/$1/$1" | grep INTERP; then
    fail "$1 is not static"
  fi
  # Its address in memory changes with each start.
  readelf --file-header "$tmp/$1/$1" | grep -q "Type: *DYN" || fail "$1 is not position-independent"
}

wait_for() { # seconds, then a command that has to succeed within them
  local left="$1"
  shift
  until "$@" >/dev/null 2>&1; do
    left=$((left - 1))
    [ "$left" -gt 0 ] || fail "waited in vain for: $*"
    sleep 1
  done
}

write_rules() {
  cat <<'END'
version = 1

[purpose.record]
about = "participant"
parties = "all"

[[prompt]]
id = "record-en"
version = 1
purposes = ["record"]
END
}

# A call with one person: nobody was asked, then a yes, then a no. The authority of the
# server is $tmp/ca.pem, and the tokens are $tmp/phone.token and $tmp/recorder.token.
play() { # the client, URL
  local client="$1" url="$2" session answer
  as() { "$client" "$2" --url "$url" --ca "$tmp/ca.pem" --token-file "$tmp/$1.token" "${@:3}"; }
  press() {
    as phone request POST "/v1/sessions/$session/evidence" "$(jq -nc --argjson yes "$1" \
      '{party: 0, answers: {record: $yes}, by: "key-press", at: (now | todate),
        prompt: {id: "record-en", version: 1, language: "en"}}')" >/dev/null
  }
  may_i() { # the status and the word that have to come
    answer=0
    as recorder ask --session "$session" --purpose record >"$tmp/answer" || answer=$?
    [ "$answer $(jq .allow "$tmp/answer")" = "$1" ] || fail "may I? is $answer $(cat "$tmp/answer"), and not $1"
  }
  session="$(as phone request POST /v1/sessions '{"parties": [{"kind": "human"}]}' | jq -er .session)"
  may_i "1 false"
  press true
  may_i "0 true"
  press false
  may_i "1 false"
}

archives() {
  unpack consent-client
  unpack consent-server
  local script="$PWD/website/static/try.sh"
  (cd "$tmp" && PATH="$tmp/consent-client:$tmp/consent-server:$PATH" sh "$script" --play)
}

publish() { HOME="$tmp/user" scripts/publish-image.sh "$@"; }
healthy() { [ "$(docker inspect "$1" --format '{{.State.Health.Status}}')" = healthy ]; }

# The image as `docker run` gets it from a registry, with the digest that a
# release publishes.
image() {
  unpack consent-client
  local repository=localhost:15000/consent-server name="consent-try-$$" digest image
  docker run --detach --rm --name "$name-registry" --publish 127.0.0.1:15000:5000 \
    registry@sha256:5632e29d4a6e320ed59c1a137df0eb5180f5902d27f737f7ff0e337b5c4efa04 >/dev/null
  cleanup+=("docker rm --force $name-registry")
  wait_for 20 curl --fail --silent http://localhost:15000/v2/
  # skopeo speaks plain HTTP only to a registry that its configuration names.
  mkdir -p "$tmp/user/.config/containers"
  printf '[[registry]]\nlocation = "localhost:15000"\ninsecure = true\n' > "$tmp/user/.config/containers/registries.conf"
  digest="$(publish push "$built/image.tar" "$repository")"
  # Twice, because a release may be run again.
  publish tag "$repository" "$digest" 1.2.3
  publish tag "$repository" "$digest" 1.2.3
  if publish tag "$repository" "sha256:$(printf '0%.0s' {1..64})" 1.2.3; then
    fail "a published version got another image"
  fi
  image="$repository:1.2.3"
  docker pull --quiet "$image" >/dev/null
  cleanup+=("docker image rm $image")
  docker image inspect "$image" --format '{{json .RepoDigests}}' | grep -F "$digest" || fail "another digest was pulled"

  # What is in it.
  [ "$(docker image inspect "$image" --format '{{.Config.User}}')" = 65532:65532 ] || fail "wrong user"
  docker create --name "$name-files" "$image" >/dev/null
  cleanup+=("docker rm --force --volumes $name-files")
  docker export "$name-files" | tar -tv > "$tmp/files"
  if awk '{print $6}' "$tmp/files" | grep -E '/(sh|bash|busybox|apk|apt|dpkg)$'; then fail "a shell or a package manager is in the image"; fi
  if grep -E '^-.{2}s|^-.{5}s' "$tmp/files"; then fail "a setuid program is in the image"; fi
  awk '/^-/ && $6 ~ /bin\// {print $6}' "$tmp/files" | sort > "$tmp/programs"
  diff - "$tmp/programs" <<<$'usr/local/bin/consent-health\nusr/local/bin/consent-server' || fail "other programs are in the image"

  # As the page says: two directories of the user, and nothing else to write to. Both are
  # on one disk here.
  local confined=(--read-only --cap-drop ALL --security-opt no-new-privileges)
  local mine=("${confined[@]}" --user "$(id -u):$(id -g)"
    --volume "$tmp/data:/var/lib/consent-server" --volume "$tmp/stop-log:/var/lib/consent-stop-log")
  local stop_log=/var/lib/consent-stop-log/log right
  mkdir -m 0700 "$tmp/data" "$tmp/stop-log"
  docker run --rm "${mine[@]}" "$image" cert create --name localhost --dir tls
  docker run --rm "${mine[@]}" "$image" init --data data --stop-log "$stop_log"
  write_rules > "$tmp/data/rules.toml"
  (
    umask 077
    for right in phone:evidence recorder:ask; do
      docker run --rm "${mine[@]}" "$image" token create --tokens tokens.toml \
        --name "${right%:*}" --right "${right#*:}" > "$tmp/${right%:*}.token"
    done
  )
  cp "$tmp/data/tls/ca.pem" "$tmp/ca.pem"
  docker run --detach --name "$name-server" "${mine[@]}" --publish 127.0.0.1:18445:8445 "$image" \
    serve --data data --stop-log "$stop_log" --rules rules.toml --tokens tokens.toml \
    --tls-cert tls/cert.pem --tls-key tls/key.pem --allow-stop-log-on-same-volume \
    --listen 0.0.0.0:8445 --metrics 127.0.0.1:9095 >/dev/null
  cleanup+=("docker rm --force $name-server")
  wait_for 30 healthy "$name-server"
  play "$tmp/consent-client/consent-client" https://localhost:18445
  docker kill --signal HUP "$name-server" >/dev/null
  play "$tmp/consent-client/consent-client" https://localhost:18445
  docker stop "$name-server" >/dev/null
  [ "$(docker inspect "$name-server" --format '{{.State.ExitCode}}')" = 0 ] || fail "the container did not end well"
  docker run --rm "${mine[@]}" "$image" verify --data data --stop-log "$stop_log" | grep '^ok: '

  # Named volumes have the user of the image.
  cleanup+=("docker volume rm $name-data $name-log")
  docker run --rm "${confined[@]}" --volume "$name-data:/var/lib/consent-server" \
    --volume "$name-log:/var/lib/consent-stop-log" "$image" init --data data --stop-log "$stop_log"
  if docker run --rm "${confined[@]}" --entrypoint /usr/local/bin/consent-health "$image"; then
    fail "the health check passes without a server"
  fi
}

# The last versions whose database has the format before this one, as they were published.
older=(consent-server:0.4.3 consent-client:0.4.2)
older_packages() {
  local one program version
  for one in "${older[@]}"; do
    program="${one%:*}" version="${one#*:}"
    curl --fail --silent --show-error --location --remote-name --output-dir "$tmp" \
      "https://github.com/NormB/consent-server/releases/download/$program-v$version/${program}_$version-1_$arch.deb"
  done
}

# The steps of https://consent-server.com/docs/service/ with the packages of an older
# version, and then those of https://consent-server.com/docs/update-0-5/ with the new ones.
debian() {
  local as_consent=(sudo -u consent consent-server) right
  older_packages
  sudo apt-get install --yes --quiet "$tmp"/consent-{server,client}_*.deb
  if systemctl --quiet is-active consent-server; then fail "the package starts the server by itself"; fi
  sudo stat --format '%U:%G %a %n' /etc/consent-server /var/lib/consent-server | tee "$tmp/made"
  [ "$(grep -c '^consent:consent 700 ' "$tmp/made")" = 2 ] || fail "the directories are wrong"

  # The other disk.
  sudo mkdir -p /srv/consent-stop-log
  sudo mount -t tmpfs -o size=64m,mode=0700 tmpfs /srv/consent-stop-log
  sudo chown consent:consent /srv/consent-stop-log
  "${as_consent[@]}" init --data /var/lib/consent-server/data --stop-log /srv/consent-stop-log/log
  "${as_consent[@]}" cert create --name localhost --dir /etc/consent-server/tls
  write_rules | sudo -u consent tee /etc/consent-server/rules.toml >/dev/null
  (
    umask 077
    for right in phone:evidence recorder:ask; do
      "${as_consent[@]}" token create --tokens /etc/consent-server/tokens.toml \
        --name "${right%:*}" --right "${right#*:}" > "$tmp/${right%:*}.token"
    done
  )
  sudo cat /etc/consent-server/tls/ca.pem | tee "$tmp/ca.pem" >/dev/null
  if ! sudo systemctl enable --now consent-server; then
    sudo journalctl -u consent-server --no-pager | tail -n 40
    fail "the unit does not start"
  fi
  wait_for 20 curl --fail --silent http://127.0.0.1:9095/metrics
  play consent-client https://localhost:8445
  sudo systemctl reload consent-server
  # The update: the server that runs is left alone. What was installed by hand goes before
  # the package, so it is named.
  local before
  sudo touch /usr/local/bin/consent-server /usr/local/bin/consent-client /etc/systemd/system/consent-server.service
  before="$(systemctl show --property MainPID --value consent-server)"
  sudo dpkg --install "$built"/release/consent-server_*_"$arch.deb" | tee "$tmp/update"
  sudo dpkg --install "$built"/release/consent-client_*_"$arch.deb" | tee --append "$tmp/update"
  for old in /usr/local/bin/consent-server /usr/local/bin/consent-client /etc/systemd/system/consent-server.service; do
    grep -q "WARNING: $old is" "$tmp/update" || fail "an update does not name $old, which goes before it"
  done
  sudo rm /usr/local/bin/consent-server /usr/local/bin/consent-client /etc/systemd/system/consent-server.service
  sudo systemctl daemon-reload
  grep -q 'systemctl restart consent-server' "$tmp/update" || fail "an update does not say that a restart is needed"
  [ "$(systemctl show --property MainPID --value consent-server)" = "$before" ] || fail "an update restarts the server"
  sudo systemctl stop consent-server
  "${as_consent[@]}" verify --data /var/lib/consent-server/data --stop-log /srv/consent-stop-log/log | grep '^ok: '
  # A name, as the page says it.
  sudo mkdir -p /etc/systemd/system/consent-server.service.d
  printf '[Service]\nEnvironment="CONSENT_OPTIONS=--name main"\n' |
    sudo tee /etc/systemd/system/consent-server.service.d/override.conf >/dev/null
  sudo systemctl daemon-reload
  sudo systemctl start consent-server
  systemd-analyze verify consent-server.service 2>&1 | tee "$tmp/verify"
  if grep consent-server "$tmp/verify"; then fail "systemd-analyze verify complains about the unit"; fi
  wait_for 20 curl --fail --silent http://127.0.0.1:9095/metrics
  sudo journalctl -u consent-server --no-pager -o cat | grep 'has the new format now' || fail "the database of ${older[0]} was not taken over"
  systemd-analyze security --no-pager --threshold=20 consent-server | tail -n 1
  play consent-client https://localhost:8445
  (umask 077 && "${as_consent[@]}" token create --tokens /etc/consent-server/tokens.toml --name files \
    --right record --recorder relay-1 > "$tmp/files.token")
  sudo systemctl reload consent-server
  wait_for 5 consent-client watch --url https://localhost:8445 --ca "$tmp/ca.pem" --token-file "$tmp/files.token" \
    --server main --recorder relay-1 --state "$tmp/watch.json" --once -- false
  sudo journalctl -u consent-server --no-pager -o cat | tail -n 30

  sudo apt-get purge --yes --quiet consent-server
  if systemctl --quiet is-active consent-server; then fail "the server runs without its package"; fi
  sudo test -s /var/lib/consent-server/data/consent.sqlite || fail "the package deleted the database"
  sudo test -s /srv/consent-stop-log/log/stops.log || fail "the package deleted the stop log"
}

case "${1:-}" in
  archives | image | debian) "$1" ;;
  *) echo "usage: scripts/try-programs.sh archives | image | debian" >&2; exit 2 ;;
esac
echo "try-programs: $1: ok"
