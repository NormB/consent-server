// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The process is ended at any moment of a release, an erasure or a sweep of what is too old. Then it
//! starts again, and staff say the same once more if they have to. What comes out allows nothing and
//! names nobody that is not there too if nothing had ended it, and it has each no.
//!
//! `CONSENT_KILLS` is how often it is ended for each kind of work: after a change of the release run
//! some hundred with a release build.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, BufReader};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use common::{DAY, Files, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, MINUTE, Outcome, Server};
use consent_client::{Client, Error};
use consent_server::verify;
use serde_json::{Value, json};

const RULES: &str = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.transcribe]
about = 'participant'
[keep]
call_days = 5
record_days = 10
";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Work {
    /// A closed server is released, and there are two stories.
    TwoStories,
    /// The same without the stop log: staff say that it is a backup.
    Backup,
    /// Somebody is erased.
    Erasure,
    /// The server was off for weeks. Staff confirm the time, and what is too old goes.
    Sweep,
}

/// The files before the work, and what has to be so after it.
struct Made {
    files: Files,
    calls: Vec<String>,
    /// Somebody said no in these, or nobody can tell who was there.
    refused: Vec<String>,
    /// Nothing of this one may be there again.
    deleted: Option<String>,
    is_john_gone: bool,
}

/// What there is when all is done.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    allowed: BTreeSet<(String, &'static str)>,
    people: BTreeSet<String>,
    calls: BTreeSet<String>,
    held: BTreeSet<String>,
    noes: BTreeSet<String>,
}

/// The program, as an operator runs it.
struct Process {
    child: Child,
    url: String,
}

impl Process {
    fn start(files: &Files) -> Self {
        let mut command = files.serve_with(env!("CARGO_BIN_EXE_consent-server"));
        let mut child = command.stderr(Stdio::piped()).spawn().expect("the program runs");
        let mut lines = BufReader::new(child.stderr.take().expect("its text")).lines();
        let (mut port, mut said) = (None, Vec::new());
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
        std::thread::spawn(move || lines.for_each(drop));
        Self { child, url: format!("https://localhost:{}", port.expect("a port")) }
    }

    fn client(&self, files: &Files, role: &str) -> Client {
        Client::new(&self.url, &files.tokens[role], &common::settings()).expect("a client")
    }

    fn send(&self, files: &Files, role: &str, method: &str, path: &str, body: &Value) -> Outcome {
        self.client(files, role).request(method, path, body).map_err(|error| match error {
            Error::Refused { detail, code, .. } if code == "no-was-lost" => panic!("{detail}"),
            Error::Refused { status, code, .. } => (status, code),
            error => (0, error.to_string()),
        })
    }

    fn kill(mut self) {
        // SIGKILL, as at a crash. It may be gone already.
        let _ = self.child.kill();
        self.child.wait().expect("it ends");
    }

    /// Staff open a closed server. Returns what they had to say for that.
    fn open(&self, files: &Files) -> Vec<String> {
        let mut said = Vec::new();
        let mut body = json!({"by": "A. Clerk", "reason": "looked at it"});
        for _ in 0..8 {
            match self.send(files, "staff", "POST", "/v1/release", &body) {
                Ok(_) => said.push("released".to_owned()),
                Err((409, code)) if code == "not-closed" => return said,
                Err((409, code)) if code == "two-stories" => {
                    let refused = self.client(files, "staff");
                    let refused = refused.request("POST", "/v1/release", &body);
                    let Err(Error::Refused { filed: Some(asked), .. }) = refused else {
                        panic!("{refused:?}");
                    };
                    body["two_stories"] = asked["two_stories"].clone();
                    said.push(code);
                }
                Err((409, code)) if code == "which-database" || code == "older-database" => {
                    body["database"] = "restored".into();
                    said.push(code);
                }
                Err(other) => panic!("{other:?} after {said:?}"),
            }
        }
        panic!("it does not open: {said:?}");
    }
}

