// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The rules for a recorder in docs/spec.md, with the program as an operator runs it.
#![cfg(target_os = "linux")]

#[path = "../../consent-server/tests/common/mod.rs"]
mod common;
mod relay;

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{Files, Server};
use relay::{Relay, times};
use serde_json::{Value, json};

/// A yes that lives 6 seconds, so that a test can wait for its end.
const LIFE: Duration = Duration::from_secs(6);
const RULES: &str = "
version = 1
[purpose.record]
about = 'participant'
max_age_s = 6
[purpose.share]
about = 'participant'
max_age_s = 0
";

struct Scene {
    server: Server,
    relay: Relay,
    out: PathBuf,
    gate: Option<Child>,
}

impl Scene {
    fn new(name: &str) -> Self {
        Self::on(Server::on(Files::new(name, RULES), 0))
    }

    fn on(server: Server) -> Self {
        let relay = Relay::new(&server.files.place);
        let out = server.files.place.join("out");
        fs::create_dir(&out).expect("a directory");
        for (role, token) in &server.files.tokens {
            let path = server.files.place.join(format!("{role}.token"));
            fs::write(&path, token).expect("a token");
            let mode = std::os::unix::fs::PermissionsExt::from_mode(0o600);
            fs::set_permissions(&path, mode).expect("the rights");
        }
        Self { server, relay, out, gate: None }
    }

    /// The program, with how to reach the server.
    fn command(&self, name: &str) -> Command {
        self.command_as("recorder", name)
    }

    fn command_as(&self, role: &str, name: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_consent-client"));
        command.args([name, "--url", &self.server.url]);
        let token = self.server.files.place.join(format!("{role}.token"));
        command.arg("--token-file").arg(token);
        command.arg("--ca").arg(common::certificates().join("ca.pem"));
        command
    }

    fn gate_command(&self) -> Command {
        let mut command = self.command("gate");
        command.args(["--recorder", "relay-1"]);
        command.args(["--rtpengine", &self.relay.address.to_string()]);
        command.arg("--recording-dir").arg(&self.relay.recording_dir);
        command.arg("--out").arg(&self.out);
        command
    }

    fn start_gate(&mut self) {
        self.gate = Some(self.gate_command().spawn().expect("the gate runs"));
    }

    /// Two people talk, and the switchboard tells the server. Returns the session.
    fn call(&mut self, id: &str) -> String {
        // The same rtpengine can have calls of an earlier test.
        let id = format!("{id}-{}@192.0.2.1", std::process::id());
        self.relay.call(&id);
        let parties = json!([{"kind": "human"}, {"kind": "machine"}]);
        let body = json!({"call_ids": [id], "recorder": "relay-1", "parties": parties});
        let answer = self.server.post("switchboard", "/v1/sessions", &body).expect("a session");
        answer["session"].as_str().expect("a name").to_owned()
    }

    fn press(&self, call: &str, yes: bool) {
        self.server.press(call, 0, &json!({"record": yes})).expect("filed");
    }

    fn is_recording(&self) -> bool {
        !self.relay.files().is_empty()
    }

