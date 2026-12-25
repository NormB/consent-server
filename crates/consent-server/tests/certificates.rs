// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The certificates that the program makes, and two of them in one file.

mod common;

use std::io::{BufRead as _, BufReader};
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use common::{Files, RULES};
use consent_client::{Client, Settings};
use rustls::SignatureScheme;
use rustls::crypto::aws_lc_rs::default_provider;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use serde_json::Value;
use x509_parser::parse_x509_certificate;

/// The program. It ends with the test, also when that fails.
struct Process {
    child: Child,
    lines: Receiver<String>,
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Process {
    /// With `cert.pem` and `key.pem` from the place of these files.
    fn start(files: &Files) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_consent-server"));
        command.args(["serve", "--listen", "127.0.0.1:0", "--allow-stop-log-on-same-volume"]);
        for (option, name) in [
            ("--data", "data"),
            ("--stop-log", "stop-log"),
            ("--rules", "rules.toml"),
            ("--tokens", "tokens.toml"),
            ("--tls-cert", "cert.pem"),
            ("--tls-key", "key.pem"),
        ] {
            command.arg(option).arg(files.place.join(name));
        }
        let mut child = command.stderr(Stdio::piped()).spawn().expect("the program runs");
        let text = BufReader::new(child.stderr.take().expect("its text"));
        let (sender, lines) = channel();
        std::thread::spawn(move || {
            text.lines().map_while(Result::ok).try_for_each(|line| sender.send(line))
        });
        Self { child, lines }
    }

    /// What it writes, up to a line with `text`.
    fn says(&self, text: &str) -> Vec<String> {
        let mut said = Vec::new();
        loop {
            let line = self.lines.recv_timeout(Duration::from_secs(30));
            said.push(line.unwrap_or_else(|_| panic!("no \"{text}\" in {said:?}")));
            if said.last().is_some_and(|line| line.contains(text)) {
                return said;
            }
        }
    }

    fn reload(&self) {
        let id = self.child.id().to_string();
        assert!(Command::new("kill").args(["-HUP", &id]).status().expect("kill runs").success());
    }
}

/// Runs `cert create` for a new directory, and returns that.
fn create(more: &[&str]) -> PathBuf {
    let place = common::directory("made").join("tls");
    let made = run_create(&place, more);
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    place
}

fn run_create(place: &Path, more: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_consent-server"));
    command.args(["cert", "create", "--name", "localhost", "--dir"]).arg(place).args(more);
    command.output().expect("the program runs")
}

fn names(place: &Path) -> Vec<String> {
    let mut names: Vec<_> = std::fs::read_dir(place)
        .expect("a directory")
        .map(|entry| entry.expect("a file").file_name().into_string().expect("a name"))
        .collect();
    names.sort_unstable();
    names
}

/// Makes both certificates and puts them into `place`. Returns the authority of the
/// classical one and that of the other.
fn both_in_one_file(place: &Path) -> [String; 2] {
    let made = create(&[]);
    for name in ["cert.pem", "key.pem"] {
        std::fs::copy(made.join(name), place.join(name)).expect("copied");
    }
    let all = std::fs::read_to_string(made.join("ca.pem")).expect("a file");
    let second = all.rfind("-----BEGIN").expect("two authorities");
    [all[..second].to_owned(), all[second..].to_owned()]
}

/// The address of the server, from what it said.
fn url(said: &[String]) -> String {
    let port = said.iter().find_map(|line| line.split_once("https://127.0.0.1:"));
    format!("https://localhost:{}", port.expect("an address").1)
}

/// Whether the client of this project gets an answer when it trusts this authority only.
fn answers(url: &str, authority: &str, require_post_quantum_certificate: bool) -> bool {
    let ca = Some(authority.to_owned());
    let settings = Settings { ca, require_post_quantum_certificate, ..Settings::default() };
    let client = Client::new(url, "none", &settings).expect("a client");
    client.request("GET", "/health", &Value::Null).is_ok()
}

