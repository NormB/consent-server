#!/bin/sh
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
#
# A trial of consent-server on this machine, with a call of two people and without a
# telephone system. Not for real calls.
#
#   sh try.sh          makes the folder consent-try and runs the server until Ctrl-C
#   sh try.sh --play   also plays the call, then stops the server and removes the folder
#
# It needs consent-server, consent-client and jq. It writes only into consent-try,
# listens only on 127.0.0.1, and prints each command before it runs it.
# https://consent-server.com/docs/by-hand/ explains each step.
set -eu

folder=consent-try
play=no
case "$*" in
  "") ;;
  --play) play=yes ;;
  *) echo "usage: sh try.sh [--play]" >&2; exit 2 ;;
esac
for program in consent-server consent-client jq; do
  command -v "$program" > /dev/null || { echo "try.sh: $program: command not found" >&2; exit 1; }
done
[ ! -e "$folder" ] || { echo "try.sh: $folder is there already. If a trial still runs, stop it with Ctrl-C. Then: rm -r $folder" >&2; exit 1; }

# Prints a command, then runs it.
run() {
  printf '$ %s\n' "$1"
  eval "$1"
}

server=
finish() {
  status=$?
  trap - EXIT INT TERM
  if [ -n "$server" ]; then
    kill "$server" 2> /dev/null || true
    wait "$server" 2> /dev/null || true
  fi
  # A trial that did not get so far leaves nothing.
  if [ "$play" = yes ] || [ "$ready" = no ]; then
    cd ..
    rm -r "$folder"
    echo "The server is stopped, and $folder is removed."
  else
    echo "The server is stopped. To remove all of the trial: rm -r $folder"
  fi
  exit "$status"
}

echo "THIS IS A TRIAL, for this machine only and not for real calls."
echo "All of it is in the folder $folder. To remove it: rm -r $folder"
echo
run 'mkdir consent-try'
run 'cd consent-try'
ready=no
trap finish EXIT
trap 'exit 0' INT TERM

run 'umask 077'
run 'consent-server cert create --name localhost --dir tls'
run 'consent-server init --data data --stop-log stop-log'

echo "(writes rules.toml)"
cat > rules.toml <<'END'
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
run 'consent-server check-rules rules.toml'
run 'consent-server token create --tokens tokens.toml --name phone --right evidence > phone.token'
run 'consent-server token create --tokens tokens.toml --name recorder --right ask --right record > recorder.token'

echo "(writes the scripts phone, press and may-i)"
cat > phone <<'END'
#!/bin/sh
# phone METHOD ADDRESS [JSON]: sends a request as the telephone system
exec consent-client request --url https://localhost:8445 --ca tls/ca.pem \
  --token-file phone.token "$@"
END
cat > press <<'END'
#!/bin/sh
# press LINE ANSWER: whoever is on this line pressed 1 (true) or 2 (false)
exec ./phone POST "/v1/sessions/$(cat call)/evidence" '{
  "party": '"$1"', "answers": {"record": '"$2"'}, "by": "key-press",
  "at": "'"$(date -u +%Y-%m-%dT%H:%M:%SZ)"'",
  "prompt": {"id": "record-en", "version": 1, "language": "en"}}'
END
cat > may-i <<'END'
#!/bin/sh
# may-i: asks as the recorder whether this call may be recorded
exec consent-client ask --url https://localhost:8445 --ca tls/ca.pem \
  --token-file recorder.token --session "$(cat call)" --purpose record
END
run 'chmod +x phone press may-i'

serve='consent-server serve --data data --stop-log stop-log \
  --rules rules.toml --tokens tokens.toml \
  --tls-cert tls/cert.pem --tls-key tls/key.pem \
  --allow-stop-log-on-same-volume'
printf '$ %s\n' "$serve"
eval "exec $serve" > server.log 2>&1 &
server=$!
echo "$server" > server.pid
until grep -qs '^consent-server: ready$' server.log; do
  if ! kill -0 "$server" 2> /dev/null; then
    echo "try.sh: the server did not start:" >&2
    cat server.log >&2
    exit 1
  fi
  sleep 1
done
echo "(it runs, and writes to $folder/server.log. Its process number is in server.pid)"
run './phone GET /health'
run './phone POST /v1/sessions '\''{"parties": [{"kind": "human"}, {"kind": "human"}]}'\'' > call.json'
run 'cat call.json'
run 'jq -r .session call.json > call'
ready=yes

if [ "$play" = no ]; then
  echo
  echo "READY. Two people are in a call. Open a second terminal:"
  echo "  cd '$PWD'"
  echo "  ./may-i           may this call be recorded?"
  echo "  ./press 0 true    the caller (line 0) presses 1 for yes. The other one is line 1"
  echo "  ./press 0 false   the caller presses 2 for no"
  echo "Ctrl-C here stops the server."
  wait "$server" || true
  echo "try.sh: the server ended by itself:" >&2
  tail -n 1 server.log >&2
  exit 1
fi

# Asks, and compares the answer with what has to come.
expect() {
  echo
  echo "$2"
  run './may-i > answer.json || true'
  run "jq -c '{allow, max_age_s, reasons}' answer.json"
  [ "$(jq .allow answer.json)" = "$1" ] || { echo "try.sh: this should be $1" >&2; exit 1; }
}
expect false "Nobody was asked yet: no."
echo
run './press 0 true'
expect false "Only the caller agrees: no."
echo
run './press 1 true'
expect true "Both agree: yes, for 60 seconds."
echo
run './press 0 false'
expect false "The caller presses 2: no."
echo
run 'sleep 1'
run './press 0 true'
expect true "The caller agrees again, after the no: yes."
echo