/// Files with some calls of thirty days, or of fifty, ago until now.
fn make(work: Work, is_other: bool) -> Made {
    let since = if work == Work::Sweep { 50 * DAY } else { 30 * DAY };
    let mut server = Server::on(Files::new("crash-release", RULES), -(since + 3 * HOUR));
    server.john_is_known();
    server.confirm_time();
    let yes = json!({"record": true, "transcribe": true});
    let agreed = |server: &Server, name: Option<&str>, number: &str| {
        let call = server.call(name, number);
        let answer = server.press(&call, 0, &yes).expect("a yes");
        (call, answer["reference"].as_str().unwrap_or_default().to_owned())
    };
    let (his, _) = agreed(&server, Some(JOHN), JOHNS_NUMBER);
    let (late, _) = agreed(&server, None, JANES_NUMBER);
    let (closed, _) = agreed(&server, None, JANES_NUMBER);
    let (deleted, reference) = agreed(&server, None, JANES_NUMBER);
    let (good, _) = agreed(&server, None, JANES_NUMBER);
    let (held, _) = agreed(&server, None, JANES_NUMBER);
    let reason = json!({"by": "x", "reason": "billing"});
    server.post("staff", &format!("/v1/sessions/{held}/hold"), &reason).expect("a hold");
    let calls = vec![his.clone(), late.clone(), closed.clone(), deleted.clone(), good, held];
    let withdraw = |server: &Server, call: &str| {
        let body = json!({"session": call, "party": 0, "purpose": null});
        server.post("switchboard", "/v1/withdrawals", &body).expect("a no")
    };
    let mut made = Made {
        files: Files { place: common::directory("made"), tokens: server.files.tokens.clone() },
        calls,
        refused: vec![late.clone()],
        deleted: None,
        is_john_gone: false,
    };
    if matches!(work, Work::Erasure | Work::Sweep) {
        withdraw(&server, &late);
        if is_other {
            // He has more to go: a yes and a no for all of his calls.
            let own = server.call(Some(JOHN), JOHNS_NUMBER);
            server.john_confirms(&own, &json!({"party": 0, "link": true}));
            withdraw(&server, &own);
            made.refused.push(his);
        }
        made.is_john_gone = work == Work::Erasure;
    } else {
        server.stop();
        let copy = server.files.back_up();
        server.restart(|_| ());
        server.advance(MINUTE);
        // This is one story.
        withdraw(&server, &late);
        server
            .post("switchboard", &format!("/v1/sessions/{deleted}/end"), &json!({}))
            .expect("ends");
        let day = &server.time()[..10];
        let body = json!({"reference": reference, "call_date": day, "delete": true});
        server.post("website", "/v1/withdrawals", &body).expect("deleted");
        let joins = |server: &Server, name: &str| {
            let body = json!({"kind": "human", "taken_for": name});
            server.post("switchboard", &format!("/v1/sessions/{closed}/parties"), &body)
        };
        if is_other {
            joins(&server, JOHN).expect("joined");
        } else {
            let path = format!("/v1/people/{JOHN}");
            server.send("customers", "DELETE", &path, &json!({})).expect("erased");
        }
        let log = server.files.place.join("stop-log").join("stops.log");
        let aside = server.files.place.join("stops.log");
        server.restart(|files| {
            files.restore(&copy);
            std::fs::rename(&log, &aside).expect("moved");
        });
        // And this is the other one.
        server.advance(MINUTE);
        withdraw(&server, &closed);
        if is_other {
            joins(&server, "somebody").expect_err("nobody has this name");
        } else {
            withdraw(&server, &his);
        }
        server.stop();
        if work == Work::TwoStories {
            std::fs::rename(&aside, &log).expect("moved");
            // Without the log nobody knows of these.
            made.deleted = Some(deleted);
            made.is_john_gone = !is_other;
        } else {
            server.files.tell_witness(&json!({"gone": copy}));
            made.refused.clear();
        }
        made.refused.push(closed);
        if !is_other {
            made.refused.push(his);
        }
        std::fs::remove_dir_all(copy.parent().expect("a directory")).expect("removed");
    }
    server.stop();
    common::copy_files(&server.files.place, &made.files.place);
    made
}

