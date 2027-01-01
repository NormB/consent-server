# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
"""Tests of programs.py."""

import datetime
import pathlib
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import unittest

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import programs  # noqa: E402

TREE = """\
0|consent-client v0.1.0 (/src/crates/consent-client)|MIT OR Apache-2.0|https://example.com/
1|consent v0.1.0 (/src/crates/consent)|MIT OR Apache-2.0|https://example.com/
2|aws-lc-rs v1.2.3|ISC|https://example.com/
1|ureq v3.0.0|MIT/Apache-2.0|
2|aws-lc-rs v1.2.3 (*)|ISC|https://example.com/
"""
TIME = datetime.datetime(2027, 1, 31, tzinfo=datetime.timezone.utc)


class Programs(unittest.TestCase):
    def test_sbom_has_each_crate_once_and_what_it_needs(self):
        packages, needs = programs.parse_tree(TREE)
        bill = programs.sbom(packages, needs, {("ureq", "3.0.0"): "aa"}, "some-target", TIME)
        self.assertEqual(bill["metadata"]["component"]["purl"], "pkg:cargo/consent-client@0.1.0")
        self.assertEqual([c["name"] for c in bill["components"]], ["aws-lc-rs", "consent", "ureq"])
        ureq = bill["components"][2]
        self.assertEqual(ureq["licenses"], [{"expression": "MIT OR Apache-2.0"}])
        self.assertEqual(ureq["hashes"], [{"alg": "SHA-256", "content": "aa"}])
        self.assertEqual(
            {d["ref"]: d["dependsOn"] for d in bill["dependencies"]},
            {
                "pkg:cargo/consent-client@0.1.0": ["pkg:cargo/consent@0.1.0", "pkg:cargo/ureq@3.0.0"],
                "pkg:cargo/consent@0.1.0": ["pkg:cargo/aws-lc-rs@1.2.3"],
                "pkg:cargo/ureq@3.0.0": ["pkg:cargo/aws-lc-rs@1.2.3"],
                "pkg:cargo/aws-lc-rs@1.2.3": [],
            },
        )

    def test_licenses_have_each_text_once_and_none_is_missing(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            for name, file, text in [("a", "LICENSE-MIT", "one"), ("b", "COPYING", "one\n"), ("c", "README", "x")]:
                (root / name).mkdir()
                (root / name / file).write_text(text)
            where = {(name, "1.0.0"): root / name for name in "abc"}
            text = programs.licenses([("a", "1.0.0"), ("b", "1.0.0")], where)
            self.assertEqual(text.count("one"), 1)
            self.assertIn("a 1.0.0, b 1.0.0", text)
            with self.assertRaises(programs.Refused):
                programs.licenses([("c", "1.0.0")], where)

    def test_the_same_files_give_the_same_archive(self):
        with tempfile.TemporaryDirectory() as directory:
            one, two = pathlib.Path(directory, "one.tar.gz"), pathlib.Path(directory, "two.tar.gz")
            programs.write_archive(one, {"d/b": (0o644, b"text"), "d/a": (0o755, b"program")}, TIME)
            programs.write_archive(two, {"d/a": (0o755, b"program"), "d/b": (0o644, b"text")}, TIME)
            self.assertEqual(one.read_bytes(), two.read_bytes())
            with tarfile.open(one) as archive:
                self.assertEqual([(m.name, m.mode) for m in archive], [("d/a", 0o755), ("d/b", 0o644)])

    @unittest.skipUnless(shutil.which("dpkg-deb"), "dpkg-deb is not here")
    def test_the_package_has_the_program_of_the_archive_and_no_file_of_the_administrator(self):
        text = (0o644, b"text")
        names = ("LICENSE-MIT", "LICENSE-APACHE", "LICENSES-crates.txt", "LICENSES-rust-library.html", "README.md")
        unit = (programs.ROOT / "packaging/systemd/consent-server.service").read_bytes()
        files = {name: text for name in names} | {"systemd/consent-server.service": (0o644, unit)}
        for crate in programs.CRATES:
            with self.subTest(crate=crate), tempfile.TemporaryDirectory() as directory:
                programs.WORK, before = pathlib.Path(directory), programs.WORK
                self.addCleanup(setattr, programs, "WORK", before)
                mine = {name: file for name, file in files.items() if crate == "consent-server" or "/" not in name}
                made = programs.debian_files(crate, "0.5.0-alpha.1", "arm64", mine | {crate: (0o755, b"program")})
                one, two = pathlib.Path(directory, "one.deb"), pathlib.Path(directory, "two.deb")
                # The files of the second one are written at a later second.
                programs.write_debian_package(one, made, TIME)
                time.sleep(1.1)
                programs.write_debian_package(two, made, TIME)
                self.assertEqual(one.read_bytes(), two.read_bytes())

                def ask(*words):
                    return subprocess.run(["dpkg-deb", *words], check=True, capture_output=True, text=True).stdout

                self.assertEqual(ask("--field", str(one), "Version", "Architecture"), "Version: 0.5.0~alpha.1-1\nArchitecture: arm64\n")
                listed = {line.split()[-1]: line.split()[:2] for line in ask("--contents", str(one)).splitlines()}
                self.assertEqual(listed[f"./usr/bin/{crate}"], ["-rwxr-xr-x", "root/root"])
                self.assertEqual({name.split("/")[1] for name in listed} - {""}, {"usr"})
                ask("--extract", str(one), f"{directory}/there")
                if crate == "consent-server":
                    there = pathlib.Path(directory, "there/usr/lib/systemd/system/consent-server.service").read_text()
                    self.assertIn("ExecStart=/usr/bin/consent-server serve", there)
                    self.assertNotIn("/usr/local", there)

    def test_the_files_of_another_version_go_and_those_of_the_other_program_stay(self):
        with tempfile.TemporaryDirectory() as place:
            release = pathlib.Path(place)
            older = ("consent-server-0.4.1-aarch64-unknown-linux-musl.tar.gz", "consent-server_0.4.1-1_arm64.deb")
            for name in (*older, "consent-client-0.4.2-aarch64-unknown-linux-musl.tar.gz", "SHA256SUMS"):
                (release / name).touch()
            programs.remove_older(release, "consent-server")
            self.assertEqual(
                sorted(file.name for file in release.iterdir()),
                ["SHA256SUMS", "consent-client-0.4.2-aarch64-unknown-linux-musl.tar.gz"],
            )

    def test_targets(self):
        self.assertEqual(programs.target_of("Linux", "x86_64"), "x86_64-unknown-linux-musl")
        for system, machine in [("Darwin", "arm64"), ("Linux", "riscv64"), ("Windows", "x86_64")]:
            with self.subTest(system=system, machine=machine), self.assertRaises(programs.Refused):
                programs.target_of(system, machine)


if __name__ == "__main__":
    unittest.main()