#[test]
fn the_client_checks_ml_dsa_from_one_file_with_both_also_after_a_reload() {
    let files = Files::new("both", RULES);
    let [classical, ml_dsa] = both_in_one_file(&files.place);
    let process = Process::start(&files);
    let said = process.says("ready");
    for kind in ["post-quantum (ML-DSA, FIPS 204)", "classical"] {
        let line = format!("consent-server: a certificate with a key that is {kind}");
        assert!(said.contains(&line), "{said:?}");
    }
    let url = url(&said);

    assert!(answers(&url, &ml_dsa, false));
    assert!(answers(&url, &ml_dsa, true));
    // It got the one with ML-DSA, so the other authority does not help.
    assert!(!answers(&url, &classical, false));

    // Both are new.
    let [_, new_ml_dsa] = both_in_one_file(&files.place);
    process.reload();
    process.says("a key that is classical");
    let limit = std::time::Instant::now() + Duration::from_secs(30);
    while !answers(&url, &new_ml_dsa, true) {
        assert!(std::time::Instant::now() < limit, "the new certificate is not served");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!answers(&url, &ml_dsa, true));

    // One of the two is gone: what was served stays.
    let cert = std::fs::read_to_string(files.place.join("cert.pem")).expect("a file");
    let second = cert.rfind("-----BEGIN").expect("two certificates");
    std::fs::write(files.place.join("cert.pem"), &cert[..second]).expect("written");
    process.reload();
    let said = process.says("the old certificate stays");
    let line = said.last().expect("a line");
    assert!(line.contains("key.pem: private key 2 has no certificate of its own in"), "{line}");
    assert!(answers(&url, &new_ml_dsa, true));
}

#[test]
fn each_algorithm_makes_one_pair_of_files_that_the_server_takes() {
    const CLASSICAL: SignatureScheme = SignatureScheme::ECDSA_NISTP256_SHA256;
    const ML_DSA: SignatureScheme = SignatureScheme::ML_DSA_65;
    for (more, algorithms) in [
        (&[][..], &[CLASSICAL, ML_DSA][..]),
        (&["--algorithm", "both", "--days", "825"], &[CLASSICAL, ML_DSA]),
        (&["--algorithm", "es256"], &[CLASSICAL]),
        (&["--algorithm", "ml-dsa-65"], &[ML_DSA]),
        (&["--algorithm", "ml-dsa-87"], &[SignatureScheme::ML_DSA_87]),
    ] {
        let place = create(more);
        assert_eq!(names(&place), ["ca.pem", "cert.pem", "key.pem"], "{more:?}");
        let mode = place.join("key.pem").metadata().expect("a file").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let read = |name: &str| -> Vec<CertificateDer<'static>> {
            let found = CertificateDer::pem_file_iter(place.join(name)).expect("a file");
            found.collect::<Result<_, _>>().expect("certificates")
        };
        let (own, authorities) = (read("cert.pem"), read("ca.pem"));
        let keys = PrivateKeyDer::pem_file_iter(place.join("key.pem")).expect("a file");
        let keys: Vec<_> = keys.collect::<Result<_, _>>().expect("keys");
        assert_eq!([own.len(), authorities.len(), keys.len()], [algorithms.len(); 3], "{more:?}");
        for (((own, authority), key), algorithm) in
            own.iter().zip(&authorities).zip(keys).zip(algorithms)
        {
            let key = default_provider().key_provider.load_private_key(key).expect("a key");
            assert!(key.choose_scheme(&[*algorithm]).is_some(), "{more:?}");
            let (_, own) = parse_x509_certificate(own).expect("a certificate");
            let (_, authority) = parse_x509_certificate(authority).expect("a certificate");
            assert_eq!(key.public_key().expect("a key").as_ref(), own.public_key().raw);
            assert_eq!(own.issuer(), authority.subject());
        }

        let files = Files::new("made-server", RULES);
        for name in ["cert.pem", "key.pem"] {
            std::fs::copy(place.join(name), files.place.join(name)).expect("copied");
        }
        let process = Process::start(&files);
        let url = url(&process.says("ready"));
        let ca = std::fs::read_to_string(place.join("ca.pem")).expect("a file");
        assert!(answers(&url, &ca, false), "{more:?}");
        assert_eq!(answers(&url, &ca, true), algorithms != [CLASSICAL], "{more:?}");
    }
}

#[test]
fn a_file_that_is_there_is_never_overwritten() {
    for there in ["cert.pem", "key.pem", "ca.pem"] {
        let place = common::directory("there");
        std::fs::write(place.join(there), "mine").expect("written");
        let refused = run_create(&place, &[]);
        assert_eq!(refused.status.code(), Some(1));
        let error = String::from_utf8_lossy(&refused.stderr);
        assert!(error.contains(&format!("{there}: the file is there already")), "{error}");
        assert_eq!(names(&place), [there]);
        assert_eq!(std::fs::read(place.join(there)).expect("a file"), b"mine");
    }
    // A link that leads to nothing yet.
    let place = common::directory("link");
    symlink(place.join("elsewhere"), place.join("key.pem")).expect("a link");
    assert_eq!(run_create(&place, &[]).status.code(), Some(1));
    assert_eq!(names(&place), ["key.pem"]);
}
