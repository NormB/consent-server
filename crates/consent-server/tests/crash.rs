// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What is there after the process was ended in the middle of its work.

mod common;

use std::io::{BufRead as _, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use common::{Files, RULES};
use consent_client::{Client, Error};
use consent_server::verify;
use serde_json::{Value, json};

/// The program, as an operator runs it.
struct Process {
    child: Child,
    url: String,
}

impl Process {
    /// With `crash` it ends itself when it comes to this point.
    fn start(files: &Files, crash: Option<&str>) -> Self {
        let tls = common::certificates();
        let mut command = Command::new(env!("CARGO_BIN_EXE_consent-server"));
        command
            .args(["serve", "--listen", "127.0.0.1:0", "--allow-stop-log-on-same-volume"])
            .arg("--data")
            .arg(files.place.join("data"))
            .arg("--stop-log")
            .arg(files.place.join("stop-log"))
            .arg("--rules")
            .arg(files.place.join("rules.toml"))
            .arg("--tokens")
            .arg(files.place.join("tokens.toml"))
            .arg("--tls-cert")
            .arg(tls.join("ml-dsa-cert.pem"))
            .arg("--tls-key")
            .arg(tls.join("ml-dsa-key.pem"))
            .stderr(Stdio::piped());
        if let Some(point) = crash {
            command.env("CONSENT_SERVER_TEST_CRASH", point);
        }
        let mut child = command.spawn().expect("the program runs");
        let mut lines = BufReader::new(child.stderr.take().expect("its text")).lines();
        let mut port = None;
        let mut said = Vec::new();
        loop {
            let Some(Ok(line)) = lines.next() else { panic!("it ended: {said:?}") };
            if let Some((_, rest)) = line.split_once("https://127.0.0.1:") {
                port = Some(rest.to_owned());
            }
            if line.ends_with("ready") {
                break;
            }
            said.push(line);
        }
        // Whatever else it says is read, so that it never waits.
        std::thread::spawn(move || lines.for_each(drop));
        Self { child, url: format!("https://localhost:{}", port.expect("a port")) }
    }

    fn client(&self, files: &Files, role: &str) -> Client {
        Client::new(&self.url, &files.tokens[role], &common::settings()).expect("a client")
    }

    fn kill(mut self) {
        // SIGKILL, as at a crash. It may be gone already.
        let _ = self.child.kill();
        self.child.wait().expect("it ends");
    }
}

/// A call with a yes. Returns its name.
fn agreed(client: &Client) -> String {
    let parties = json!({"parties": [{"kind": "human"}]});
    let call = client.request("POST", "/v1/sessions", &parties).expect("a session");
    let call = call["session"].as_str().expect("a name").to_owned();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).expect("a time");
    let body = json!({
        "party": 0, "answers": {"record": true}, "by": "key-press",
        "at": common::text(u64::try_from(now.as_millis()).expect("a time")),
        "prompt": {"id": "x", "version": 1, "language": "en"},
    });
    client.request("POST", &format!("/v1/sessions/{call}/evidence"), &body).expect("filed");
    call
}

fn ask(client: &Client, call: &str) -> Value {
    let body = json!({"purpose": "record", "session": call, "used_by": "a test"});
    client.request("POST", "/v1/decisions", &body).expect("an answer")
}

fn withdraw(client: &Client, call: &str) -> Result<Value, Error> {
    client.request("POST", "/v1/withdrawals", &json!({"session": call, "party": 0}))
}

#[test]
fn a_withdrawal_survives_a_crash_or_was_not_confirmed() {
    let files = Files::new("crash", RULES);
    for point in ["after-stop-log", "before-commit", "after-commit"] {
        let process = Process::start(&files, None);
        let call = agreed(&process.client(&files, "switchboard"));
        assert_eq!(ask(&process.client(&files, "recorder"), &call)["allow"], true);
        process.kill();
        let process = Process::start(&files, Some(point));
        let answer = withdraw(&process.client(&files, "website"), &call);
        assert!(matches!(answer, Err(Error::NoAnswer(_))), "{point}: {answer:?}");
        process.kill();
        // Nobody was told that it is done, and it is in force: it was in the stop log.
        let process = Process::start(&files, None);
        let answer = ask(&process.client(&files, "recorder"), &call);
        assert_eq!(common::why(&answer), ["withdrawn"], "{point}");
        process.kill();
    }

    // Ended at any moment.
    for round in 0..8 {
        let process = Process::start(&files, None);
        let switchboard = process.client(&files, "switchboard");
        let calls: Vec<_> = (0..12).map(|_| agreed(&switchboard)).collect();
        let website = process.client(&files, "website");
        let done = std::thread::scope(|scope| {
            let stops = scope.spawn(|| {
                let done = calls.iter().take_while(|call| withdraw(&website, call).is_ok());
                done.count()
            });
            std::thread::sleep(Duration::from_millis(3 + 17 * round));
            process.kill();
            stops.join().expect("no panic")
        });
        let process = Process::start(&files, None);
        let recorder = process.client(&files, "recorder");
        for (number, call) in calls.iter().enumerate() {
            let answer = ask(&recorder, call);
            if number < done {
                assert_eq!(common::why(&answer), ["withdrawn"], "{number} of {done}");
            }
        }
        process.kill();
    }
    verify(&files.place.join("data"), Some(&files.place.join("stop-log")), None)
        .expect("a good journal");
    std::fs::remove_dir_all(&files.place).expect("removed");
}