    /// Waits until this is so, and says how long that took.
    fn until(&self, what: &str, longest: Duration, is_so: impl Fn(&Self) -> bool) -> Duration {
        let start = Instant::now();
        while !is_so(self) {
            assert!(start.elapsed() < longest, "{what}: not after {longest:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
        start.elapsed()
    }

    fn recorded(&self) {
        self.until("it records", Duration::from_secs(8), Self::is_recording);
        // Some packets.
        std::thread::sleep(Duration::from_millis(1500));
    }

    /// What has left the closed folder, in the order of time.
    fn handed_on(&self) -> Vec<PathBuf> {
        let entries = self.out.read_dir().expect("a directory");
        let mut files: Vec<_> = entries.map(|entry| entry.expect("an entry").path()).collect();
        files.retain(|path| path.extension().is_some_and(|end| end == "pcap"));
        files.sort();
        files
    }

    fn closed(&self) -> usize {
        let place = self.relay.recording_dir.join("consent-gate").join("closed");
        place.read_dir().map_or(0, Iterator::count)
    }

    /// The names of the stretches that are being recorded.
    fn open_stretches(&self) -> Vec<String> {
        let place = self.relay.recording_dir.join("consent-gate").join("stretches");
        let Ok(entries) = place.read_dir() else { return Vec::new() };
        let texts = entries.filter_map(|entry| fs::read_to_string(entry.ok()?.path()).ok());
        let stretches = texts.filter_map(|text| serde_json::from_str::<Value>(&text).ok());
        let open = stretches.filter(|stretch| stretch["stopped"] == false);
        open.map(|stretch| stretch["id"].to_string()).collect()
    }

    fn supervisor(&self) -> u32 {
        self.gate.as_ref().expect("a gate").id()
    }

    fn worker(&self) -> u32 {
        let supervisor = self.supervisor().to_string();
        let is_child = |id: &u32| {
            // After the name, which is in brackets: the state and the parent.
            let text = fs::read_to_string(format!("/proc/{id}/stat")).unwrap_or_default();
            let rest = text.rsplit_once(") ").map(|(_, rest)| rest.to_owned());
            rest.is_some_and(|rest| rest.split(' ').nth(1) == Some(supervisor.as_str()))
        };
        let entries = fs::read_dir("/proc").expect("the processes");
        let mut ids =
            entries.filter_map(|entry| entry.ok()?.file_name().to_str()?.parse::<u32>().ok());
        ids.find(is_child).expect("a worker")
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        if let Some(mut gate) = self.gate.take() {
            signal("TERM", gate.id());
            let _ = gate.wait();
        }
    }
}

fn signal(name: &str, process: u32) {
    let done = Command::new("kill").args(["-s", name, &process.to_string()]).status();
    assert!(done.expect("kill runs").success() || name == "TERM", "{name} {process}");
}

#[test]
fn nothing_is_recorded_before_the_yes() {
    let mut scene = Scene::new("gate-before");
    scene.start_gate();
    let call = scene.call("before");
    let watch = Instant::now();
    while watch.elapsed() < Duration::from_secs(2) {
        assert!(!scene.is_recording(), "nobody has agreed");
        std::thread::sleep(Duration::from_millis(20));
    }
    let before = scene.server.now();
    scene.press(&call, true);
    scene.recorded();
    scene.press(&call, false);
    let after = scene.server.now();
    let took = scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
    eprintln!("stopped {took:?} after the no");
    scene.until("it is handed on", Duration::from_secs(4), |scene| scene.closed() == 0);
    let files = scene.handed_on();
    assert_eq!(files.len(), 1, "{files:?}");
    let times = times(&files[0]);
    assert!(times.len() > 10, "{}", times.len());
    // Not a packet from before the yes, and none from after the no.
    assert!(times.iter().all(|time| (before..=after).contains(time)), "{before} {after} {times:?}");
}

#[test]
fn a_recording_stops_by_itself_when_the_yes_has_ended() {
    let mut scene = Scene::new("gate-lease");
    scene.start_gate();
    let call = scene.call("lease");
    scene.press(&call, true);
    scene.recorded();
    // It is renewed for as long as the server answers.
    std::thread::sleep(LIFE);
    assert!(scene.is_recording());
    // Nobody tells the gate anything any more.
    scene.server.stop();
    let longest = LIFE + Duration::from_secs(1);
    let took = scene.until("it stops", longest, |scene| !scene.is_recording());
    eprintln!("stopped {took:?} after the server was gone");
    assert!(scene.handed_on().is_empty(), "nobody has said that it may leave");
    assert_eq!(scene.closed(), 1);
}

#[test]
fn each_stretch_is_a_file_of_its_own() {
    let mut scene = Scene::new("gate-stretches");
    scene.start_gate();
    let call = scene.call("stretches");
    for number in 1..=2 {
        scene.press(&call, true);
        scene.recorded();
        scene.press(&call, false);
        scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
        let handed_on = |scene: &Scene| scene.handed_on().len() == number;
        scene.until("it is handed on", Duration::from_secs(4), handed_on);
        std::thread::sleep(Duration::from_millis(1100));
    }
    let files = scene.handed_on();
    let (first, second) = (times(&files[0]), times(&files[1]));
    assert!(first.len() > 10 && second.len() > 10);
    assert!(first.last() < second.first(), "the first one was not written over");
}

#[test]
fn a_gate_that_ends_or_hangs_records_nothing() {
    let mut scene = Scene::new("gate-dies");
    scene.start_gate();
    let call = scene.call("dies");
    scene.press(&call, true);
    scene.recorded();
    // The worker is ended, and then another one hangs. The supervisor stops what was
    // open, and a new worker begins a new stretch.
    for (name, longest) in [("KILL", 2), ("STOP", 5)] {
        let (worker, open) = (scene.worker(), scene.open_stretches());
        assert_eq!(open.len(), 1, "{open:?}");
        signal(name, worker);
        let stopped = |scene: &Scene| !scene.open_stretches().contains(&open[0]);
        let took = scene.until(name, Duration::from_secs(longest), stopped);
        eprintln!("{name}: stopped after {took:?}");
        scene.until("another worker records", Duration::from_secs(8), |scene| {
            scene.open_stretches().len() == 1 && scene.is_recording()
        });
        assert_ne!(scene.worker(), worker);
    }
    // The supervisor is ended: the worker stops everything and ends too.
    let worker = scene.worker();
    signal("KILL", scene.supervisor());
    scene.gate.take().expect("a gate").wait().expect("it ends");
    let took = scene.until("KILL", Duration::from_secs(2), |scene| !scene.is_recording());
    eprintln!("supervisor: stopped after {took:?}");
    let gone = |_: &Scene| {
        let status = fs::read_to_string(format!("/proc/{worker}/status"));
        status.is_ok_and(|text| text.contains("Z (zombie)"))
            || !fs::exists(format!("/proc/{worker}")).expect("known")
    };
    scene.until("the worker ends", Duration::from_secs(5), gone);
    std::thread::sleep(Duration::from_secs(1));
    assert!(!scene.is_recording());
}

#[test]
fn what_a_gate_left_open_is_stopped_by_whoever_comes_next() {
    let mut scene = Scene::new("gate-both");
    scene.start_gate();
    let call = scene.call("both");
    scene.press(&call, true);
    scene.recorded();
    // Both processes at once, as if the machine had no memory left.
    let kill_both = |scene: &mut Scene| {
        let (worker, supervisor) = (scene.worker(), scene.supervisor());
        signal("STOP", supervisor);
        signal("KILL", worker);
        signal("KILL", supervisor);
        scene.gate.take().expect("a gate").wait().expect("it ends");
        std::thread::sleep(Duration::from_millis(500));
        assert!(scene.is_recording(), "nobody is left who could stop it");
    };
    kill_both(&mut scene);
    // What a service manager runs after the gate.
    let done = scene.gate_command().arg("--stop-only").status().expect("the program runs");
    assert!(done.success() && !scene.is_recording());
    // Or the next start.
    scene.start_gate();
    scene.recorded();
    kill_both(&mut scene);
    let open = scene.open_stretches();
    scene.start_gate();
    let stopped = |scene: &Scene| !scene.open_stretches().contains(&open[0]);
    scene.until("the next one stops it", Duration::from_secs(4), stopped);
}

/// Only with the small relay: a real one cannot be told to be silent.
#[test]
fn a_start_and_a_stop_without_an_answer_are_not_forgotten() {
    let mut scene = Scene::new("gate-silent");
    if scene.relay.real {
        return;
    }
    scene.start_gate();
    let call = scene.call("silent");
    scene.relay.silent.store(true, std::sync::atomic::Ordering::SeqCst);
    scene.press(&call, true);
    scene.until("it records", Duration::from_secs(5), Scene::is_recording);
    let first = scene.open_stretches();
    assert_eq!(first.len(), 1);
    // rtpengine records, and has said nothing. Now it answers again, and nobody agrees any
    // more.
    std::thread::sleep(Duration::from_secs(4));
    scene.press(&call, false);
    assert_eq!(scene.open_stretches(), first);
    scene.relay.silent.store(false, std::sync::atomic::Ordering::SeqCst);
    scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
    scene.until("it is closed", Duration::from_secs(2), |scene| scene.open_stretches().is_empty());
}

#[test]
fn a_gate_that_is_told_to_end_stops_first() {
    let mut scene = Scene::new("gate-term");
    scene.start_gate();
    let call = scene.call("term");
    scene.press(&call, true);
    scene.recorded();
    let mut gate = scene.gate.take().expect("a gate");
    signal("TERM", gate.id());
    assert!(gate.wait().expect("it ends").success());
    assert!(!scene.is_recording());
}

#[test]
fn only_what_everybody_agreed_to_leaves_the_closed_folder() {
    let mut scene = Scene::new("gate-closed");
    scene.start_gate();
    let call = scene.call("closed");
    scene.press(&call, true);
    scene.recorded();
    // Somebody joins. Until the gate hears of it the recording goes on.
    let path = format!("/v1/sessions/{call}/parties");
    scene.server.post("switchboard", &path, &json!({"kind": "human"})).expect("joined");
    let joined = scene.server.now();
    scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
    scene.until("it is handed on", Duration::from_secs(4), |scene| scene.handed_on().len() == 1);
    let times = times(&scene.handed_on()[0]);
    assert!(times.iter().all(|time| *time <= joined), "{joined} {times:?}");

    // A dispute: it stays until somebody has looked.
    scene.server.press(&call, 2, &json!({"record": true})).expect("filed");
    scene.recorded();
    let dispute = json!({"session": call, "party": 0});
    let opened = scene.server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!((scene.closed(), scene.handed_on().len()), (1, 1), "{opened}");

    // Somebody asks for the deletion of another call.
    let other = scene.call("deleted");
    let filed = scene.server.press(&other, 0, &json!({"record": true})).expect("filed");
    scene.recorded();
    let day = &scene.server.time()[..10];
    let body = json!({"reference": filed["reference"], "call_date": day, "delete": true});
    scene.server.post("website", "/v1/withdrawals", &body).expect("done");
    scene.until("it is deleted", Duration::from_secs(5), |scene| {
        !scene.is_recording() && scene.closed() == 1
    });
    assert_eq!(scene.handed_on().len(), 1);
}

/// The yes was there all the time. Nobody knew who else was.
#[test]
fn nothing_of_the_time_with_an_unknown_line_leaves_the_closed_folder() {
    let mut scene = Scene::new("gate-unknown");
    scene.start_gate();
    let call = scene.call("unknown");
    scene.press(&call, true);
    scene.recorded();
    let path = format!("/v1/sessions/{call}/parties");
    let robot = json!({"kind": "robot"});
    scene.server.post("switchboard", &path, &robot).expect_err("no such kind");
    let joined = scene.server.now();
    let handed_on = |count: usize| move |scene: &Scene| scene.handed_on().len() == count;
    scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
    scene.until("it is handed on", Duration::from_secs(4), handed_on(1));
    std::thread::sleep(Duration::from_millis(1100));
    let left = scene.server.now();
    scene.server.post("switchboard", &format!("{path}/2/left"), &json!({})).expect("it has left");
    scene.recorded();
    scene.press(&call, false);
    scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
    scene.until("it is handed on", Duration::from_secs(4), handed_on(2));
    let files = scene.handed_on();
    let (before, after) = (times(&files[0]), times(&files[1]));
    assert!(before.len() > 10 && before.iter().all(|time| *time <= joined), "{joined} {before:?}");
    assert!(after.len() > 10 && after.iter().all(|time| *time >= left), "{left} {after:?}");
}

#[test]
fn nothing_of_a_call_on_hold_leaves_the_closed_folder_or_is_deleted() {
    let mut scene = Scene::new("gate-held");
    scene.start_gate();
    let call = scene.call("held");
    let filed = scene.server.press(&call, 0, &json!({"record": true})).expect("filed");
    scene.recorded();
    let path = format!("/v1/sessions/{call}/hold");
    let hold = json!({"by": "A. Clerk", "reason": "legal-hold"});
    scene.server.post("staff", &path, &hold).expect("on hold");
    let day = &scene.server.time()[..10];
    let body = json!({"reference": filed["reference"], "call_date": day, "delete": true});
    scene.server.post("website", "/v1/withdrawals", &body).expect("done");
    scene.until("it stops", Duration::from_secs(4), |scene| !scene.is_recording());
    std::thread::sleep(Duration::from_secs(2));
    assert_eq!((scene.closed(), scene.handed_on().len()), (1, 0));
    // The deletion is done when nothing keeps it any more.
    scene.server.post("staff", &format!("{path}/end"), &json!({"by": "A. Clerk"})).expect("over");
    scene.until("it is deleted", Duration::from_secs(15), |scene| scene.closed() == 0);
    assert_eq!(scene.handed_on().len(), 0);
}

#[test]
fn a_recording_begins_when_the_relay_has_the_call() {
    let mut scene = Scene::new("gate-early");
    scene.start_gate();
    let id = format!("early-{}@192.0.2.1", std::process::id());
    let body = json!({"call_ids": [id], "recorder": "relay-1", "parties": [{"kind": "human"}]});
    let answer = scene.server.post("switchboard", "/v1/sessions", &body).expect("a session");
    scene.press(answer["session"].as_str().expect("a name"), true);
    std::thread::sleep(Duration::from_secs(3));
    assert!(!scene.is_recording());
    // No yes was asked for that nobody could use.
    let journal = scene.server.get("staff", "/v1/journal").to_string();
    assert!(!journal.contains("dec_"), "{journal}");
    scene.relay.call(&id);
    scene.recorded();
    let path = format!("/v1/sessions/{}/end", answer["session"].as_str().expect("a name"));
    scene.server.post("switchboard", &path, &json!({})).expect("ended");
    scene.until("the call is over", Duration::from_secs(4), |scene| !scene.is_recording());
    scene.until("it is handed on", Duration::from_secs(4), |scene| scene.handed_on().len() == 1);
}

#[test]
fn without_the_server_a_yes_lives_to_its_end_and_no_longer() {
    let mut scene = Scene::new("run");
    let call = scene.call("run");
    let run = |scene: &Scene, purpose: &str, command: &[&str]| {
        let mut run = scene.command("run");
        run.args(["--purpose", purpose, "--session", &call, "--"]).args(command);
        run.stdout(Stdio::piped()).spawn().expect("the program runs")
    };
    // Without a yes the command does not start.
    let done = run(&scene, "record", &["echo", "started"]).wait_with_output().expect("it ends");
    assert_eq!((done.status.code(), done.stdout.len()), (Some(1), 0));
    scene.server.press(&call, 0, &json!({"record": true, "share": true})).expect("filed");
    for purpose in ["record", "share"] {
        let done = run(&scene, purpose, &["echo", "started"]).wait_with_output().expect("it ends");
        assert_eq!((done.status.code(), &done.stdout[..]), (Some(0), &b"started\n"[..]));
    }
    // A long one is ended when the yes ends, and no answer is a no then.
    let start = Instant::now();
    let mut long = run(&scene, "record", &["sleep", "60"]);
    std::thread::sleep(LIFE + Duration::from_secs(1));
    assert!(long.try_wait().expect("known").is_none(), "it was renewed");
    scene.server.stop();
    let stopped = Instant::now();
    assert_eq!(long.wait().expect("it ends").code(), Some(1));
    assert!(stopped.elapsed() < LIFE + Duration::from_secs(1), "{:?}", start.elapsed());
    // Without a server nothing begins.
    let done = run(&scene, "record", &["echo", "started"]).wait_with_output().expect("it ends");
    assert_eq!((done.status.code(), done.stdout.len()), (Some(3), 0));
}

/// A server that says yes for this time. It takes each connection, and says nothing on those that
/// `is_silent` names. Returns its address, and when each question came that got the yes.
fn server_with_silence(
    max_age_s: u64,
    is_silent: fn(usize) -> bool,
) -> (String, std::sync::mpsc::Receiver<Instant>) {
    let (sender, asked) = std::sync::mpsc::channel();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("http://{}", listener.local_addr().expect("an address"));
    std::thread::spawn(move || {
        // They stay open until the test ends.
        let mut silent = Vec::new();
        for (number, stream) in listener.incoming().enumerate() {
            let mut stream = stream.expect("a connection");
            if is_silent(number) {
                silent.push(stream);
                continue;
            }
            let mut request = [0; 4096];
            let mut len = 0;
            while !request[..len].ends_with(b"}") {
                len += stream.read(&mut request[len..]).expect("a request");
            }
            let _ = sender.send(Instant::now());
            let body = json!({
                "allow": true, "decision": "dec_1", "max_age_s": max_age_s,
                "agreed_since": "2026-12-25T10:00:00Z", "position": {"epoch": "e", "seq": 1},
            });
            let body = body.to_string();
            let head = "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nconnection: close";
            write!(stream, "{head}\r\ncontent-length: {}\r\n\r\n{body}", body.len()).expect("sent");
        }
    });
    (url, asked)
}

/// The program that asks this server, and starts `sh` with this script after a yes.
fn run_with(url: &str, place: &std::path::Path, script: &str) -> Command {
    let token = place.join("token");
    fs::write(&token, "cst_test").expect("a token");
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    fs::set_permissions(&token, mode).expect("the rights");
    let mut run = Command::new(env!("CARGO_BIN_EXE_consent-client"));
    run.args(["run", "--url", url, "--allow-http"]).arg("--token-file").arg(&token);
    run.args(["--purpose", "record", "--session", "ses_1", "--", "sh", "-c", script]);
    run
}

#[test]
fn a_refusal_beside_a_stop_says_whether_the_stop_log_has_it() {
    let mut scene = Scene::new("beside");
    let call = scene.call("beside");
    let withdraw = |scene: &Scene| {
        let mut request = scene.command_as("website", "request");
        let body = json!({"session": call, "party": 0, "mood": "bad"});
        request.args(["POST", "/v1/withdrawals", &body.to_string()]);
        let output = request.output().expect("the program runs");
        assert_eq!(output.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&output.stderr).contains("400 bad-request"));
        serde_json::from_slice::<Value>(&output.stdout).expect("what counts")
    };
    let filed = withdraw(&scene);
    assert_eq!((&filed["reached"], &filed["second_copy"]), (&json!("conversation"), &json!(true)));
    assert_eq!((&filed["code"], &filed["detail"]), (&Value::Null, &Value::Null), "{filed}");

    // A server that is closed writes nothing there.
    scene.server.restart(|files| {
        fs::remove_file(files.place.join("stop-log/repeated.log")).expect("removed");
    });
    assert_eq!(withdraw(&scene)["second_copy"], false);
}

/// Whether this process is still there and does something.
fn is_running(id: &str) -> bool {
    let state = fs::read_to_string(format!("/proc/{id}/stat")).unwrap_or_default();
    state.rsplit_once(") ").is_some_and(|(_, rest)| !rest.starts_with('Z'))
}

/// However the one that asks ends, and also what the command left behind when it ended itself.
#[test]
fn a_command_ends_with_the_program_that_asks_for_it() {
    let place = common::directory("asker-gone");
    let ids = place.join("ids");
    let read = || fs::read_to_string(&ids).unwrap_or_default();
    let list = ids.display();
    let waits = format!("sleep 61 & echo $$ $! > {list}; wait");
    let leaves = format!("sleep 62 & echo $! > {list}");
    let signals = ["TERM", "INT", "HUP", "KILL"].map(|signal| (Some(signal), waits.as_str()));
    for (signal, script) in signals.into_iter().chain([(None, leaves.as_str())]) {
        let _ = fs::remove_file(&ids);
        // The yes lives longer than the test.
        let (url, _) = server_with_silence(60, |_| false);
        let mut run = run_with(&url, &place, script).spawn().expect("the program runs");
        let start = Instant::now();
        let wait = |what: &str, is_so: &mut dyn FnMut() -> bool| {
            while !is_so() {
                assert!(start.elapsed() < Duration::from_secs(20), "{signal:?}: {what}");
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        wait("it does not begin", &mut || read().ends_with('\n'));
        if let Some(signal) = signal {
            let kill = format!("kill -{signal} {}", run.id());
            assert!(Command::new("sh").args(["-c", &kill]).status().expect("sent").success());
        }
        let ids = read();
        let is_there = || ids.split_whitespace().any(is_running);
        wait("it is still there", &mut || !is_there());
        let status = run.wait().expect("known");
        assert_eq!(status.success(), signal.is_none(), "{signal:?}: {status}");
    }
    fs::remove_dir_all(&place).expect("removed");
}

#[test]
fn one_question_without_an_answer_does_not_end_a_command() {
    let place = common::directory("silent-once");
    // The yes lives 8 seconds, and the first question after it gets no answer.
    let (url, _) = server_with_silence(8, |number| number == 1);
    let status = run_with(&url, &place, "sleep 9").status().expect("the program runs");
    assert!(status.success(), "{status}");
    fs::remove_dir_all(&place).expect("removed");
}

#[test]
fn a_command_ends_in_time_when_the_server_accepts_and_does_not_answer() {
    let place = common::directory("silent-server");
    // One command ends when it is told to, and the other one does not listen.
    for script in ["exec sleep 60", "trap '' TERM; while :; do sleep 0.05; done"] {
        let (url, asked) = server_with_silence(4, |number| number > 0);
        let mut run = run_with(&url, &place, script);
        let start = Instant::now();
        let mut run = run.spawn().expect("the program runs");
        let status = loop {
            if let Some(status) = run.try_wait().expect("known") {
                break status;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "it does not end");
            std::thread::sleep(Duration::from_millis(10));
        };
        let took = start.elapsed();
        assert_eq!(status.code(), Some(1), "{script}");
        assert!(took > Duration::from_secs(3), "{script}: it had more time: {took:?}");
        // The yes lives from its question on, and a busy machine takes some of it.
        let took = asked.recv().expect("a question").elapsed();
        assert!(took < Duration::from_millis(4800), "{script}: {took:?}");
    }
    fs::remove_dir_all(&place).expect("removed");
}

#[test]
fn a_call_id_in_two_sessions_is_recorded_for_neither() {
    let mut scene = Scene::new("shared");
    let call = scene.call("shared");
    let other = scene.call("other");
    scene.press(&call, true);
    scene.press(&other, true);
    scene.start_gate();
    scene.until("both", Duration::from_secs(8), |scene| scene.relay.files().len() == 2);
    std::thread::sleep(Duration::from_millis(1500));
    // Somebody places a call with the Call-ID of the first one, and agrees for it. The
    // switchboard names no recorder.
    let id = format!("shared-{}@192.0.2.1", std::process::id());
    let body = json!({"call_ids": [id], "parties": [{"kind": "human"}]});
    let shared_at = SystemTime::now();
    let second = scene.server.post("switchboard", "/v1/sessions", &body).expect("a session");
    let second = second["session"].as_str().expect("a name").to_owned();
    scene.press(&second, true);
    scene.until("it stops", Duration::from_secs(4), |scene| scene.relay.files().len() == 1);
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(scene.relay.files().len(), 1, "the other call goes on, and this one does not");
    // What was recorded before is handed on, and nothing of the time in which there were two.
    scene.until("handed on", Duration::from_secs(8), |scene| !scene.handed_on().is_empty());
    let last = times(&scene.handed_on()[0]).last().copied().expect("a packet");
    let shared_at = shared_at.duration_since(UNIX_EPOCH).expect("a time").as_millis();
    assert!(u128::from(last) < shared_at, "{last} {shared_at}");
    // When it is over, the first one is alone again.
    scene
        .server
        .post("switchboard", &format!("/v1/sessions/{second}/end"), &json!({}))
        .expect("over");
    scene.until("both again", Duration::from_secs(8), |scene| scene.relay.files().len() == 2);
}

/// The usual way out is that the gate sees both in one list. Here it has none: the worker is ended
/// before the second call, and what it recorded waits.
#[test]
fn shared_time_is_not_handed_on_when_no_gate_saw_it() {
    let mut scene = Scene::new("shared-unseen");
    let call = scene.call("unseen");
    scene.press(&call, true);
    scene.start_gate();
    scene.recorded();
    let (worker, supervisor) = (scene.worker(), scene.supervisor());
    signal("STOP", supervisor);
    signal("KILL", worker);
    signal("KILL", supervisor);
    scene.gate.take().expect("a gate").wait().expect("it ends");
    let id = format!("unseen-{}@192.0.2.1", std::process::id());
    let body = json!({"call_ids": [id], "parties": [{"kind": "human"}]});
    let second = scene.server.post("switchboard", "/v1/sessions", &body).expect("a session");
    // It began before the answer came, and it is over after that is asked for.
    let shared_at = SystemTime::now().duration_since(UNIX_EPOCH).expect("a time").as_millis();
    std::thread::sleep(Duration::from_secs(1));
    assert!(scene.is_recording(), "nobody is left who could stop it");
    // It is over before another gate begins, which so sees the first session alone.
    let path = format!("/v1/sessions/{}/end", second["session"].as_str().expect("a name"));
    let over_at = SystemTime::now().duration_since(UNIX_EPOCH).expect("a time").as_millis();
    scene.server.post("switchboard", &path, &json!({})).expect("over");
    scene.start_gate();
    scene.until("handed on", Duration::from_secs(10), |scene| !scene.handed_on().is_empty());
    std::thread::sleep(Duration::from_secs(1));
    let mut seen = 0;
    for file in scene.handed_on() {
        for time in times(&file) {
            let time = u128::from(time);
            // The clocks are the same, and an answer takes a moment.
            assert!(time <= shared_at + 50 || time + 50 >= over_at, "{shared_at} {time} {over_at}");
            seen += 1;
        }
    }
    assert!(seen > 0, "the time before it is handed on");
}

/// A server with the emulation of signed numbers marks each answer. Nobody who does not
/// ask for a test acts on its yes.
#[test]
fn a_yes_of_an_emulation_is_a_no_unless_it_is_asked_for() {
    let place = common::directory("gate-authority").join("lists");
    // Nobody has to fetch its certificates here.
    consent_server::create_test_authority(&place, "https://localhost:1", 2).expect("made");
    let stir = Some(consent_server::Stir::emulated(place));
    let server = Server::with_stir(Files::new("gate-test", RULES), 0, stir);
    let mut scene = Scene::on(server);
    let call = scene.call("test");
    scene.press(&call, true);
    let run = |scene: &Scene, more: &[&str]| {
        let mut run = scene.command("run");
        run.args(["--purpose", "record", "--session", &call]).args(more);
        run.args(["--", "echo", "started"]).output().expect("the program runs")
    };
    let done = run(&scene, &[]);
    assert_eq!((done.status.code(), done.stdout.len()), (Some(1), 0));
    let done = run(&scene, &["--allow-test"]);
    assert_eq!((done.status.code(), &done.stdout[..]), (Some(0), &b"started\n"[..]));
    let warning = String::from_utf8(done.stderr).expect("a text");
    assert!(warning.contains("THIS IS A TEST"), "{warning}");

    scene.start_gate();
    std::thread::sleep(Duration::from_secs(3));
    assert!(!scene.is_recording());
    let mut gate = scene.gate.take().expect("a gate");
    signal("TERM", gate.id());
    gate.wait().expect("it ends");
    let gate = scene.gate_command().arg("--allow-test").spawn().expect("the gate runs");
    scene.gate = Some(gate);
    scene.recorded();
}
