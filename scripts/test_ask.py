# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of examples/ask.py: when it begins to record, and when it has to stop."""

import contextlib
import http.server
import importlib.util
import io
import json
import pathlib
import threading
import time
import unittest

PATH = pathlib.Path(__file__).resolve().parent.parent / "examples/ask.py"
SPEC = importlib.util.spec_from_file_location("ask", PATH)
ask = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ask)


def yes(age, epoch="e", **more):
    return 200, {"allow": True, "decision": "dec_1", "max_age_s": age, "position": {"epoch": epoch, "seq": 1}, **more}


NO = 200, {"allow": False, "reasons": [{"code": "refused"}]}


class Recorder(unittest.TestCase):
    def play(self, *answers):
        """Asks and records while the server gives `answers`, then none. What was asked, and for how long it recorded."""
        answers, asked = list(answers), []

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                self.rfile.read(int(self.headers["Content-Length"]))
                asked.append(self.path)
                if self.path.endswith("/end"):
                    status, body = 200, {}
                elif answers:
                    status, body = answers.pop(0)
                else:
                    status, body = 503, {"code": "not-ready"}
                text = json.dumps(body).encode()
                self.send_response(status)
                self.send_header("Content-Length", str(len(text)))
                self.end_headers()
                self.wfile.write(text)

            def log_message(self, *_):
                pass

        with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
            threading.Thread(target=server.serve_forever, daemon=True).start()
            client = ask.Server(f"http://127.0.0.1:{server.server_port}", None, "cst_x")
            said, begin = io.StringIO(), time.monotonic()
            with contextlib.redirect_stdout(said), contextlib.redirect_stderr(io.StringIO()):
                first = ask.ask(client, "/v1/decisions", {})
                if first:
                    ask.while_yes(client, first)
            server.shutdown()
        self.assertEqual(said.getvalue(), "RECORDING\nSTOPPED\n" if first else "")
        return asked, time.monotonic() - begin

    def test_only_a_clear_yes_begins(self):
        broken = 200, {"allow": True}
        for answer in (NO, (503, {}), broken, (200, []), yes(60, allow="true"), yes(60, allow=1), yes(60, test=True), yes(60, test=0), (500, yes(60)[1])):
            self.assertEqual(self.play(answer)[0], ["/v1/decisions"], answer)

    def test_a_no_ends_it_at_once(self):
        asked, took = self.play(yes(1), yes(1), NO)
        renew = "/v1/decisions/dec_1/renew"
        self.assertEqual(asked, ["/v1/decisions", renew, renew, "/v1/decisions/dec_1/end"])
        self.assertLess(took, 1.9)

    def test_without_an_answer_it_ends_with_the_last_yes(self):
        asked, took = self.play(yes(1))
        self.assertGreater(took, 0.99)
        self.assertLess(took, 1.9)
        self.assertEqual(asked[-1], "/v1/decisions/dec_1/end")

    def test_a_restore_ends_it(self):
        self.assertEqual(len(self.play(yes(1), yes(60, epoch="new"))[0]), 3)

    def test_plain_http_stays_on_this_machine(self):
        with self.assertRaises(SystemExit):
            ask.Server("http://192.0.2.1:8445", None, "cst_x")


if __name__ == "__main__":
    unittest.main()
