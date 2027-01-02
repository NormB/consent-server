// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! `consent-client watch` as an operator runs it, at a server whose answers each test gives.

use std::fs;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const A: &str = "ses_AAAAAAAAAAAAAAAAAAAAAA";
const B: &str = "ses_BBBBBBBBBBBBBBBBBBBBBB";
const C: &str = "ses_CCCCCCCCCCCCCCCCCCCCCC";
const D: &str = "ses_DDDDDDDDDDDDDDDDDDDDDD";

type Answer = (u16, Value);

struct Asked {
    path: String,
    body: Value,
    at: Instant,
}

/// What the server says.
struct Says {
    /// One after the other. The last one stays.
    lists: Vec<Answer>,
    agreed: Value,
    done: Answer,
}

struct Scene {
    place: PathBuf,
    url: String,
    says: Arc<Mutex<Says>>,
    asked: Arc<Mutex<Vec<Asked>>>,
}

fn list(changes: &[(&str, &str)]) -> Answer {
    let change = |(session, state): &(&str, &str)| json!({"session": session, "state": state, "place": format!("epo:5:{session}")});
    let changes: Vec<_> = changes.iter().map(change).collect();
    let position = json!({"epoch": "epo", "seq": 9});
    let (next, server) = ("epo:9:+", "main");
    (
        200,
        json!({
            "server": server, "more": false, "next": next, "position": position, "changes": changes,
        }),
    )
}

fn deleted() -> Value {
    json!({
        "state": "deleted", "server": "main", "position": {"epoch": "epo", "seq": 9},
        "intervals": [[1, 2]],
    })
}

fn refused(status: u16, code: &str) -> Answer {
    (status, json!({"code": code, "detail": "the reason"}))
}

/// The address and the body of one request.
fn read(stream: &mut TcpStream) -> (String, Value) {
    let (mut text, mut byte) = (Vec::new(), [0]);
    while !text.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).expect("a request");
        text.push(byte[0]);
    }
    let head = String::from_utf8(text).expect("text");
    let path = head.split(' ').nth(1).expect("an address").to_owned();
    let of_line = |line: &str| {
        let (name, value) = line.split_once(':')?;
        let is_len = name.eq_ignore_ascii_case("content-length");
        if is_len { value.trim().parse().ok() } else { None }
    };
    let mut body = vec![0; head.lines().find_map(of_line).unwrap_or(0)];
    stream.read_exact(&mut body).expect("a body");
    (path, serde_json::from_slice(&body).unwrap_or_default())
}

impl Scene {
    fn new(name: &str, lists: Vec<Answer>) -> Self {
        let place = std::env::temp_dir().join(format!("watch-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&place);
        fs::create_dir(&place).expect("a directory");
        let token = place.join("token");
        fs::write(&token, "cst_test").expect("a token");
        fs::set_permissions(&token, fs::Permissions::from_mode(0o600)).expect("the rights");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let url = format!("http://{}", listener.local_addr().expect("an address"));
        let says = Says { lists, agreed: deleted(), done: (200, json!({})) };
        let scene = Self { place, url, says: Arc::new(Mutex::new(says)), asked: Arc::default() };
        let (says, asked) = (Arc::clone(&scene.says), Arc::clone(&scene.asked));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.expect("a connection");
                let (path, body) = read(&mut stream);
                let (status, answer) = {
                    let mut says = says.lock().expect("the answers");
                    if path.ends_with("/agreed") {
                        (200, says.agreed.clone())
                    } else if path.ends_with("/done") {
                        says.done.clone()
                    } else if says.lists.len() > 1 {
                        says.lists.remove(0)
                    } else {
                        says.lists[0].clone()
                    }
                };
                asked.lock().expect("the requests").push(Asked { path, body, at: Instant::now() });
                let (answer, head) = (answer.to_string(), "content-type: application/json");
                write!(
                    stream,
                    "HTTP/1.1 {status} X\r\n{head}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{answer}",
                    answer.len()
                )
                .expect("sent");
            }
        });
        scene
    }

    fn says(&self, change: impl FnOnce(&mut Says)) {
        change(&mut self.says.lock().expect("the answers"));
    }

    /// The program. Its command writes down what it gets, and then does what `script` says.
    fn command(&self, options: &[&str], script: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_consent-client"));
        command.current_dir(&self.place).args(["watch", "--allow-http", "--url", &self.url]);
        command.args(["--token-file", "token", "--server", "main", "--recorder", "relay 1"]);
        command.args(["--state", "state.json"]).args(options);
        let script = format!("echo \"$CONSENT_SERVER $*\" >> told; {script}");
        command.args(["--", "sh", "-c", &script, "sh"]);
        command
    }

    fn once(&self, options: &[&str], script: &str) -> Output {
        let options = [&["--once"], options].concat();
        self.command(&options, script).output().expect("the program runs")
    }

    /// It ends with this status, and says this.
    fn expect(&self, options: &[&str], script: &str, status: i32, text: &str) {
        let output = self.once(options, script);
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(status), "{said}");
        assert!(said.contains(text), "{text}: {said}");
    }

    /// What the command got since the last time.
    fn told(&self) -> Vec<String> {
        let path = self.place.join("told");
        let text = fs::read_to_string(&path).unwrap_or_default();
        let _ = fs::remove_file(path);
        text.lines().map(str::to_owned).collect()
    }

    /// The requests since the last time.
    fn asked(&self) -> Vec<(String, Value)> {
        let asked = std::mem::take(&mut *self.asked.lock().expect("the requests"));
        asked.into_iter().map(|one| (one.path, one.body)).collect()
    }

    fn waiting(&self) -> Vec<String> {
        let text = fs::read_to_string(self.place.join("state.json")).expect("what is kept");
        let state: Value = serde_json::from_str(&text).expect("JSON");
        state["waiting"].as_object().expect("the calls").keys().cloned().collect()
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.place);
    }
}