/// Does the work, and ends the process after this time. Without one it says how long the work took.
fn work(made: &Made, work: Work, after: Option<Duration>) -> (Files, Duration, String) {
    let place = common::directory("killed");
    common::copy_files(&made.files.place, &place);
    let files = Files { place, tokens: made.files.tokens.clone() };
    let process = Process::start(&files);
    let mut body = json!({"by": "A. Clerk", "reason": "looked at it"});
    if work == Work::Erasure {
        process.open(&files);
    } else {
        if work == Work::Backup {
            body["database"] = "restored".into();
        }
        if work == Work::TwoStories {
            // Nothing is done without the numbers, and this asks for them.
            let asked = process.client(&files, "staff").request("POST", "/v1/release", &body);
            let Err(Error::Refused { filed: Some(numbers), .. }) = asked else {
                panic!("no two stories: {asked:?}");
            };
            body["two_stories"] = numbers["two_stories"].clone();
        }
    }
    let (role, method, path) = match work {
        Work::Erasure => ("customers", "DELETE", format!("/v1/people/{JOHN}")),
        _ => ("staff", "POST", "/v1/release".to_owned()),
    };
    let began = Instant::now();
    let (answer, took) = std::thread::scope(|scope| {
        let client = process.client(&files, role);
        let sent = scope.spawn(move || {
            let answer = client.request(method, &path, &body);
            (answer, began.elapsed())
        });
        if let Some(after) = after {
            std::thread::sleep(after);
            process.kill();
            sent.join().expect("no panic")
        } else {
            let done = sent.join().expect("no panic");
            process.kill();
            done
        }
    });
    let what = match answer {
        Ok(_) => "it was done, and said so",
        Err(Error::NoAnswer(_)) => "nobody got an answer",
        Err(error) if after.is_some() => panic!("{work:?}: {error}"),
        Err(error) => panic!("{work:?}, and nothing ended it: {error}"),
    };
    (files, took, what.to_owned())
}

