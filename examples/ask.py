#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Reports a call to a consent-server, and records it only while the answer is yes.

  ask.py report --token-file phone.token                 prints the name of a new call
  ask.py record --token-file recorder.token SESSION      until Ctrl-C

Both take --url and --ca. It needs only Python, 3.9 or later, with OpenSSL 3.5 or later:
an older one has no ML-KEM, and the server refuses the connection.

It is an example to copy from. Put your own recorder in the place of start() and stop().
Whatever is no clear yes is a no: an error, silence, and an answer that is not understood.
"""

import argparse
import http.client
import json
import pathlib
import signal
import ssl
import sys
import time
import urllib.parse

AGAIN_S = 2  # after a no, or when no answer came
TIMEOUT_S = 5


class Server:
    def __init__(self, url, ca, token):
        self.url, self.token, self.tls = urllib.parse.urlsplit(url), token, None
        if self.url.scheme == "https":
            if ssl.OPENSSL_VERSION_INFO < (3, 5):
                sys.exit(f"ask.py: this Python has {ssl.OPENSSL_VERSION}, and ML-KEM needs OpenSSL 3.5")
            self.tls = ssl.create_default_context(cafile=ca)
            self.tls.minimum_version = ssl.TLSVersion.TLSv1_3
        elif self.url.hostname not in ("127.0.0.1", "::1"):
            sys.exit("ask.py: plain HTTP is for this machine only: the token and the call would be readable")

    def post(self, path, body, timeout=TIMEOUT_S):
        """The answer. OSError, HTTPException or ValueError if there is no good one."""
        place = (self.url.hostname, self.url.port)
        if self.tls:
            connection = http.client.HTTPSConnection(*place, timeout=timeout, context=self.tls)
        else:
            connection = http.client.HTTPConnection(*place, timeout=timeout)
        try:
            headers = {"Authorization": f"Bearer {self.token}", "Content-Type": "application/json"}
            connection.request("POST", path, json.dumps(body), headers)
            answer = connection.getresponse()
            text = answer.read()
            if answer.status != 200:
                raise ValueError(f"{answer.status}: {text.decode(errors='replace')}")
            return json.loads(text)
        finally:
            connection.close()


class Yes:
    """A yes, and until when it can be used."""

    def __init__(self, answer, sent):
        self.decision, self.epoch = answer["decision"], answer["position"]["epoch"]
        # It counts from the moment at which the question was sent, by a clock that nobody sets.
        self.ends = sent + answer["max_age_s"]
        self.renew_at = sent + answer["max_age_s"] / 2


def ask(server, path, body, timeout=TIMEOUT_S):
    """A Yes, False for a no, or None if no good answer came."""
    sent = time.monotonic()
    try:
        answer = server.post(path, body, timeout)
        test = answer.get("test")
        if test is not None and test is not False:  # it says nothing about anybody
            print("no: the server runs with an emulation, for tests", file=sys.stderr)
            return False
        if answer["allow"] is True:  # and nothing else is a yes
            return Yes(answer, sent)
        print("no:", ", ".join(one["code"] for one in answer["reasons"]), file=sys.stderr)
        return False
    except (OSError, http.client.HTTPException, ValueError, KeyError, TypeError, AttributeError) as error:
        print(f"no answer: {error}", file=sys.stderr)
        return None


def start():
    print("RECORDING", flush=True)  # your recorder begins a new file here


def stop():
    print("STOPPED", flush=True)  # and closes it here


def while_yes(server, yes):
    """Records until a no comes, or until the last yes is used up."""
    start()
    try:
        while (left := yes.ends - time.monotonic()) > 0:
            wait = yes.renew_at - time.monotonic()
            if wait > 0:
                time.sleep(wait)
                continue
            # Without an answer it records on, but never longer than the yes that it has.
            new = ask(server, f"/v1/decisions/{yes.decision}/renew", {}, min(left, TIMEOUT_S))
            if new is None:
                time.sleep(max(0, min(AGAIN_S, yes.ends - time.monotonic())))
            elif new is False or new.epoch != yes.epoch:  # a no, or the database was restored
                return
            else:
                yes = new
    finally:
        stop()
        try:
            server.post(f"/v1/decisions/{yes.decision}/end", {})
        except (OSError, http.client.HTTPException, ValueError) as error:
            print(f"the end was not reported: {error}", file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description="An example of a recorder for consent-server.")
    parser.add_argument("what", choices=["report", "record"])
    parser.add_argument("session", nargs="?", help="for record: the name of the call")
    parser.add_argument("--url", default="https://localhost:8445")
    parser.add_argument("--ca", default="tls/ca.pem", help="the certificate that vouches for the server")
    parser.add_argument("--token-file", required=True, type=pathlib.Path)
    options = parser.parse_intermixed_args()
    server = Server(options.url, options.ca, options.token_file.read_text(encoding="ascii").strip())

    if options.what == "report":
        # Two people, and nobody was asked yet. Never send it twice for one call.
        call = server.post("/v1/sessions", {"parties": [{"kind": "human"}, {"kind": "human"}]})
        print(call["session"])
        return
    if not options.session:
        parser.error("record needs the name of a call")
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    question = {"purpose": "record", "session": options.session, "used_by": "ask.py"}
    while True:
        yes = ask(server, "/v1/decisions", question)
        if yes:
            while_yes(server, yes)
        time.sleep(AGAIN_S)


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        pass