#[test]
fn each_word_of_the_list_is_told_and_the_server_hears_what_is_deleted() {
    let mut first = list(&[(A, "deleted")]);
    first.1["more"] = json!(true);
    let second = list(&[(B, "held"), (C, "check"), (D, "a-later-word")]);
    let scene = Scene::new("words", vec![first, second, list(&[])]);
    let not_known = format!("consent-client: {D}: the word \"a-later-word\" is not known");
    scene.expect(&["--purpose", "share"], "", 1, &not_known);
    let told = [format!("main deleted {A}"), format!("main held {B}"), format!("main check {C}")];
    assert_eq!(scene.told(), told);
    let begin = "/v1/recordings/changes?recorder=relay%201".to_owned();
    let after = format!("{begin}&after=epo:9:%2B");
    let asked = [
        (begin.clone(), Value::Null),
        (after.clone(), Value::Null),
        (format!("/v1/sessions/{A}/agreed"), json!({"purpose": "share"})),
        (
            format!("/v1/recordings/{A}/done"),
            json!({"what": "deleted", "place": format!("epo:5:{A}")}),
        ),
    ];
    assert_eq!(scene.asked(), asked);
    assert_eq!(scene.waiting(), [D]);
    let mode = fs::metadata(scene.place.join("state.json")).expect("a file").permissions().mode();
    assert_eq!(mode & 0o777, 0o600);

    // The next run goes on from there, or from the beginning if it is asked for.
    scene.expect(&[], "", 1, "1 calls are not done");
    assert_eq!(scene.asked(), [(after, Value::Null)]);
    scene.expect(&["--from-start"], "", 1, "1 calls are not done");
    assert_eq!(scene.asked(), [(begin, Value::Null)]);
    assert_eq!(scene.told(), [""; 0]);
}

#[test]
fn a_call_waits_until_the_server_and_the_command_say_that_it_is_done() {
    let scene = Scene::new("waits", vec![list(&[(A, "deleted")]), list(&[])]);
    let done = |scene: &Scene| scene.asked().iter().any(|(path, _)| path.ends_with("/done"));
    // The server says something else now, or it is one for tests.
    for (name, value, text) in
        [("state", json!("ok"), "does not say any more"), ("test", json!(true), "for tests")]
    {
        scene.says(|says| says.agreed[name] = value);
        scene.expect(&[], "", 1, text);
        assert!(scene.told().is_empty() && !done(&scene), "{name}");
        scene.says(|says| says.agreed = deleted());
    }
    // The command could not do it.
    scene.expect(&[], "exit 3", 1, "the command ended with");
    assert_eq!(scene.told().len(), 1);
    assert!(!done(&scene));
    // The server did not take it.
    scene.says(|says| says.done = refused(409, "conflict"));
    scene.expect(&[], "", 1, "the server did not take that: 409 conflict");
    assert_eq!(scene.waiting(), [A]);
    // Something came in between: the list says it once more.
    scene.says(|says| says.done = refused(409, "changed"));
    scene.expect(&[], "", 0, "");
    assert_eq!(scene.told().len(), 2);
    assert_eq!(scene.waiting(), [""; 0]);
}