/// Starts the server again, does once more what has to be, and looks at what there is.
fn look(made: &Made, work: Work, files: &Files) -> (Found, Vec<String>) {
    let process = Process::start(files);
    // Nothing is allowed before it is open either.
    let ask = |call: &str, purpose: &str| {
        let body = json!({"purpose": purpose, "session": call, "used_by": "a test"});
        process
            .send(files, "recorder", "POST", "/v1/decisions", &body)
            .is_ok_and(|answer| answer["allow"] == true)
    };
    for call in &made.refused {
        assert!(!ask(call, "record"), "{work:?}: {call} before the release");
    }
    let said = process.open(files);
    if work == Work::Erasure {
        let path = format!("/v1/people/{JOHN}");
        let done = process.send(files, "customers", "DELETE", &path, &json!({}));
        assert!(matches!(done, Ok(_) | Err((404, _))), "{done:?}");
    }
    let mut allowed = BTreeSet::new();
    for call in &made.calls {
        for purpose in ["record", "transcribe"] {
            if ask(call, purpose) {
                allowed.insert((call.clone(), purpose));
            }
        }
    }
    process.kill();
    let data = files.place.join("data").join("consent.sqlite");
    let data = rusqlite::Connection::open(data).expect("the database");
    let names = |sql: &str| {
        let mut statement = data.prepare(sql).expect("a query");
        let names = statement.query_map([], |row| row.get(0)).expect("an answer");
        names.collect::<Result<BTreeSet<String>, _>>().expect("the names")
    };
    let found = Found {
        allowed,
        people: names(
            "SELECT id FROM person UNION SELECT person FROM contact
             UNION SELECT person FROM party WHERE person IS NOT NULL
             UNION SELECT person FROM record WHERE person IS NOT NULL
             UNION SELECT person FROM dispute WHERE person IS NOT NULL",
        ),
        calls: names(
            "SELECT session FROM party UNION SELECT session FROM record WHERE session IS NOT NULL",
        ),
        held: names("SELECT id FROM session WHERE hold IS NOT NULL"),
        noes: names(
            "SELECT DISTINCT r.purpose || ' ' || coalesce(r.session, '') || ' ' ||
                coalesce(r.party, r.person) FROM record r JOIN event e USING (seq)
             WHERE e.body ->> '$.record.answer' <> 'given'",
        ),
    };
    let list = std::fs::read_to_string(files.place.join("witness")).expect("the list");
    let alarm = list.lines().find(|line| line.starts_with(r#"{"alarm""#));
    assert_eq!(alarm, None, "{work:?}");
    let place = &files.place;
    verify(&place.join("data"), Some(&place.join("stop-log")), None).expect("a good journal");
    (found, said)
}

#[test]
fn what_ends_in_the_middle_of_a_release_loses_no_no_and_brings_no_name_back() {
    let kills = std::env::var("CONSENT_KILLS").ok().and_then(|text| text.parse::<u32>().ok());
    let kills = kills.unwrap_or(3);
    let mut counts: BTreeMap<String, u32> = BTreeMap::new();
    // Any numbers that are not in a row, and the same ones each time.
    let mut random = 0x9e37_79b9_7f4a_7c15_u64;
    for (kind, is_other) in [Work::TwoStories, Work::Backup, Work::Erasure, Work::Sweep]
        .into_iter()
        .flat_map(|kind| [(kind, false), (kind, true)])
    {
        let made = make(kind, is_other);
        let (files, took, _) = work(&made, kind, None);
        let (whole, _) = look(&made, kind, &files);
        std::fs::remove_dir_all(&files.place).expect("removed");
        for call in &made.refused {
            assert!(!whole.allowed.iter().any(|(one, _)| one == call), "{kind:?}: {call}");
        }
        assert!(!made.is_john_gone || !whole.people.contains(JOHN), "{kind:?}: {whole:?}");
        assert!(made.deleted.iter().all(|call| !whole.calls.contains(call)), "{kind:?}");
        for kill in 0..kills {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            // Also a little after the answer: something is written then too.
            // Until a bit after it would have been done.
            let part = u32::try_from(random % 10_000).expect("a small number");
            let after = took.mul_f64(1.3 * f64::from(part) / 10_000.0);
            let (files, _, answer) = work(&made, kind, Some(after));
            let (found, said) = look(&made, kind, &files);
            let what = format!(
                "{kind:?} {is_other}, kill {kill} after {after:?} of {took:?}, {answer}, {said:?}, \
                 in {:?}\n{found:#?}\n{whole:#?}",
                files.place
            );
            assert!(found.allowed.is_subset(&whole.allowed), "allowed: {what}");
            assert!(found.people.is_subset(&whole.people), "a name is back: {what}");
            assert!(found.calls.is_subset(&whole.calls), "a call is back: {what}");
            assert!(found.held.is_superset(&whole.held), "on hold no more: {what}");
            assert!(found.noes.is_superset(&whole.noes), "a no is lost: {what}");
            let same = if found == whole { "the same as without" } else { "stricter than without" };
            for text in [answer, format!("staff said {said:?}"), same.to_owned()] {
                *counts.entry(format!("{kind:?}: {text}")).or_default() += 1;
            }
            std::fs::remove_dir_all(&files.place).expect("removed");
        }
        std::fs::remove_dir_all(&made.files.place).expect("removed");
    }
    for (what, count) in counts {
        println!("{count:5} {what}");
    }
}
