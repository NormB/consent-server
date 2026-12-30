#!/usr/bin/env python3
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Writes the seeds of the fuzz targets, and the certificates they are checked with.

  fuzz/make_seeds.py PROGRAM

PROGRAM is a built `consent-server`. Its `stir-test` makes a test authority, whose
certificates go to fuzz/authority/ and into the seeds of `certificate`, `identity` and
`trust_list`. Its keys are not kept, so a second run makes other certificates, and these
three have to be made together. Needs `openssl` on the PATH.
"""

import base64
import hashlib
import hmac
import json
import pathlib
import re
import struct
import subprocess
import sys
import tempfile
import time

FUZZ = pathlib.Path(__file__).resolve().parent
SEEDS = FUZZ / "seeds"
AUTHORITY = FUZZ / "authority"
PEM = re.compile(r"-----BEGIN CERTIFICATE-----.*?-----END CERTIFICATE-----\n", re.S)


def save(target, name, data):
    """One seed."""
    place = SEEDS / target / name
    place.parent.mkdir(parents=True, exist_ok=True)
    place.write_bytes(data if isinstance(data, bytes) else data.encode())


def ders(text):
    """Each certificate of a PEM text, in DER."""
    return [
        subprocess.run(
            ["openssl", "x509", "-outform", "DER"], input=pem.encode(), stdout=subprocess.PIPE, check=True
        ).stdout
        for pem in PEM.findall(text)
    ]


def item(tag, *parts):
    """One item of DER, shorter than 128 bytes."""
    content = b"".join(parts)
    assert len(content) < 128, "a longer item has another form"
    return bytes([tag, len(content)]) + content


def parts(*tokens):
    """Tokens that `consent_fuzz::tokens` puts together: nothing in this repository looks
    like a token that somebody could use."""

    def text(part):
        return base64.urlsafe_b64decode(part + "==").decode()

    lines = []
    for token in tokens:
        header, claims, rest = token.split(".", 2)
        lines += [text(header), text(claims), rest]
    return "\x01" + "\n".join(lines)


def signed_numbers(program):
    """What the test authority makes: certificates, lists and tokens."""
    with tempfile.TemporaryDirectory() as scratch:
        made = pathlib.Path(scratch) / "authority"

        def run(*arguments):
            done = subprocess.run([program, "stir-test", *arguments], stdout=subprocess.PIPE, check=True)
            return done.stdout.decode()

        run("create", "--dir", str(made), "--days", "30")
        texts = {path.name: path.read_text() for path in made.iterdir() if path.is_file()}
        AUTHORITY.mkdir(exist_ok=True)
        # A minute later, so that no certificate begins after it.
        (AUTHORITY / "now").write_text(f"{int(time.time()) + 60}\n")
        listed = json.loads(texts["ca-list.json"])["caList"]
        root = ders("".join(json.loads(parts(listed).split("\n")[1])["trustList"]))[0]
        (AUTHORITY / "root.der").write_bytes(root)
        for name, file in [
            ("provider", "provider.pem"),
            ("list-signer", "ca-list-signer.pem"),
            ("revoked-signer", "revoked-signer.pem"),
        ]:
            (AUTHORITY / f"{name}.der").write_bytes(ders(texts[file])[0])
        save("certificate", "chain", b"".join(ders(texts["provider.pem"])))
        save("certificate", "chain-pem", texts["provider.pem"])
        save("certificate", "unknown-authority", b"".join(ders(texts["unknown.pem"])))
        save("certificate", "root-alone", root)
        save("trust_list", "authorities", parts(listed))
        save("trust_list", "answer", json.dumps({"status": "success", "caList": "e30.e30.AA"}))
        save("trust_list", "revoked", texts["revoked.crl"])

        def token(case, attestation):
            return run(
                "identity", "--dir", str(made), "--from", "+12025550100", "--to", "+12025550101",
                "--attestation", attestation, "--case", case,
            ).strip()

        good = token("good", "A")
        save("identity", "good", parts(good))
        save("identity", "broken-signature", parts(token("broken-signature", "B")))
        save("identity", "two-headers", parts(good, good))
        save("identity", "quoted-and-spaced", parts(good.replace("ppt=shaken", ' PPT = "shaken" ; more=1')))
        div = base64.urlsafe_b64encode(b'{"alg":"ES256","ppt":"div","typ":"passport","x5u":"https://localhost:1/x"}')
        first = div.decode().rstrip("=") + ".e30.AA;info=<x>;ppt=div"
        save("identity", "another-type-first", parts(first, good))
        save("identity", "not-in-parts", "e30.e30.AA;info=<x>;alg=ES256;ppt=shaken")


def number_lists():
    """`TNAuthList`: a code, a range and a number."""
    code = item(0xA0, item(0x16, b"TEST"))
    few = item(0xA1, item(0x30, item(0x16, b"12025550100"), item(0x02, b"\x64")))
    one = item(0xA2, item(0x16, b"12025550100"))
    save("number_list", "code", item(0x30, code))
    save("number_list", "range", item(0x30, few))
    save("number_list", "number", item(0x30, one))
    save("number_list", "all", item(0x30, code, few, one))
    # The same, with the length in the longer form.
    save("number_list", "long-form", b"\x30\x82\x00" + bytes([len(one)]) + one)
    name = item(0x30, item(0x31, item(0x30, item(0x06, b"\x55\x04\x03"), item(0x0C, b"TEST ONLY"))))
    save("trust_list", "names", item(0x30, item(0x82, b"x.example"), item(0xA4, name)))


def ng():
    """Answers of rtpengine."""
    save("ng_answer", "ok", "d6:result2:oke")
    save("ng_answer", "unknown-call", "d12:error-reason15:Unknown call-id6:result5:errore")
    save("ng_answer", "refused", "d12:error-reason14:No such option6:result5:errore")
    streams = "4:tagsd3:abcd6:mediasld5:indexi1e7:streamsld10:local porti30000eeee3:tag3:abcee"
    save("ng_answer", "query", f"d7:createdi1800000000e6:result2:ok{streams}e")
    save("ng_answer", "lists-in-lists", "d1:x" + "l" * 30 + "e" * 30 + "6:result2:oke")
    save("ng_answer", "too-deep", "d1:x" + "l" * 65000)
    # As long as a datagram can be: no input gets longer than the longest seed.
    save("ng_answer", "longest", f"d6:result2:ok4:text65475:{'x' * 65475}e")


def recordings():
    """Classic pcap files, one packet each second."""
    now = int((AUTHORITY / "now").read_text())
    for name, order, magic, unit in [
        ("little-endian", "<", 0xA1B2C3D4, 1),
        ("nanoseconds", "<", 0xA1B23C4D, 1000),
        ("big-endian", ">", 0xA1B2C3D4, 1),
    ]:
        file = struct.pack(order + "IHHiIII", magic, 2, 4, 0, 0, 65535, 1)
        for second in range(4):
            sound = bytes([0x80, 0, 0, second]) + bytes(8) + b"\xff" * 20
            file += struct.pack(order + "IIII", now + second, 500_000 * unit, len(sound), len(sound)) + sound
        save("recording", name, b"\x01\x03" + file)
        save("recording", f"{name}-cut", b"\x00\x09" + file[:-7])


def stop_logs():
    """The files of a stop log, with the key of `fuzzing::stop_log`."""

    def text(data):
        return base64.urlsafe_b64encode(data).decode().rstrip("=")

    lines, before = "", bytes(48)
    for number, act in enumerate([b"one", b"two, erased", b"three"], 1):
        digest = hashlib.sha384(act).digest()
        before = hmac.new(b"\x07" * 48, before + struct.pack(">Q", number) + digest, hashlib.sha384).digest()
        lines += f"{number} {'-' if number == 2 else text(act)} {text(digest)} {text(before)}\n"
    position = f"epoch {3:020}\n"
    save("stop_log", "three-acts", f"{lines}\0header.payload.signature\n\0{position}")
    save("stop_log", "new", f"\0\0{position}")
    place = f"epoch {2:020}"
    code = hmac.new(b"\x07" * 48, b"said again" + place.encode() + b"rec_a", hashlib.sha384).digest()
    again = f"rec_a {text(code)} {place}\n"
    save("stop_log", "said-again", f"{lines}\0\0{position}\0{again}{again}")
    save("stop_log", "unfinished-line", f"{lines}4 dGhy\0one\ntwo\0{position}")
    save("stop_log", "damaged-line", f"{lines.replace('3 ', '4 ')}\0\0{position}")


def texts():
    """What contacts answer, and texts to sign."""
    for name, said in [
        ("code", "7K3M 482913"),
        ("no", "No, that was not me!"),
        ("stop", "stop."),
        ("opt-out", "Opt out"),
        ("long", "a " * 150),
        ("other-letters", "ДА 482913 ✓"),
        (
            "question",
            '[{"items":[{"purpose":"record","recipient":null,"scope":"all","detail":null}],'
            '"link":false,"rules":1},{"kind":"staff-login"}]',
        ),
    ]:
        save("confirmation", name, said)
    receipt = '{"number":"x","references":["y"],"ends":"2027-01-01T00:00:00Z"}'
    save("receipt", "header", b"\x01\x00\x05" + receipt.encode())
    save("receipt", "text", b"\x01\x00\x80" + receipt.encode())
    save("receipt", "signature", b"\x01\x10\x00" + receipt.encode())
    save("receipt", "not-signed", b"\0\0\0" + b"e30." + b"A" * 4412)


def main(arguments):
    """Writes everything."""
    if len(arguments) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    signed_numbers(arguments[0])
    number_lists()
    ng()
    recordings()
    stop_logs()
    texts()
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