#[test]
fn nothing_is_done_without_a_good_list() {
    let mut test = list(&[(A, "deleted")]);
    test.1["test"] = json!(true);
    let scene = Scene::new("no-list", vec![test]);
    scene.expect(&[], "", 1, "the server is one for tests");
    for (answer, text) in [
        (refused(503, "not-ready"), "503 not-ready"),
        (refused(404, "not-found"), "it has to be 0.5 or later"),
        (refused(403, "forbidden"), "403 forbidden"),
    ] {
        scene.says(|says| says.lists.insert(0, answer));
        scene.expect(&[], "", 1, text);
    }
    assert_eq!(scene.told(), [""; 0]);
    scene.says(|says| says.agreed["test"] = json!(true));
    scene.expect(&["--allow-test"], "", 0, "");
    assert_eq!(scene.told(), [format!("main deleted {A}")]);

    // What is kept cannot be read.
    scene.asked();
    fs::write(scene.place.join("state.json"), "{").expect("written");
    scene.expect(&["--allow-test"], "", 1, "state.json");
    fs::remove_file(scene.place.join("state.json")).expect("removed");
    fs::create_dir(scene.place.join("state.json")).expect("a directory");
    scene.expect(&["--allow-test"], "", 1, "state.json");
    assert_eq!(scene.asked(), []);
}

#[test]
fn after_an_erasure_the_other_program_gets_the_lines_or_staff_look_once() {
    let scene = Scene::new("erased", vec![list(&[(A, "erased")]), list(&[])]);
    scene.expect(&[], "exit 1", 1, "the command ended with");
    scene.expect(&[], "", 1, "somebody in it was erased");
    assert_eq!(scene.told(), [format!("main check {A}"), format!("main check {A}")]);
    scene.expect(&[], "", 1, "1 calls are not done");
    assert_eq!(scene.told(), [""; 0]);

    let program = scene.place.join("on-erased");
    fs::write(&program, "#!/bin/sh\necho \"$@\" >> told\ncat >> told\n").expect("a program");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).expect("the rights");
    let on_erased = ["--on-erased", "./on-erased"];
    let mut good = deleted();
    (good["state"], good["erased"]) = (json!("ok"), json!([0]));
    for (name, value) in [("erased", Value::Null), ("server", json!("copy"))] {
        let mut answer = good.clone();
        answer[name] = value;
        scene.says(|says| says.agreed = answer);
        scene.expect(&on_erased, "", 1, "does not say any more who was erased");
    }
    assert_eq!(scene.told(), [""; 0]);
    scene.asked();
    scene.says(|says| says.agreed = good);
    scene.expect(&on_erased, "", 0, "");
    let told = scene.told();
    assert_eq!(told[0], A);
    let given: Value = serde_json::from_str(&told[1]).expect("JSON");
    let all = json!({"session": A, "state": "ok", "intervals": [[1, 2]], "erased": [0]});
    assert_eq!(given, all);
    let (path, body) = scene.asked().pop().expect("a request");
    assert_eq!(path, format!("/v1/recordings/{A}/done"));
    assert_eq!(body["what"], "erased");
}

/// It looks every 5 seconds, and what failed waits for a minute.
#[test]
fn it_goes_on_until_it_is_told_to_end() {
    let lists = vec![refused(503, "not-ready"), list(&[(A, "held")]), list(&[])];
    let scene = Scene::new("goes-on", lists);
    let mut program = scene.command(&[], "exit 1").spawn().expect("the program runs");
    let start = Instant::now();
    while scene.asked.lock().expect("the requests").len() < 4 {
        assert!(start.elapsed() < Duration::from_secs(60), "four looks");
        assert!(program.try_wait().expect("its state").is_none(), "it goes on");
        std::thread::sleep(Duration::from_millis(50));
    }
    // The fourth look is done.
    std::thread::sleep(Duration::from_millis(500));
    {
        let asked = scene.asked.lock().expect("the requests");
        for pair in asked.windows(2) {
            assert!(pair[1].at - pair[0].at > Duration::from_millis(4500), "a pause");
        }
    }
    assert_eq!(scene.told(), [format!("main held {A}")]);
    let id = program.id().to_string();
    assert!(Command::new("kill").args(["-TERM", &id]).status().expect("kill runs").success());
    assert!(program.wait().expect("its status").success());
    assert_eq!(scene.waiting(), [A]);
}

#[test]
fn told_to_end_it_begins_no_other_call() {
    let scene = Scene::new("ends", vec![list(&[(A, "held"), (B, "held")])]);
    // The program is the parent of its command.
    let output = scene.command(&[], "kill -TERM $PPID; sleep 1").output().expect("it runs");
    assert!(output.status.success());
    assert_eq!(scene.told(), [format!("main held {A}")]);
    assert_eq!(scene.waiting(), [B]);
}
