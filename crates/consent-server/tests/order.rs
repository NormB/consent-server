// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What was said when: requests that come late, twice or on another way, and a database that is
//! older than what was said.

mod common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use common::{
    DAY, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, MINUTE, Outcome, RULES, SECOND, Server, ms, share,
};
use serde_json::{Value, json};

const JANE: &str = "per_jane";

fn human(name: Option<&str>) -> Value {
    json!({"kind": "human", "taken_for": name})
}

fn server(name: &str) -> Server {
    let server = Server::plain(name, RULES);
    server.john_is_known();
    server
}

/// The rules with a basis to which somebody can object.
fn with_basis() -> String {
    let rules = format!(
        "{RULES}[basis.fraud]\nlawful_basis = 'legitimate_interests'\nfields = ['from']\n\
         days = 90\ndocument = 'assessment 1'\nresponsible = 'role:security'\n\
         review = 2027-12-31\n"
    );
    rules
        .replace("[purpose.record]", "[purpose.call-data]\nabout = 'participant'\n[purpose.record]")
}

/// An answer to one purpose that the switchboard saw at this time.
fn said(at: &str, party: usize, purpose: &str, yes: bool) -> Value {
    json!({
        "party": party, "answers": {purpose: yes}, "by": "key-press", "at": at,
        "prompt": {"id": "record-en", "version": 3, "language": "en"},
    })
}

fn send(server: &Server, call: &str, answer: &Value) -> Outcome {
    server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), answer)
}

fn withdraw(server: &Server, call: &str, party: usize) -> Value {
    let body = json!({"session": call, "party": party});
    server.post("website", "/v1/withdrawals", &body).expect("done")
}

fn join(server: &Server, call: &str, party: &Value) -> Outcome {
    server.post("switchboard", &format!("/v1/sessions/{call}/parties"), party)
}

fn close(server: &Server, dispute: &Value, more: &Value) -> Outcome {
    let mut body = json!({"by": "A. Clerk", "reason": "asked", "outcome": "other-person"});
    body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
    let name = dispute.as_str().expect("a name");
    server.post("staff", &format!("/v1/disputes/{name}/close"), &body)
}

fn dispute(server: &Server, call: &str, party: usize) -> Value {
    let body = json!({"session": call, "party": party, "about": call});
    server.post("website", "/v1/disputes", &body).expect("a dispute")["dispute"].clone()
}

fn copy(server: &mut Server) -> PathBuf {
    server.stop();
    let copy = server.files.back_up();
    server.restart(|_| ());
    copy
}

fn number(server: &Server, sql: &str) -> u64 {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    database.query_row(sql, [], |row| row.get(0)).expect("a number")
}

fn log(server: &Server) -> PathBuf {
    server.files.place.join("stop-log").join("stops.log")
}

/// Until the server has written one that has all that was done until now.
fn wait_for_checkpoint(server: &Server) {
    let path = log(server).with_file_name("checkpoints.log");
    let count = || std::fs::read_to_string(&path).expect("the file").lines().count();
    let (before, start) = (count(), std::time::Instant::now());
    // One can have begun before the last act.
    while count() < before + 2 {
        assert!(start.elapsed() < std::time::Duration::from_secs(30), "no checkpoint");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn is_ready(server: &Server) -> bool {
    server.is_ready()
}

fn refused(status: u16, code: &str) -> Outcome {
    Err((status, code.to_owned()))
}

const RECORDS: &str = "SELECT count(*) FROM record";

#[test]
fn a_yes_that_was_said_before_a_no_does_not_end_it() {
    let server = server("before-a-no");
    // In one call by one clock: the yes was on its way when the no came.
    let call = server.call(None, JANES_NUMBER);
    let (first, second) = (server.time(), {
        server.advance(2 * SECOND);
        server.time()
    });
    send(&server, &call, &said(&second, 0, "record", false)).expect("filed");
    let early = refused(409, "said-before");
    assert_eq!(send(&server, &call, &said(&first, 0, "record", true)), early);
    // At the same moment the no wins.
    assert_eq!(send(&server, &call, &said(&second, 0, "record", true)), early);
    assert_eq!(server.why(&call, "record"), ["refused"]);
    server.advance(SECOND);
    send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
    assert!(server.is_yes(&call, "record"));

    // A no in another way: by our clock, which can differ from that of the call by ten seconds.
    withdraw(&server, &call, 0);
    server.advance(9 * SECOND);
    assert_eq!(send(&server, &call, &said(&server.time(), 0, "record", true)), early);
    // The same no again is as late as that.
    withdraw(&server, &call, 0);
    server.advance(9 * SECOND);
    assert_eq!(send(&server, &call, &said(&server.time(), 0, "record", true)), early);
    server.advance(2 * SECOND);
    send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
    assert!(server.is_yes(&call, "record"));

    // A no without a time has the one of our clock, and that of the switchboard is ahead here.
    let call = server.call(None, JANES_NUMBER);
    let ahead = common::text(server.now() + 8_000);
    server.advance(3 * SECOND);
    let no = json!({"party": 0, "answers": {"record": false}, "by": "key-press"});
    send(&server, &call, &no).expect("filed");
    assert_eq!(send(&server, &call, &said(&ahead, 0, "record", true)), early);
    assert_eq!(server.why(&call, "record"), ["refused"]);

    // Two switchboards: the clock of one is ahead of ours, and that of the other one behind.
    let [ahead, behind] = [(); 2].map(|()| server.call(Some(JOHN), JOHNS_NUMBER));
    let yes = said(&common::text(server.now() + 8_000), 0, "record", true);
    server.advance(3 * SECOND);
    let mut no = said(&common::text(server.now() - 8_000), 0, "record", false);
    no["scope"] = "all".into();
    send(&server, &behind, &no).expect("filed");
    server.advance(SECOND);
    assert_eq!(send(&server, &ahead, &yes), early);
    assert!(!server.is_yes(&ahead, "record"));

    // One that comes late says nothing about what was agreed to beside it.
    let call = server.call(None, JANES_NUMBER);
    let first = server.time();
    server.advance(SECOND);
    send(&server, &call, &said(&server.time(), 0, "record", false)).expect("filed");
    server.advance(SECOND);
    send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
    send(&server, &call, &said(&first, 0, "train", true)).expect("filed");
    assert!(server.is_yes(&call, "record"));

    // The code of a question from before the no, or from so soon after it that our clock can be
    // wrong about that.
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    send(&server, &call, &said(&server.time(), 0, "share", false)).expect("filed");
    server.advance(5 * SECOND);
    let code = server.confirm(&call, &share()).expect("a code");
    let code = format!("{} {code}", server.word());
    assert_eq!(server.reply(JOHNS_NUMBER, &code), "not-confirmed");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let code = server.confirm(&call, &share()).expect("a code");
    let code = format!("{} {code}", server.word());
    server.advance(MINUTE);
    withdraw(&server, &call, 0);
    assert_eq!(server.reply(JOHNS_NUMBER, &code), "not-confirmed");
    assert_eq!(server.ask_for(&call, "share", Some("acme"))["allow"], false);
    server.john_confirms(&call, &share());
    assert_eq!(server.ask_for(&call, "share", Some("acme"))["allow"], true);
}

/// When the yes came, nobody knew that the no was one of the same person.
#[test]
fn a_no_that_reaches_a_line_by_a_later_name_is_no_earlier_than_when_it_was_said() {
    let server = server("later-name");
    let call = server.call(None, JANES_NUMBER);
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let at = server.time();
    server.advance(5 * SECOND);
    withdraw(&server, &his, 0);
    send(&server, &call, &said(&at, 0, "record", true)).expect("filed");
    assert!(server.is_yes(&call, "record"));
    let path = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &path, &json!({"taken_for": JOHN})).expect("known");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

#[test]
fn the_same_answer_again_is_one_answer() {
    let server = server("same-again");
    let call = server.call(None, JANES_NUMBER);
    let yes = said(&server.time(), 0, "record", true);
    let once = send(&server, &call, &yes).expect("filed");
    let count = number(&server, RECORDS);
    server.advance(SECOND);
    let twice = send(&server, &call, &yes).expect("known");
    assert_eq!((&twice["records"], number(&server, RECORDS)), (&once["records"], count));
    // The first reference did not arrive, and the second one is as good.
    let day = &server.time()[..10];
    let body = json!({"reference": twice["reference"], "call_date": day});
    server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    assert_eq!(send(&server, &call, &yes).expect("known")["records"], once["records"]);
    assert_eq!(server.why(&call, "record"), ["withdrawn"], "it changes nothing");

    // Another text or another way of saying it is another answer.
    let call = server.call(None, JANES_NUMBER);
    let yes = said(&server.time(), 0, "record", true);
    let (mut text, mut way) = (yes.clone(), yes.clone());
    text["prompt"]["language"] = "es".into();
    way["by"] = "speech".into();
    let records = [&yes, &text, &way].map(|one| {
        let once = send(&server, &call, one).expect("filed")["records"].clone();
        assert_eq!(send(&server, &call, one).expect("known")["records"], once);
        once[0]["handle"].to_string()
    });
    assert_eq!(BTreeSet::from(records).len(), 3);
    assert!(server.is_yes(&call, "record"));

    // One for less that came after one for more, and that one again.
    let call = server.call(None, JANES_NUMBER);
    let more = said(&server.time(), 0, "record", true);
    server.advance(SECOND);
    let mut less = said(&server.time(), 0, "record", true);
    less["days"] = 1.into();
    send(&server, &call, &less).expect("filed");
    assert_eq!(send(&server, &call, &more), refused(409, "said-before"));
    server.advance(DAY + MINUTE);
    assert_eq!(server.why(&call, "record"), ["expired"]);
}

/// Both of one time: for less time, for less detail, and each for less in another way. Then both come
/// once more, and copies from before, between and after them are put back.
#[test]
fn of_two_answers_with_the_same_time_only_what_both_allow_counts() {
    let long = json!({"days": 60});
    let whole = |server: &Server, call: &str| server.is_yes(call, "record");
    let summary = |server: &Server, call: &str| {
        let ask = json!({
            "purpose": "record", "session": call, "detail": "summary", "used_by": "a test",
        });
        server.post("recorder", "/v1/decisions", &ask).expect("an answer")["allow"] == true
    };
    let cases = [
        ("days", json!({"days": 1}), long.clone(), true),
        ("detail", json!({"days": 60, "detail": "summary"}), long.clone(), false),
        ("both", json!({"days": 1}), json!({"days": 60, "detail": "summary"}), false),
    ];
    for (what, one, other, is_whole) in &cases {
        for (first, second) in [(one, other), (other, one)] {
            let mut server = Server::plain(&format!("same-time-{what}"), RULES);
            let call = server.call(None, JANES_NUMBER);
            let at = server.time();
            let say = |server: &Server, more: &Value| {
                let mut yes = said(&at, 0, "record", true);
                yes.as_object_mut().expect("one").extend(more.as_object().expect("one").clone());
                send(server, &call, &yes)
            };
            let holds = |server: &Server, when: &str| {
                let found = (whole(server, &call), summary(server, &call));
                assert_eq!(found, (*is_whole, true), "{what} {when}: {first} {second}");
            };
            let before = copy(&mut server);
            say(&server, first).expect("filed");
            let between = copy(&mut server);
            say(&server, second).expect("filed");
            holds(&server, "both");
            for again in [first, second, first] {
                say(&server, again).expect("known");
                holds(&server, "again");
            }
            let after = copy(&mut server);
            // A copy never allows more, nor does one of them that comes again.
            for older in [&before, &between, &after] {
                server.restart(|files| files.restore(older));
                for again in [None, Some(first), Some(second)] {
                    let _ = again.map(|again| say(&server, again));
                    assert!(*is_whole || !whole(&server, &call), "{what}: {first} {second}");
                }
            }
            server.advance(DAY + MINUTE);
            let is_long = *what == "detail";
            assert!(!whole(&server, &call), "{what}: {first} {second}");
            assert!(is_long || !summary(&server, &call), "{what}: {first} {second}");
        }
    }
}

/// The copy has the yes for more, and the one for less with the same time is in the stop log alone.
#[test]
fn a_release_takes_of_two_answers_with_the_same_time_the_one_for_less() {
    for less in [json!({"days": 1}), json!({"detail": "summary"})] {
        for is_less_first in [false, true] {
            let mut server = Server::plain(&format!("same-time-release-{is_less_first}"), RULES);
            let call = server.call(None, JANES_NUMBER);
            let more = said(&server.time(), 0, "record", true);
            let mut other = more.clone();
            other.as_object_mut().expect("one").extend(less.as_object().expect("one").clone());
            let (first, second) = if is_less_first { (&other, &more) } else { (&more, &other) };
            send(&server, &call, first).expect("filed");
            let older = copy(&mut server);
            send(&server, &call, second).expect("filed");
            let good = close_beside(&mut server, &older);
            release_with(&server, &good);
            for again in [None, Some(first), Some(second)] {
                let _ = again.map(|again| send(&server, &call, again));
                if less.get("detail").is_some() {
                    assert!(!server.is_yes(&call, "record"), "{less} {is_less_first}");
                }
            }
            server.advance(DAY + MINUTE);
            assert!(!server.is_yes(&call, "record"), "{less} {is_less_first}");
        }
    }
}

/// The no comes before staff confirm the clock, or after that.
#[test]
fn a_question_by_a_clock_that_was_ahead_ends_when_staff_confirm_the_clock() {
    for (ahead, no) in [3 * HOUR, 8 * DAY]
        .iter()
        .flat_map(|ahead| ["first", "later", "none"].map(|no| (*ahead, no)))
    {
        let server = server(&format!("asked-ahead-{ahead}-{no}"));
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.advance(ahead);
        if !is_ready(&server) {
            server.confirm_time();
        }
        // A person gets three messages in an hour.
        let codes = [(); 3].map(|()| server.confirm(&call, &share()).expect("a code"));
        let code = format!("{} {}", server.word(), codes[2]);
        server.advance(MINUTE - ahead);
        assert!(!is_ready(&server));
        if no == "first" {
            withdraw(&server, &call, 0);
        }
        server.confirm_time();
        if no == "later" {
            withdraw(&server, &call, 0);
        }
        server.advance(MINUTE);
        assert_eq!(server.reply(JOHNS_NUMBER, &code), "not-confirmed", "{ahead} {no}");
        assert_eq!(server.ask_for(&call, "share", Some("acme"))["allow"], false);
        server.advance(HOUR);
        server.john_confirms(&call, &share());
        assert_eq!(server.ask_for(&call, "share", Some("acme"))["allow"], true);
    }
}

/// Whether the call is recorded from some moment on.
fn is_open(server: &Server, call: &str) -> bool {
    let path = format!("/v1/sessions/{call}/agreed");
    let agreed = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
    agreed["intervals"].as_array().expect("some").iter().any(|one| one["until"].is_null())
}

/// The first line agrees to the recording now, with `more` in the answer.
fn say(server: &Server, call: &str, more: &Value) -> Outcome {
    let mut yes = said(&server.time(), 0, "record", true);
    yes.as_object_mut().expect("one").extend(more.as_object().expect("one").clone());
    send(server, call, &yes)
}

/// The switchboard's clock can be ahead or behind. What the second yes has too goes on.
#[test]
fn a_yes_for_less_ends_the_one_for_more_in_the_intervals_at_once() {
    let ends = |server: &Server, call: &str, detail: &str| -> Vec<Option<i128>> {
        let path = format!("/v1/sessions/{call}/agreed");
        let body = json!({"purpose": "record", "detail": detail});
        let agreed = server.post("recorder", &path, &body).expect("told");
        let format = &time::format_description::well_known::Rfc3339;
        let ms = |one: &str| {
            let time = time::OffsetDateTime::parse(one, format).expect("a time");
            time.unix_timestamp_nanos() / 1_000_000
        };
        let all = agreed["intervals"].as_array().expect("some").iter();
        all.map(|one| one["until"].as_str().map(ms)).collect()
    };
    let (this, all) = (json!({"days": 60}), json!({"days": 60, "scope": "all"}));
    let (part, part_of_all) =
        (json!({"detail": "summary"}), json!({"detail": "summary", "scope": "all"}));
    let (day, day_of_all) = (json!({"days": 1}), json!({"days": 1, "scope": "all"}));
    let mut wrong = Vec::new();
    for (what, more, less) in [
        ("summary", &this, &part),
        ("summary-of-all", &all, &part_of_all),
        ("days", &this, &day),
        ("days-of-all", &all, &day_of_all),
    ] {
        for (clock, is_ahead) in [("ahead", true), ("behind", false)] {
            let name = format!("less-{what}-{clock}");
            let server = Server::start(&name);
            server.john_is_known();
            let call = johns(&server);
            say(&server, &call, more).expect("filed");
            server.advance(MINUTE);
            let ms = 9 * u64::try_from(SECOND).expect("a number");
            let at = if is_ahead { server.now() + ms } else { server.now() - ms };
            let mut less = less.clone();
            less["at"] = common::text(at).into();
            say(&server, &call, &less).expect("filed");
            let came = server.now();
            let is_short = what.starts_with("summary");
            if server.is_yes(&call, "record") == is_short {
                wrong.push(format!("{name}: a decision"));
            }
            for wait in [0, 20 * SECOND, 2 * DAY] {
                server.advance(wait);
                let day = u64::try_from(DAY).expect("a number");
                let limit = i128::from(if is_short { came.min(at) } else { came + day });
                let is_over = |one: &Option<i128>| one.is_some_and(|one| one <= limit);
                let whole = ends(&server, &call, "full");
                if whole.len() != 1 || (is_short || wait > DAY) && !whole.iter().all(is_over) {
                    wrong.push(format!("{name}, {wait}: {whole:?}, and not after {limit}"));
                }
                let short = ends(&server, &call, "summary");
                if short.len() != 1 || wait < DAY && short != [None] {
                    wrong.push(format!("{name}, {wait}: a summary {short:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Both have the same time, so the one for more never stood alone, although the other came later.
#[test]
fn a_yes_for_less_of_the_same_moment_leaves_no_interval_for_more() {
    let server = Server::start("less-same-moment");
    server.john_is_known();
    let call = johns(&server);
    server.advance(MINUTE);
    let at = common::text(server.now() + 5 * u64::try_from(SECOND).expect("a number"));
    say(&server, &call, &json!({"days": 60, "at": at})).expect("filed");
    server.advance(10 * SECOND);
    say(&server, &call, &json!({"detail": "summary", "at": at})).expect("filed");
    let count = |detail: &str| {
        let path = format!("/v1/sessions/{call}/agreed");
        let body = json!({"purpose": "record", "detail": detail});
        let agreed = server.post("recorder", &path, &body).expect("told");
        agreed["intervals"].as_array().expect("a list").len()
    };
    assert_eq!((count("full"), count("summary")), (0, 1), "everything, and a summary");
}

fn tell(server: &Server, call: &str, what: &str) {
    server.post("switchboard", &format!("/v1/sessions/{call}/{what}"), &json!({})).expect("told");
}

/// A call in which John confirmed that he is on the line.
fn johns(server: &Server) -> String {
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    call
}

/// Each one has the same Call-ID.
fn same(server: &Server) -> String {
    let body = json!({"call_ids": ["same@192.0.2.1"], "parties": [human(None)]});
    let answer = server.post("switchboard", "/v1/sessions", &body).expect("a session");
    answer["session"].as_str().expect("a name").to_owned()
}

/// Each kind of thing with a time that is still to come when staff confirm the clock. A code has a test
/// of its own. A copy from while the clock was ahead comes to the same, also when that time has passed.
#[test]
fn nothing_by_a_clock_that_was_ahead_allows_more_when_staff_confirm_the_clock() {
    let whole = |server: &Server, call: &str| server.is_yes(call, "record");
    let (all, less) = (json!({"scope": "all"}), json!({"scope": "all", "detail": "summary"}));
    let mut wrong = Vec::new();
    // Whoever agreed and leaves is the one whose yes is enough.
    let one = RULES.replacen("about = 'participant'", "about = 'participant'\nparties = 'one'", 1);
    for what in ["join", "late join", "leave", "same call", "yes", "yes for less", "call"] {
        for is_restored in [false, true] {
            let name = format!("ahead-{}-{is_restored}", what.replace(' ', "-"));
            let mut server = Server::plain(&name, if what == "leave" { &one } else { RULES });
            server.john_is_known();
            // The clock is right. One with the same Call-ID is over before the other one begins.
            let over = same(&server);
            tell(&server, &over, "end");
            server.advance(MINUTE);
            let is_johns = matches!(what, "yes for less" | "call");
            let mut call = match what {
                "same call" => same(&server),
                _ if is_johns => johns(&server),
                _ => server.call(None, JANES_NUMBER),
            };
            match what {
                "yes" => {}
                _ if is_johns => drop(say(&server, &call, &all).expect("filed")),
                _ => drop(say(&server, &call, &json!({})).expect("filed")),
            }
            // It is three hours ahead.
            server.advance(3 * HOUR);
            let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
            server.put(JOHN, &known);
            match what {
                "join" => drop(join(&server, &call, &human(None)).expect("joined")),
                "leave" => tell(&server, &call, "parties/0/left"),
                "same call" => drop(same(&server)),
                "yes" => drop(say(&server, &call, &json!({"days": 1})).expect("filed")),
                "late join" => drop(server.call(None, JOHNS_NUMBER)),
                _ => {
                    call = johns(&server);
                    if what == "yes for less" {
                        say(&server, &call, &less).expect("filed");
                    }
                }
            }
            let older = copy(&mut server);
            // It is right again.
            server.advance(MINUTE - 3 * HOUR);
            assert!(!is_ready(&server));
            if what == "late join" {
                join(&server, &call, &human(None)).expect("joined");
            }
            let body = json!({"by": "A. Clerk", "reason": "the clock is right"});
            let release = server.post("staff", "/v1/release", &body).expect("the server opens");
            let calls = release["in_doubt"].as_array().expect("some");
            assert!(calls.contains(&json!(call)) && !calls.contains(&json!(over)), "{what}");
            server.advance(MINUTE);
            if what == "call" {
                say(&server, &call, &less).expect("filed");
                server.advance(MINUTE);
            }
            // A person gets three messages in an hour.
            server.advance(HOUR);
            if is_restored {
                server.advance(3 * HOUR);
                server.restart(|files| files.restore(&older));
                assert!(is_ready(&server));
            }
            let is_more = match what {
                "yes" => whole(&server, &call),
                "yes for less" | "call" => {
                    let next = johns(&server);
                    whole(&server, &next)
                }
                _ => is_open(&server, &call),
            };
            if is_more {
                wrong.push((what, is_restored));
            }
            let held = format!("SELECT stories IS NOT NULL FROM session WHERE id = '{call}'");
            assert_eq!(number(&server, &held), 1, "{what} {is_restored}");
            let time = server.now();
            let confirmed = format!("SELECT count(*) FROM contact WHERE confirmed > {time}");
            assert_eq!(number(&server, &confirmed), 0, "{what} {is_restored}");
            // In a new call each of them can say it at once.
            if !is_restored {
                let is_johns = what == "yes for less";
                let next = if is_johns { johns(&server) } else { server.call(None, JANES_NUMBER) };
                // The same as then, and after that for more.
                if is_johns && say(&server, &next, &less).is_err() {
                    wrong.push(("the same again", true));
                }
                server.advance(SECOND);
                let more = if is_johns { &all } else { &json!({}) };
                if say(&server, &next, more).is_err() || !whole(&server, &next) {
                    wrong.push((what, true));
                }
                // Another such release leaves it alone.
                server.advance(HOUR);
                server.call(None, JANES_NUMBER);
                server.advance(MINUTE - HOUR);
                server.confirm_time();
                assert!(whole(&server, &next), "{what}");
            }
        }
    }
    assert_eq!(wrong, []);
}

/// A call that is in doubt from its beginning, because John has to be asked again.
#[test]
fn a_call_beside_one_that_is_in_doubt_is_in_doubt_when_staff_confirm_the_clock() {
    let mut server = server("ahead-in-doubt");
    let hers = server.call(None, JANES_NUMBER);
    let older = copy(&mut server);
    erase_john(&server);
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    let good = close_beside(&mut server, &older);
    let path = format!("/v1/sessions/{hers}/parties/0");
    server.post("switchboard", &path, &json!({"taken_for": JOHN})).expect("named");
    release_with(&server, &good);
    server.advance(MINUTE);
    let call = same(&server);
    say(&server, &call, &json!({})).expect("filed");
    server.advance(3 * HOUR);
    let body = json!({"call_ids": ["same@192.0.2.1"], "parties": [human(Some(JOHN))]});
    let begun = server.post("switchboard", "/v1/sessions", &body).expect("begun");
    assert_eq!(begun["ask_again"], true);
    server.advance(MINUTE - 3 * HOUR);
    let body = json!({"by": "A. Clerk", "reason": "the clock is right"});
    let release = server.post("staff", "/v1/release", &body).expect("the server opens");
    assert!(!is_open(&server, &call), "{release}");
    assert_eq!(release["in_doubt"], json!([call]));
}

/// The call was young enough for the right clock, and too old for the one that was ahead.
#[test]
fn a_dispute_by_a_clock_that_was_ahead_keeps_its_calls_after_a_restore() {
    let mut server = Server::plain("disputed-ahead", &format!("{RULES}[keep]\nrecord_days = 10\n"));
    server.john_is_known();
    server.confirm_time();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let mut yes = said(&server.time(), 0, "record", true);
    yes["days"] = 1.into();
    send(&server, &call, &yes).expect("filed");
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    for _ in 0..2 {
        server.advance(5 * DAY);
        server.call(None, JANES_NUMBER);
    }
    let older = copy(&mut server);
    server.advance(DAY - HOUR + 3 * HOUR);
    let body = json!({"session": call, "party": 0});
    server.post("website", "/v1/disputes", &body).expect("a dispute");
    server.advance(MINUTE - 3 * HOUR);
    server.confirm_time();
    let records = format!("SELECT count(*) FROM record WHERE session = '{call}'");
    assert!(number(&server, &records) > 0);
    server.advance(DAY);
    for _ in 0..2 {
        server.restart(|files| files.restore(&older));
        assert!(is_ready(&server));
        assert!(number(&server, &records) > 0);
    }
}

/// Whichever came first.
#[test]
fn a_no_with_the_time_of_a_yes_wins() {
    let server = server("no-of-the-same-time");
    for is_no_first in [false, true] {
        let call = server.call(None, JANES_NUMBER);
        let [yes, no] = [true, false].map(|yes| said(&server.time(), 0, "record", yes));
        let (first, second) = if is_no_first { (&no, &yes) } else { (&yes, &no) };
        for one in [first, second, first, second] {
            let _ = send(&server, &call, one);
        }
        assert!(!server.is_yes(&call, "record"), "{is_no_first}");
    }
}

#[test]
fn a_no_counts_for_each_question_of_the_last_day_on_every_way() {
    let server = server("every-way");
    // Jane shares the number of John for a while.
    let both = json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]);
    server.put(JANE, &both);
    server.advance(30 * DAY);
    let reply = |channel: &str, from: &str, text: &str| {
        let body = json!({"channel": channel, "from": from, "text": text});
        server.post("messages", "/v1/replies", &body).expect("an answer")
    };
    let train = json!({"party": 0, "items": [{"purpose": "train", "scope": "this"}]});
    let mut by_call = train.clone();
    by_call["channel"] = "new-call".into();
    for (asked, answered) in [("text-message", "new-call"), ("new-call", "text-message")] {
        server.advance(DAY + HOUR);
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let body = if asked == "new-call" { &by_call } else { &train };
        let code = server.confirm(&call, body).expect("a code");
        let text = if asked == "new-call" { code } else { format!("{} {code}", server.word()) };
        assert_eq!(reply(asked, JOHNS_NUMBER, &text)["result"], "confirmed");
        assert!(server.is_yes(&call, "train"));
        let answer = reply(answered, JOHNS_NUMBER, "NO");
        assert_eq!(answer["result"], "disputed", "{asked} {answered}");
        assert_eq!(server.why(&call, "train"), ["disputed"]);
        // Nobody has looked at it yet, so the second one is the same.
        assert_eq!(reply(asked, JOHNS_NUMBER, "NO")["disputes"], answer["disputes"]);
        // And after that he can say it again.
        let same = json!({"outcome": "same-person"});
        close(&server, &answer["disputes"][0], &same).expect("closed");
        let again = reply(answered, JOHNS_NUMBER, "NO");
        assert_eq!(again["result"], "disputed", "{asked} {answered}");
        assert_ne!(again["disputes"], answer["disputes"]);
        assert_eq!(server.why(&call, "train"), ["disputed"]);
    }

    // One number of two persons, and two calls.
    server.advance(DAY + HOUR);
    let calls = [(JOHN, JOHNS_NUMBER), (JANE, JANES_NUMBER)].map(|(name, number)| {
        let call = server.call(Some(name), number);
        server.confirm(&call, &train).expect("a code");
        call
    });
    let one = |number: &str| json!({"kind": "personal-mobile", "value": number});
    server.put(JANE, &json!([one(JANES_NUMBER), one(JOHNS_NUMBER)]));
    let answer = reply("text-message", JOHNS_NUMBER, "NO");
    assert_eq!(answer["disputes"].as_array().expect("names").len(), 2, "{answer}");
    for call in &calls {
        assert_eq!(server.why(call, "train"), ["disputed"]);
    }
}

/// What the stop log has is done in the older database, whatever is wrong beside it.
#[test]
fn a_release_after_a_restore_loses_no_stop_that_the_log_still_has() {
    for (what, is_mended) in
        [("repeated", false), ("no-repeated", false), ("stops", true), ("half", false)]
    {
        let mut server = server(&format!("release-{what}"));
        let calls = [(); 3].map(|()| {
            let call = server.call(None, JANES_NUMBER);
            server.press(&call, 0, &json!({"record": true})).expect("filed");
            call
        });
        let less = server.call(None, JANES_NUMBER);
        let mut yes = said(&server.time(), 0, "record", true);
        yes["days"] = 100.into();
        send(&server, &less, &yes).expect("filed");
        server.checkpoints = std::time::Duration::from_millis(20);
        let older = copy(&mut server);
        server.advance(SECOND);
        yes = said(&server.time(), 0, "record", true);
        yes["days"] = 1.into();
        send(&server, &less, &yes).expect("filed");
        withdraw(&server, &calls[0], 0);
        withdraw(&server, &calls[1], 0);
        wait_for_checkpoint(&server);
        let path = log(&server);
        let good = std::fs::read(&path).expect("the stop log");
        let repeated = path.with_file_name("repeated.log");
        server.restart(|files| {
            files.restore(&older);
            match what {
                "repeated" => std::fs::write(&repeated, "rec_x y z\n").expect("written"),
                "no-repeated" => std::fs::remove_file(&repeated).expect("removed"),
                // The last act, or the one before it.
                _ => {
                    let mut text = good.clone();
                    let from = if what == "half" { text.len() - 20 } else { text.len() / 2 };
                    text[from..from + 4].fill(b'-');
                    std::fs::write(&path, text).expect("written");
                }
            }
        });
        assert!(!is_ready(&server), "{what}");
        // Somebody takes something back in the meantime.
        withdraw(&server, &calls[2], 0);
        let release = json!({"by": "A. Clerk", "reason": "looked at it"});
        if is_mended {
            // A good file in its place, without a start. Nobody has to say which database it is.
            std::fs::write(&path, &good).expect("written");
            server.post("staff", "/v1/release", &release).expect("released");
        } else {
            let answer = server.post("staff", "/v1/release", &release);
            assert_eq!(answer, refused(409, "which-database"), "{what}");
            // It is a backup, and what the files had is there all the same.
            server.release("restored");
        }
        for _ in 0..2 {
            assert!(is_ready(&server), "{what}");
            let count = if what == "half" { 1 } else { 2 };
            for call in calls[..count].iter().chain(&calls[2..]) {
                assert_eq!(server.why(call, "record"), ["withdrawn"], "{what}");
            }
            // The one for less is lost, and it had ended the other one.
            assert!(!server.is_yes(&less, "record"), "{what}");
            server.restart(|_| ());
        }
    }
}

/// The mark and the last checkpoint are written after the database has an entry. The acts are there
/// before that, so after a crash a database can lack one and be the one that was in use.
#[test]
fn a_database_that_the_files_prove_to_be_a_backup_is_not_taken_for_the_current_one() {
    // With the good part of the stop log nothing is done again, if only the last act is damaged.
    let cases = [
        ("position", "repeated.log"),
        ("checkpoints.log", "repeated.log"),
        ("nothing", "repeated.log"),
        ("position", "stops.log"),
        ("checkpoints.log", "stops.log"),
    ];
    for (lacks, bad) in cases {
        let mut server = server(&format!("proof-{lacks}-{bad}"));
        let [call, other, third] = [(); 3].map(|()| {
            let call = server.call(None, JANES_NUMBER);
            server.press(&call, 0, &json!({"record": true})).expect("filed");
            call
        });
        server.stop();
        let older = server.files.back_up();
        let files = ["position", "checkpoints.log"];
        let path = |name: &str| server.files.place.join("stop-log").join(name);
        let before = files.map(|name| std::fs::read(path(name)).expect(name));
        let paths = files.map(path);
        server.checkpoints = std::time::Duration::from_millis(20);
        server.restart(|_| ());
        withdraw(&server, &call, 0);
        wait_for_checkpoint(&server);
        let last = number(&server, "SELECT seq FROM head");
        server.restart(|files| {
            files.restore(&older);
            for ((name, path), text) in
                ["position", "checkpoints.log"].iter().zip(&paths).zip(&before)
            {
                if *name != lacks {
                    std::fs::write(path, text).expect("written");
                }
            }
            let path = paths[0].with_file_name(bad);
            if bad == "stops.log" {
                std::fs::write(path, "1 - x y\n").expect("written");
            } else {
                std::fs::remove_file(path).expect("removed");
            }
        });
        assert!(!is_ready(&server), "{lacks}");
        // It files what it is told all the same, and its journal comes as far as the lost one.
        for _ in 0..50 {
            withdraw(&server, &third, 0);
        }
        assert!(number(&server, "SELECT seq FROM head") > last);
        server.restart(|_| ());
        assert!(!is_ready(&server), "{lacks}");
        let mut release = json!({"by": "A. Clerk", "reason": "looked at it"});
        release["database"] = "current".into();
        let answer = server.post("staff", "/v1/release", &release);
        let is_backup = lacks != "nothing";
        if is_backup {
            assert_eq!(answer, refused(409, "older-database"), "{lacks}");
            assert!(!is_ready(&server));
            server.release("restored");
        } else {
            answer.expect("released");
        }
        assert!(!server.is_yes(&call, "record"), "{lacks}");
        if bad != "stops.log" {
            assert_eq!(server.why(&call, "record"), ["withdrawn"], "{lacks}");
        }
        assert_eq!(server.is_yes(&other, "record"), !is_backup, "{lacks}");
    }
}

/// The last checkpoint says how many acts there were.
#[test]
fn an_older_copy_beside_a_shortened_stop_log_stays_closed() {
    for first in ["start", "release", "current", "good"] {
        let mut server = server(&format!("shortened-{first}"));
        let [call, other] = [(); 2].map(|()| {
            let call = server.call(None, JANES_NUMBER);
            server.press(&call, 0, &json!({"record": true})).expect("filed");
            call
        });
        let older = copy(&mut server);
        server.checkpoints = std::time::Duration::from_millis(20);
        server.restart(|_| ());
        withdraw(&server, &call, 0);
        wait_for_checkpoint(&server);
        let acts = "SELECT count(*) FROM stop";
        let all = number(&server, acts);
        let path = log(&server);
        let good = std::fs::read(&path).expect("the stop log");
        server.restart(|files| {
            files.restore(&older);
            let text = std::fs::read_to_string(&path).expect("the stop log");
            let database = files.place.join("data").join("consent.sqlite");
            let database = rusqlite::Connection::open(database).expect("the database");
            let known: u64 = database.query_row(acts, [], |row| row.get(0)).expect("a number");
            assert!(known < all);
            let known = usize::try_from(known).expect("a few");
            let kept: String = text.split_inclusive('\n').take(known).collect();
            std::fs::write(&path, kept).expect("written");
        });
        assert!(!is_ready(&server));
        // What the closed server does itself is not what the file had.
        for _ in 0..20 {
            withdraw(&server, &other, 0);
        }
        assert!(number(&server, acts) > all);
        if first == "start" {
            server.restart(|_| ());
        }
        assert!(!is_ready(&server), "{first}");
        let mut release = json!({"by": "A. Clerk", "reason": "looked at it"});
        if first != "current" {
            let answer = server.post("staff", "/v1/release", &release);
            assert_eq!(answer, refused(409, "which-database"), "{first}");
        }
        release["database"] = "current".into();
        let answer = server.post("staff", "/v1/release", &release);
        assert_eq!(answer, refused(409, "older-database"), "{first}");
        if first == "good" {
            std::fs::write(&path, &good).expect("written");
            release["database"] = Value::Null;
            server.post("staff", "/v1/release", &release).expect("released");
        } else {
            server.release("restored");
        }
        assert!(is_ready(&server), "{first}");
        for call in [&call, &other] {
            assert!(!server.is_yes(call, "record"), "{first}");
        }
    }
}

/// The copy that is restored last has the call and not the reply. The one in which he was erased
/// did not have the call.
#[test]
fn an_erasure_in_an_older_copy_keeps_a_no_to_a_question() {
    let mut server = server("no-to-a-question");
    let older = copy(&mut server);
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let question = json!({"party": 0, "items": [{"purpose": "record", "scope": "this"}]});
    server.confirm(&call, &question).expect("a code");
    assert!(server.is_yes(&call, "record"));
    let newer = copy(&mut server);
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql = "SELECT id FROM dispute WHERE closed IS NULL";
    let opened: String = database.query_row(sql, [], |row| row.get(0)).expect("a dispute");
    drop(database);
    let same = json!({"outcome": "same-person"});
    close(&server, &json!(opened), &same).expect("closed");
    assert!(!server.is_yes(&call, "record"));
    server.restart(|files| files.restore(&older));
    server.send("customers", "DELETE", &format!("/v1/people/{JOHN}"), &json!({})).expect("erased");
    server.restart(|files| files.restore(&newer));
    assert!(is_ready(&server) && !server.is_yes(&call, "record"));
}

/// The first no is from before the yes. That it was said again is in no act.
#[test]
fn a_no_said_again_outlives_its_call_in_an_older_copy() {
    let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
    let mut server = Server::plain("said-and-aged", &rules);
    server.john_is_known();
    server.confirm_time();
    let call = server.call(None, JANES_NUMBER);
    withdraw(&server, &call, 0);
    let older = copy(&mut server);
    server.advance(30 * SECOND);
    // Not for less: the stop log has that of a line without a name, so this copy keeps the call as long as
    // in use (SRV-447).
    send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
    let newer = copy(&mut server);
    server.restart(|files| files.restore(&older));
    let acts = std::fs::read(log(&server)).expect("the stop log");
    let last = server.now();
    withdraw(&server, &call, 0);
    assert_eq!(std::fs::read(log(&server)).expect("the stop log"), acts);
    let end = format!("/v1/sessions/{call}/end");
    server.post("switchboard", &end, &json!({})).expect("over");
    server.advance_and_confirm(30 * DAY);
    // This took the call out for its age. After a start in between the line would still be known.
    assert_eq!(number(&server, &format!("SELECT count(*) FROM session WHERE id = '{call}'")), 0);
    // What an erasure takes out of the stop log has the file of what was said again written anew.
    server.send("customers", "DELETE", &format!("/v1/people/{JOHN}"), &json!({})).expect("erased");
    let again = std::fs::read_to_string(log(&server).with_file_name("repeated.log"));
    let again = again.expect("the noes said again");
    let time = |line: &str| {
        let heard: Value = serde_json::from_str(line.split(' ').nth(4)?).ok()?;
        heard.as_object()?.values().filter_map(|one| one["apart"].as_u64()).max()
    };
    let is_last = |line: &str| time(line).is_some_and(|time| time.abs_diff(last) < 5_000);
    assert!(!again.is_empty() && again.lines().all(is_last), "{again}");
    server.restart(|files| files.restore(&newer));
    // The copy is from a month ago, and so somebody has to say that the clock is right.
    if !is_ready(&server) {
        server.confirm_time();
    }
    assert!(is_ready(&server) && !server.is_yes(&call, "record"));
}

/// The good part of a damaged stop log has a blank act, and the erasure that says so is lost.
#[test]
fn a_release_leaves_no_blank_act_that_nobody_lists() {
    let (mut server, call) = with_john("blank-acts");
    let older = copy(&mut server);
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    erase_john(&server);
    server.restart(|_| ());
    let path = log(&server);
    server.restart(|files| {
        files.restore(&older);
        let text = std::fs::read_to_string(&path).expect("the stop log");
        let (good, _) = text.rsplit_once(" - ").expect("a blank act");
        let blank = text[good.len()..].lines().next().expect("the rest of it");
        std::fs::write(&path, format!("{good}{blank}\n1 - x y\n")).expect("written");
    });
    assert!(!is_ready(&server));
    let answer = server.release("restored");
    assert_eq!(answer["blank"].as_array().map(Vec::len), Some(1), "{answer}");
    for _ in 0..2 {
        assert!(is_ready(&server));
        server.restart(|_| ());
    }
}

/// Two calls on hold keep what John said in one of them more than a year ago. That gets into the stop log behind the
/// deletion of a call of today: by his erasure, by what staff found, or by a release that has the stop log
/// of then. A copy from before the deletion hears of it all the same.
#[test]
fn a_deletion_stays_in_the_stop_log_beside_a_no_from_long_ago() {
    for way in ["erased", "somebody-else", "released"] {
        let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
        let mut server = Server::plain(&format!("beside-an-old-no-{way}"), &rules);
        server.restart(|files| {
            std::fs::write(files.place.join("server-name"), "main").expect("named");
        });
        server.john_is_known();
        server.confirm_time();
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let other = server.call(Some(JOHN), JOHNS_NUMBER);
        let holds = [&his, &other].map(|call| format!("/v1/sessions/{call}/hold"));
        for hold in &holds {
            server.post("staff", hold, &json!({"by": "x", "reason": "billing"})).expect("on hold");
        }
        let before = copy(&mut server);
        withdraw(&server, &his, 0);
        let all = json!({"session": his, "party": 0});
        let opened = (way == "somebody-else")
            .then(|| server.post("website", "/v1/disputes", &all).expect("opened"));
        let mut good = Vec::new();
        if way == "released" {
            good = close_beside(&mut server, &before);
            server.release("restored");
        }
        server.advance_and_confirm(400 * DAY);
        let call = server.post(
            "switchboard",
            "/v1/sessions",
            &json!({"recorder": "relay-1", "parties": [human(None), {"kind": "machine"}]}),
        );
        let call = call.expect("begun")["session"].as_str().expect("a name").to_owned();
        let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
        let path = format!("/v1/sessions/{call}/end");
        server.post("switchboard", &path, &json!({})).expect("over");
        let older = copy(&mut server);
        let day = server.time()[..10].to_owned();
        let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
        let done = server.post("website", "/v1/withdrawals", &body).expect("done");
        assert_eq!(done["own_data"]["state"], "removed");
        match way {
            "erased" => {
                let end = json!({"by": "x", "reason": "billing"});
                for hold in &holds {
                    server.post("staff", &format!("{hold}/end"), &end).expect("ended");
                }
                erase_john(&server);
            }
            "somebody-else" => {
                let more = json!({"outcome": "other-person", "calls": [his, other]});
                close(&server, &opened.expect("one")["dispute"], &more).expect("closed");
            }
            _ => {
                server.restart(|files| {
                    std::fs::write(files.place.join("stop-log/stops.log"), &good).expect("written");
                });
                release_told(&server);
            }
        }
        for _ in 0..2 {
            server.advance(DAY);
            server.restart(|_| ());
            assert!(is_ready(&server), "{way}");
        }
        server.restart(|files| files.restore(&older));
        assert!(is_ready(&server), "{way}");
        assert_eq!(server.why(&call, "record"), ["deleted"], "{way}");
        let list =
            server.get("files", "/v1/recordings/changes?recorder=relay-1")["changes"].clone();
        // After a release that gave up acts a hold can be lost, so the recording waits for staff.
        let state = if way == "released" { "held" } else { "deleted" };
        let is_told = |one: &Value| one["session"] == *call && one["state"] == state;
        assert!(list.as_array().expect("a list").iter().any(is_told), "{way}: {list}");
    }
}

/// A call of John was deleted, and its data is gone in the copy that is returned. The server has the story in
/// which it was there longer. Beside it there are another call of his, and one from his number without his
/// name. Each has a yes.
struct GoneHere {
    server: Server,
    call: String,
    other: String,
    nameless: String,
    copy: PathBuf,
}

impl GoneHere {
    fn new(name: &str) -> Self {
        let mut server = Server::plain(&format!("gone-here-{name}"), &with_basis());
        server.john_is_known();
        let [call, other] = [(); 2].map(|()| johns(&server));
        let nameless = server.call(None, JOHNS_NUMBER);
        let [yes, ..] = [&call, &other, &nameless]
            .map(|call| server.press(call, 0, &json!({"record": true})).expect("filed"));
        let longer = copy(&mut server);
        let path = log(&server);
        let before = std::fs::read(&path).expect("the stop log");
        tell(&server, &call, "end");
        let day = server.time()[..10].to_owned();
        let delete = json!({"reference": yes["reference"], "call_date": day, "delete": true});
        let done = server.post("website", "/v1/withdrawals", &delete).expect("done");
        assert_eq!(done["own_data"]["state"], "removed");
        let copy = copy(&mut server);
        server.restart(|files| {
            files.restore(&longer);
            std::fs::write(&path, &before).expect("written");
        });
        assert!(is_ready(&server), "{name}");
        Self { server, call, other, nameless, copy }
    }

    /// John says something in the call that is for all of his calls.
    fn say(&self, what: &str) {
        let about = json!({"session": self.call, "party": 0});
        match what {
            "withdrawal" => _ = withdraw(&self.server, &self.call, 0),
            "refusal" => {
                let mut no = said(&self.server.time(), 0, "record", false);
                no["scope"] = "all".into();
                send(&self.server, &self.call, &no).expect("filed");
            }
            "objection" => {
                self.server.post("website", "/v1/objections", &about).expect("done");
            }
            _ => _ = self.server.post("website", "/v1/disputes", &about).expect("opened"),
        }
    }

    /// The copy is in the place of the database, and staff release it with the stop log of the other story.
    fn release(&mut self) {
        let good = close_beside(&mut self.server, &self.copy);
        release_with(&self.server, &good);
        self.nothing_is_there_again("after the release");
    }

    fn restore(&mut self) {
        let copy = &self.copy;
        self.server.restart(|files| files.restore(copy));
        self.nothing_is_there_again("in an older copy");
    }

    /// Its data stays away by SRV-445, and the answer is that it was deleted.
    fn nothing_is_there_again(&self, when: &str) {
        assert!(is_ready(&self.server), "{when}");
        assert_eq!(self.server.why(&self.call, "record"), ["deleted"], "{when}");
        let sql = format!(
            "SELECT (SELECT count(*) FROM record WHERE session = '{0}')
                + (SELECT count(*) FROM objection WHERE session = '{0}')",
            self.call
        );
        assert_eq!(number(&self.server, &sql), 0, "{when}");
    }

    fn objections(&self, of: &str) -> u64 {
        number(&self.server, &format!("SELECT count(*) FROM objection WHERE {of}"))
    }
}

/// What John said in such a call holds for him after the release, and in an older copy after it: a no for all
/// calls by SRV-240, an objection by SRV-178, and a dispute by LIB-426 and SRV-322. An objection ends no yes
/// (SRV-167), but a release of a backup does (SRV-267), so there is no record then.
#[test]
fn what_was_said_in_a_call_whose_data_is_gone_holds_for_the_person() {
    for (what, code) in [
        ("withdrawal", "withdrawn"),
        ("refusal", "refused"),
        ("objection", "no-record"),
        ("dispute", "disputed"),
    ] {
        let mut gone = GoneHere::new(what);
        gone.say(what);
        gone.release();
        for when in ["after the release", "in an older copy"] {
            assert_eq!(gone.server.why(&gone.other, "record"), [code], "{what} {when}");
            let objects = gone.objections("person = 'per_john'") > 0;
            assert_eq!(objects, what == "objection", "{what} {when}");
            gone.restore();
        }
    }
}

/// A line gets his name only after the release. A no for all calls reaches it by SRV-269, and an objection
/// stays for his calls by SRV-178. His dispute is still open by SRV-322, and by LIB-426 that is a no for a line
/// without a record too. Until the name is there, the line has none, because the release ends each yes (SRV-267).
#[test]
fn what_was_said_in_a_call_whose_data_is_gone_holds_for_a_line_with_a_later_name() {
    for (what, code) in [
        ("withdrawal", "withdrawn"),
        ("refusal", "refused"),
        ("objection", "no-record"),
        ("dispute", "disputed"),
    ] {
        let mut gone = GoneHere::new(&format!("named-{what}"));
        gone.say(what);
        gone.release();
        assert_eq!(gone.server.why(&gone.nameless, "record"), ["no-record"], "{what}");
        let line = format!("/v1/sessions/{}/parties/0", gone.nameless);
        gone.server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        assert_eq!(gone.server.why(&gone.nameless, "record"), [code], "{what}");
        let open = "SELECT count(*) FROM dispute WHERE person = 'per_john' AND closed IS NULL";
        assert_eq!(number(&gone.server, open) > 0, what == "dispute", "{what}");
        assert_eq!(gone.objections("person = 'per_john'") > 0, what == "objection", "{what}");
    }
}

/// John goes off file after it. His erasure leaves what he said on the line of his other call: each no by
/// SRV-316, and an objection by SRV-178. No yes comes back by it (SRV-141).
#[test]
fn what_was_said_in_a_call_whose_data_is_gone_stays_after_an_erasure() {
    for (what, code) in
        [("withdrawal", "withdrawn"), ("refusal", "refused"), ("objection", "no-record")]
    {
        let mut gone = GoneHere::new(&format!("erased-{what}"));
        gone.say(what);
        erase_john(&gone.server);
        gone.release();
        for when in ["after the release", "in an older copy"] {
            assert_eq!(gone.server.why(&gone.other, "record"), [code], "{what} {when}");
            let of_line = format!("session = '{}' AND party = 0", gone.other);
            assert_eq!(gone.objections(&of_line) > 0, what == "objection", "{what} {when}");
            gone.restore();
        }
    }
}

/// If the last entry is more than a week ago, somebody has to confirm the time.
fn days_later(server: &Server, days: i64) {
    server.advance(days * DAY);
    if !is_ready(server) {
        server.confirm_time();
    }
}

/// In the first call John agreed to training and recording in all his calls, and a week later to a summary of
/// the recording. The same report comes once more with another time, and too late. Only an older copy files a
/// no for it in his second call. That makes the call no younger (SRV-168), so it is gone at the same time as
/// in use (SRV-323), also if a dispute about all that he said was opened after it.
#[test]
fn a_no_that_only_a_restore_files_keeps_no_call_longer() {
    for is_disputed in [false, true] {
        let weak = "[purpose.train]\nlevel = 0\nallow_weak = true";
        let rules = RULES.replace("[purpose.train]", weak) + "[keep]\nrecord_days = 10\n";
        let mut server = Server::plain(&format!("no-younger-{is_disputed}"), &rules);
        server.john_is_known();
        server.confirm_time();
        let first = johns(&server);
        let all = |server: &Server, more: Value| {
            let mut answer = json!({
                "party": 0, "by": "key-press", "at": server.time(), "scope": "all",
                "prompt": {"id": "record-en", "version": 3, "language": "en"},
            });
            answer.as_object_mut().expect("one").extend(more.as_object().expect("one").clone());
            answer
        };
        let yes = all(&server, json!({"answers": {"record": true, "train": true}}));
        send(&server, &first, &yes).expect("filed");
        server.advance(MINUTE);
        let second = johns(&server);
        tell(&server, &second, "end");
        // Another copy can have a yes for more from now on.
        let begin = copy(&mut server);
        withdraw(&server, &server.call(None, JANES_NUMBER), 0);
        server.restart(|files| files.restore(&begin));
        days_later(&server, 8);
        withdraw(&server, &server.call(None, JANES_NUMBER), 0);
        let older = copy(&mut server);
        let summary = |server: &Server, at: u64| {
            let less = json!({"answers": {"record": true}, "detail": "summary"});
            let mut less = all(server, less);
            less["at"] = common::text(at).into();
            less
        };
        let said = server.now();
        send(&server, &first, &summary(&server, said)).expect("filed");
        server.advance(MINUTE);
        assert_eq!(send(&server, &first, &summary(&server, said + 20_000)), refused(409, "late"));
        if is_disputed {
            let about = json!({"session": first, "party": 0});
            server.post("website", "/v1/disputes", &about).expect("opened");
        }
        let asks = |server: &Server| {
            let ask = json!({"purpose": "train", "session": second, "used_by": "x"});
            server.post("recorder", "/v1/decisions", &ask).map(|answer| answer["allow"] == true)
        };
        if !is_disputed {
            assert_eq!(asks(&server), Ok(true));
        }
        days_later(&server, 3);
        let gone = Err((404, "unknown-session".to_owned()));
        assert_eq!(asks(&server), gone, "in use, {is_disputed}");
        server.restart(|files| files.restore(&older));
        days_later(&server, 0);
        assert_eq!(asks(&server), gone, "in the copy, {is_disputed}");
    }
}

/// The days on which a call is asked for, from its beginning on, and whether it is there.
type Days = [(i64, bool); 3];

/// John agreed in all his calls to the recording, and then in one to a summary for twelve days. What `how`
/// names comes after it, or is that nobody has a name in that call and said no in it before. `way` is how the
/// server gets to where it is asked: in use, in a copy from before that yes, or by a release that brings the
/// two together. Returns each day on which it is not as it has to be.
fn wrong_days(how: &str, way: &str, days: Days) -> Vec<String> {
    let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
    let mut server = Server::plain(
        &format!("same-day-{}-{}", how.replace(' ', "-"), way.replace(' ', "-")),
        &rules,
    );
    server.john_is_known();
    server.confirm_time();
    let [mut call, other] = [(); 2].map(|()| johns(&server));
    if how == "no name" {
        call = server.call(None, JANES_NUMBER);
        withdraw(&server, &call, 0);
    }
    let mut all = said(&server.time(), 0, "record", true);
    all["scope"] = "all".into();
    send(&server, &other, &all).expect("filed");
    server.advance(MINUTE);
    let older = copy(&mut server);
    let path = log(&server);
    let before = std::fs::read(&path).expect("the stop log");
    let mut less = said(&server.time(), 0, "record", true);
    (less["detail"], less["days"]) = ("summary".into(), 12.into());
    send(&server, &call, &less).expect("filed");
    tell(&server, &call, "end");
    match how {
        "erased" => erase_john(&server),
        "somebody else" => {
            let opened = dispute(&server, &call, 0);
            close(&server, &opened, &json!({"calls": [call]})).expect("closed");
        }
        "disputed" => {
            let all = json!({"session": other, "party": 0});
            server.post("website", "/v1/disputes", &all).expect("opened");
        }
        _ => {}
    }
    let sql = "SELECT count(*) FROM event WHERE body ->> '$.record.by' = 'cut-down'";
    assert_eq!(number(&server, sql), 0, "{how}: only a restore files it");
    match way {
        "in use" => {}
        "a copy" => server.restart(|files| files.restore(&older)),
        "a copy twice" => {
            for _ in 0..2 {
                server.restart(|files| files.restore(&older));
                days_later(&server, 0);
            }
        }
        "a release of the copy" => {
            let good = close_beside(&mut server, &older);
            release_with(&server, &good);
        }
        _ => {
            let full = copy(&mut server);
            server.restart(|files| {
                files.restore(&older);
                std::fs::write(&path, &before).expect("written");
            });
            withdraw(&server, &server.call(None, JANES_NUMBER), 0);
            let good = close_beside(&mut server, &full);
            release_with(&server, &good);
        }
    }
    let mut wrong = Vec::new();
    for (days, stays) in days {
        days_later(&server, days);
        let ask = json!({"purpose": "record", "session": call, "used_by": "x"});
        let told = server.post("recorder", "/v1/decisions", &ask);
        if told.is_ok() != stays {
            wrong.push(format!("{how}, {way}, {days} days later: {told:?}"));
        }
    }
    wrong
}

/// Twelve days of the yes and ten of the rules: on the 21st day after it the call is there, and on the 23rd it
/// is gone (SRV-168), unless a dispute is open. A copy that lacks the yes, as after a restore or a crash before
/// the database had it, comes to the same.
#[test]
fn a_call_ends_on_the_same_day_in_a_copy_that_lacks_its_last_yes() {
    let over = [(11, true), (10, true), (2, false)];
    let stays = [(11, true), (10, true), (2, true)];
    let mut wrong = Vec::new();
    for how in ["nothing", "no name", "erased", "somebody else", "disputed"] {
        let days = if how == "disputed" { stays } else { over };
        for way in ["in use", "a copy", "a copy twice"] {
            wrong.extend(wrong_days(how, way, days));
        }
    }
    for way in ["a release of the copy", "a release of the other story"] {
        wrong.extend(wrong_days("nothing", way, over));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The question for a summary is there, and John answers five minutes later. From the question on nobody can
/// say any more that the recording in full is what he wants.
#[test]
fn a_yes_by_a_message_limits_an_earlier_one_from_its_question_on() {
    let server = server("limits-from-the-question");
    let call = johns(&server);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.advance(MINUTE);
    let item = json!({"purpose": "record", "scope": "this", "detail": "summary"});
    let code = server.confirm(&call, &json!({"party": 0, "items": [item]})).expect("a code");
    let word = server.word();
    server.advance(MINUTE);
    let after_the_question = server.time();
    server.advance(4 * MINUTE);
    assert_eq!(server.reply(JOHNS_NUMBER, &format!("{word} {code}")), "confirmed");
    server.advance(MINUTE);
    let path = format!("/v1/sessions/{call}/agreed");
    let agreed = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
    let until = agreed["intervals"][0]["until"].as_str().expect("it has an end");
    assert!(until < after_the_question.as_str(), "{agreed}");
}

/// A STOP from a number that nobody has waits as long as somebody has to be put on file again.
#[test]
fn a_kept_number_stays_while_somebody_waits() {
    let mut server = Server::plain("old-number", &format!("{RULES}[keep]\nrecord_days = 1\n"));
    server.john_is_known();
    server.confirm_time();
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let older = copy(&mut server);
    erase_john(&server);
    let good = close_beside(&mut server, &older);
    withdraw(&server, &his, 0);
    server.reply("+12025550177", "STOP");
    let act = number(&server, "SELECT max(number) FROM stop");
    let is_blank = format!("SELECT act IS NULL FROM stop WHERE number = {act}");
    release_with(&server, &good);
    for (is_there, blank) in [(false, 0), (true, 1)] {
        if is_there {
            server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        }
        assert_eq!(number(&server, &is_blank), 0);
        server.advance(400 * DAY);
        server.confirm_time();
        server.restart(|_| ());
        assert_eq!(number(&server, &is_blank), blank, "{is_there}");
    }
}

/// John took back everything and objected to what is kept without a yes. A release takes him off file.
#[test]
fn a_call_in_doubt_has_no_basis_that_somebody_can_object_to() {
    let mut server = Server::plain("doubt-basis", &with_basis());
    server.john_is_known();
    let [call, his] = [(); 2].map(|()| server.call(Some(JOHN), JOHNS_NUMBER));
    let kept = |server: &Server| server.ask(&call, "call-data")["other_basis"].to_string();
    assert!(kept(&server).contains("fraud"));
    let object = json!({"session": his, "party": 0});
    server.post("website", "/v1/objections", &object).expect("done");
    assert!(!kept(&server).contains("fraud"), "it is for all of his calls");
    let older = copy(&mut server);
    erase_john(&server);
    let good = close_beside(&mut server, &older);
    withdraw(&server, &his, 0);
    std::fs::write(log(&server), good).expect("written");
    let (_, stories) = release_told(&server);
    assert_eq!(stories["off_file"], 1);
    // One that begins with his name before he is on file again.
    let late = server.call(Some(JOHN), JOHNS_NUMBER);
    for _ in 0..2 {
        let of_late = server.ask(&late, "call-data")["other_basis"].to_string();
        assert!(!kept(&server).contains("fraud") && !of_late.contains("fraud"), "{of_late}");
        server.restart(|_| ());
    }
}

/// The switchboard says again whom it took somebody for when the call began. No act says that he was
/// there already.
#[test]
fn a_name_that_the_call_began_with_is_nothing_new() {
    let (mut server, _) = with_john("name-again");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let older = copy(&mut server);
    withdraw(&server, &his, 0);
    let good = close_beside(&mut server, &older);
    let line = format!("/v1/sessions/{his}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    std::fs::write(log(&server), good).expect("written");
    let (_, stories) = release_told(&server);
    assert_eq!(stories, Value::Null);
    assert_eq!(number(&server, "SELECT count(*) FROM session WHERE doubt"), 0);
    assert_eq!(server.why(&his, "record"), ["withdrawn"]);
}

/// Nobody of the staff is reached without a login, and a closed server stores none.
#[test]
fn a_no_to_a_closed_server_reaches_a_member_of_staff_without_a_login() {
    for how in ["nothing", "answer", "withdrawal", "dispute", "objection"] {
        let mut server = Server::plain(&format!("closed-staff-{how}"), &with_basis());
        let staff = json!({"staff": true, "contacts": []});
        server.send("customers", "PUT", "/v1/people/agent", &staff).expect("a member of staff");
        let login = json!({"taken_for": "agent", "staff_login": true});
        let mut agent = login.clone();
        agent["kind"] = "human".into();
        let [first, other] = [(); 2].map(|()| server.call_of(&json!([agent])));
        // Nobody says who this is before the server closes.
        let line = server.call_of(&json!([{"kind": "human"}]));
        let mut yes = said(&server.time(), 0, "record", true);
        yes["scope"] = "all".into();
        send(&server, &first, &yes).expect("filed");
        assert!(server.is_yes(&other, "record"));
        let older = copy(&mut server);
        let good = close_beside(&mut server, &older);
        let path = format!("/v1/sessions/{line}/parties/0");
        server.post("switchboard", &path, &login).expect("named");
        let body = json!({"session": line, "party": 0});
        match how {
            "nothing" => {}
            "answer" => {
                let mut no = said(&server.time(), 0, "record", false);
                no["scope"] = "all".into();
                send(&server, &line, &no).expect("filed");
            }
            "withdrawal" => _ = withdraw(&server, &line, 0),
            "dispute" => _ = server.post("website", "/v1/disputes", &body).expect("a dispute"),
            _ => _ = server.post("website", "/v1/objections", &body).expect("done"),
        }
        assert_eq!(release_with(&server, &good)["database"], Value::Null);
        for _ in 0..2 {
            let is_no = ["answer", "withdrawal", "dispute"].contains(&how);
            assert_eq!(server.is_yes(&other, "record"), !is_no, "{how}");
            let kept = server.ask(&other, "call-data")["other_basis"].to_string();
            assert_eq!(kept.contains("fraud"), how != "objection", "{how}: {kept}");
            server.restart(|_| ());
        }
    }
}

/// A stop from the line reaches the clerk in all calls after that too.
#[test]
fn a_login_stays_when_a_closed_server_hears_the_name_again() {
    let mut server = Server::plain("login-named-again", RULES);
    let staff = json!({"staff": true, "contacts": []});
    server.send("customers", "PUT", "/v1/people/agent", &staff).expect("a member of staff");
    let login = json!({"taken_for": "agent", "staff_login": true});
    let mut agent = login.clone();
    agent["kind"] = "human".into();
    let [first, other, line] = [(); 3].map(|()| server.call_of(&json!([agent])));
    let mut yes = said(&server.time(), 0, "record", true);
    yes["scope"] = "all".into();
    send(&server, &first, &yes).expect("filed");
    let older = copy(&mut server);
    let good = close_beside(&mut server, &older);
    let path = format!("/v1/sessions/{line}/parties/0");
    server.post("switchboard", &path, &login).expect("named again");
    release_with(&server, &good);
    assert!(server.is_yes(&other, "record"));
    let body = json!({"session": line, "party": 0});
    server.post("website", "/v1/disputes", &body).expect("a dispute");
    assert!(!server.is_yes(&other, "record"));
}

/// He was erased in the lost part and is on file again, with a number that only the stop log has.
#[test]
fn a_stop_to_a_closed_server_holds_for_whoever_is_on_file_again() {
    let mut server = Server::plain("stop-on-file-again", RULES);
    server.john_is_known();
    let older = copy(&mut server);
    erase_john(&server);
    let number_of_now = "+12025550177";
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": number_of_now}]));
    let good = close_beside(&mut server, &older);
    server.reply(number_of_now, "STOP");
    release_with(&server, &good);
    let stopped = format!("SELECT count(*) FROM contact WHERE person = '{JOHN}' AND stopped");
    assert_eq!(number(&server, &stopped), 1);
}

/// The lost part deleted the call. Its data goes when that hold has ended.
#[test]
fn a_hold_of_a_closed_server_keeps_a_call_that_the_lost_part_deleted() {
    let mut server = Server::plain("hold-of-a-deleted-call", RULES);
    let call = server.call(None, JANES_NUMBER);
    let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
    let day = server.time()[..10].to_owned();
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let older = copy(&mut server);
    let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(done["own_data"]["state"], "removed");
    let good = close_beside(&mut server, &older);
    let hold = format!("/v1/sessions/{call}/hold");
    server.post("staff", &hold, &json!({"by": "x", "reason": "billing"})).expect("on hold");
    release_with(&server, &good);
    let is_there = "SELECT count(*) FROM session WHERE NOT removed";
    assert_eq!(number(&server, is_there), 1);
    server.post("staff", &format!("{hold}/end"), &json!({"by": "x"})).expect("ended");
    server.restart(|_| ());
    assert_eq!(number(&server, is_there), 0);
}

/// The copy has only the yes for more, and the good stop log comes with the release.
#[test]
fn a_yes_for_less_ends_the_earlier_one_at_a_release_too() {
    let mut server = Server::plain("less-at-a-release", RULES);
    let call = server.call(None, JANES_NUMBER);
    let say = |server: &Server, days: u64| {
        let mut yes = said(&server.time(), 0, "record", true);
        yes["days"] = days.into();
        send(server, &call, &yes).expect("filed");
    };
    say(&server, 30);
    let older = copy(&mut server);
    server.advance(MINUTE);
    say(&server, 1);
    let good = close_beside(&mut server, &older);
    assert_eq!(release_with(&server, &good)["database"], Value::Null);
    assert!(!server.is_yes(&call, "record"));
}

/// The clock went back for an hour, and was right again by itself.
#[test]
fn a_no_that_is_said_again_when_the_clock_is_right_has_that_time() {
    let server = Server::plain("no-again-in-time", RULES);
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.advance(-HOUR);
    withdraw(&server, &call, 0);
    server.advance(2 * HOUR);
    withdraw(&server, &call, 0);
    server.advance(MINUTE);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    assert!(server.is_yes(&call, "record"));
}

/// Without a start of the server in between. The switchboard says of the yes that it came before the no.
#[test]
fn a_no_after_the_clock_was_confirmed_is_later_than_that() {
    let server = Server::plain("no-after-the-clock", RULES);
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.advance(22 * HOUR);
    withdraw(&server, &call, 0);
    server.advance(MINUTE - 22 * HOUR);
    server.confirm_time();
    server.advance(MINUTE);
    let yes = said(&server.time(), 0, "record", true);
    server.advance(5 * SECOND);
    withdraw(&server, &call, 0);
    let _ = send(&server, &call, &yes);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    server.advance(MINUTE);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    assert!(server.is_yes(&call, "record"));
}

/// The act of the erasure says when he said it, to the switchboard of the call.
#[test]
fn a_no_of_somebody_who_was_erased_keeps_its_time_in_an_older_copy() {
    let mut server = Server::plain("time-of-an-erased-no", RULES);
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let older = copy(&mut server);
    server.advance(MINUTE);
    let at = server.time();
    let mut no = said(&at, 0, "record", false);
    no["scope"] = "all".into();
    send(&server, &call, &no).expect("filed");
    server.advance(MINUTE);
    erase_john(&server);
    server.advance(HOUR);
    let until = |server: &Server| {
        let path = format!("/v1/sessions/{call}/agreed");
        let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
        told["intervals"][0]["until"].as_str().expect("an end").to_owned()
    };
    assert_eq!(until(&server), at);
    server.restart(|files| files.restore(&older));
    assert_eq!(until(&server), at);
}

/// Another yes of the later call keeps that one, and it was recorded with the one for all calls.
#[test]
fn a_yes_for_all_calls_stays_as_long_as_a_call_in_which_it_counted() {
    let rules =
        format!("{RULES}[purpose.transcribe]\nabout = 'participant'\n[keep]\nrecord_days = 30\n");
    let mut server = Server::plain("yes-as-long-as-a-call", &rules);
    server.john_is_known();
    server.confirm_time();
    let linked = |server: &Server| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        call
    };
    let end = |server: &Server, call: &str| {
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("ended")
    };
    let first = linked(&server);
    let mut yes = said(&server.time(), 0, "record", true);
    (yes["scope"], yes["days"]) = ("all".into(), 60.into());
    send(&server, &first, &yes).expect("filed");
    end(&server, &first);
    server.advance(50 * DAY);
    server.confirm_time();
    let later = linked(&server);
    assert!(server.is_yes(&later, "record"));
    let mut yes = said(&server.time(), 0, "transcribe", true);
    yes["days"] = 300.into();
    send(&server, &later, &yes).expect("filed");
    server.advance(MINUTE);
    end(&server, &later);
    let agreed_from = |server: &Server| {
        let path = format!("/v1/sessions/{later}/agreed");
        let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
        told["intervals"][0]["from"].clone()
    };
    let before = agreed_from(&server);
    assert!(before.is_string());
    server.advance(50 * DAY);
    server.confirm_time();
    server.restart(|_| ());
    assert_eq!(agreed_from(&server), before);
}

/// The database is an older copy, and the stop log is damaged. Returns the good one.
fn close_beside(server: &mut Server, older: &Path) -> Vec<u8> {
    let path = log(server);
    let good = std::fs::read(&path).expect("the stop log");
    server.restart(|files| {
        files.restore(older);
        std::fs::write(&path, "1 - x y\n").expect("written");
    });
    assert!(!is_ready(server));
    good
}

/// The good stop log is there again, and staff open the server.
fn release_with(server: &Server, good: &[u8]) -> Value {
    std::fs::write(log(server), good).expect("written");
    release_told(server).0
}

/// Staff send what the server asks for. Returns the answer, and the numbers of two stories.
fn release_told(server: &Server) -> (Value, Value) {
    let release = json!({"by": "A. Clerk", "reason": "looked at it"});
    server.open(&release).unwrap_or_else(|refused| {
        assert!(["older-database", "which-database"].contains(&&*refused.1), "{refused:?}");
        let release = json!({"by": "A. Clerk", "reason": "looked at it", "database": "restored"});
        server.open(&release).expect("released")
    })
}

/// John was erased and is on file anew, and Jane's line has his name. He took back everything. The
/// closed server has the older copy.
#[test]
fn whoever_has_two_stories_goes_off_file_and_their_noes_wait() {
    // What the closed server heard: the name of the line, which the copy has already or not, a no of
    // his in another call, or a STOP from his number. Or the STOP is in the lost part.
    for how in ["name", "known-name", "no", "stop", "lost-stop"] {
        let (mut server, call) = with_john(&format!("two-stories-{how}"));
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        let line = format!("/v1/sessions/{call}/parties/0");
        let name = |server: &Server| {
            server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        };
        if how == "known-name" {
            name(&server);
        }
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
        let older = copy(&mut server);
        erase_john(&server);
        server.put(JOHN, &known);
        name(&server);
        let theirs = server.call(Some(JOHN), JOHNS_NUMBER);
        withdraw(&server, &theirs, 0);
        if how == "lost-stop" {
            assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        }
        assert!(!server.is_yes(&call, "record"));
        let good = close_beside(&mut server, &older);
        match how {
            "no" => _ = withdraw(&server, &his, 0),
            "stop" => assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped"),
            _ => name(&server),
        }
        std::fs::write(log(&server), &good).expect("written");
        assert_eq!(
            server.post("staff", "/v1/release", &json!({"by": "x", "reason": "x"})),
            refused(409, "two-stories")
        );
        assert!(!is_ready(&server));
        let (_, stories) = release_told(&server);
        assert_eq!(stories["off_file"], 1, "{how}: {stories}");
        let on_file = format!("SELECT count(*) FROM person WHERE id = '{JOHN}'");
        let doubted = "SELECT count(*) FROM session WHERE doubt AND stories IS NOT NULL";
        for _ in 0..2 {
            assert!(!server.is_yes(&call, "record"), "{how}");
            assert_eq!(number(&server, &on_file), 0, "{how}");
            assert!(number(&server, doubted) > 0, "{how}");
            server.restart(|_| ());
        }
        // The files can still be those of before, as after a crash. Then it comes to the same.
        server.restart(|files| {
            std::fs::write(files.place.join("stop-log/stops.log"), &good).expect("written");
        });
        if !is_ready(&server) {
            server.release("restored");
        }
        assert!(!server.is_yes(&call, "record"), "{how}");
        // Nothing of the call is lost, and staff see it.
        let holds = server.get("staff", "/v1/holds");
        assert!(holds["holds"].to_string().contains("two-stories"), "{holds}");
        // A later yes of the line helps no call in doubt.
        server.advance(MINUTE);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        assert!(!server.is_yes(&call, "record"), "{how}");
        // His no is there again with his file.
        let contacts = json!({"contacts": known});
        let answer = server.send("customers", "PUT", &format!("/v1/people/{JOHN}"), &contacts);
        assert_eq!(answer.expect("on file")["ask_again"], true);
        assert!(!is_yes_beside_john(&server), "{how}");
        let stopped = format!("SELECT count(*) FROM contact WHERE person = '{JOHN}' AND stopped");
        assert_eq!(number(&server, &stopped), u64::from(how.ends_with("stop")), "{how}");
        // An older copy brings nothing back.
        server.restart(|files| files.restore(&older));
        assert!(is_ready(&server) && !server.is_yes(&call, "record"), "{how}");
        assert!(!is_yes_beside_john(&server), "{how}");
    }
}

/// What a release could not do for John opens disputes when he is on file again. Staff close all of them,
/// and then he can be erased and comes back, or all but one. Only that one is open, in each copy too.
#[test]
fn a_dispute_that_staff_closed_stays_closed_when_somebody_is_on_file_again() {
    for leaves_one in [false, true] {
        let (mut server, _) = with_john(&format!("closed-stays-closed-{leaves_one}"));
        let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let older = copy(&mut server);
        erase_john(&server);
        server.put(JOHN, &known);
        let line = format!("/v1/sessions/{his}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        let good = close_beside(&mut server, &older);
        withdraw(&server, &his, 0);
        assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
        std::fs::write(log(&server), &good).expect("written");
        assert_eq!(release_told(&server).1["off_file"], 1);
        let open = |server: &Server| -> Vec<String> {
            let holds = server.get("staff", "/v1/holds");
            let holds = holds["holds"].as_array().expect("a list");
            holds.iter().filter_map(|one| Some(one["dispute"].as_str()?.to_owned())).collect()
        };
        let close = |server: &Server, disputes: &[String]| {
            for dispute in disputes {
                let body = json!({"by": "Ann", "reason": "x", "outcome": "same-person"});
                let path = format!("/v1/disputes/{dispute}/close");
                server.post("staff", &path, &body).expect("closed");
            }
        };
        // The one of then has no name any more. It is about him no longer, and changes nothing here.
        close(&server, &open(&server));
        server.put(JOHN, &known);
        let back = copy(&mut server);
        let disputes = open(&server);
        assert_eq!(disputes.len(), 2, "what waited for him, and the NO of his number");
        close(&server, &disputes[usize::from(leaves_one)..]);
        let waits = "SELECT count(*) FROM mark WHERE words ->> '$.dispute'";
        assert_eq!(number(&server, waits), u64::from(leaves_one));
        if !leaves_one {
            erase_john(&server);
        }
        let gone = copy(&mut server);
        for copy in [None, Some(&older), Some(&back), Some(&gone)] {
            if let Some(copy) = copy {
                server.restart(|files| files.restore(copy));
                assert!(is_ready(&server), "{leaves_one} {copy:?}");
            }
            server.put(JOHN, &known);
            assert_eq!(open(&server).len(), usize::from(leaves_one), "{leaves_one} {copy:?}");
            if !leaves_one {
                erase_john(&server);
            }
        }
        if leaves_one {
            continue;
        }
        // The copy has them open, and a closed server hears of him what the stop log cannot have.
        let good = close_beside(&mut server, &back);
        assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        std::fs::write(log(&server), &good).expect("written");
        assert_eq!(release_told(&server).1["off_file"], 1);
        server.put(JOHN, &known);
        assert!(open(&server).is_empty(), "a release with two stories");
    }
}

/// John said no while the server was closed, and before it in the lost part. A line that gets his name
/// only when he is on file again has agreed to nothing since the first of the two, and to what was
/// before.
#[test]
fn a_no_that_waited_for_somebody_counts_from_when_it_was_said() {
    let (mut server, call) = with_john("two-stories-agreed");
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
    let older = copy(&mut server);
    erase_john(&server);
    server.put(JOHN, &known);
    let line = |call: &str| format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line(&his), &json!({"taken_for": JOHN})).expect("named");
    server.advance(MINUTE);
    let first = server.now();
    withdraw(&server, &his, 0);
    let good = close_beside(&mut server, &older);
    server.advance(MINUTE);
    withdraw(&server, &his, 0);
    std::fs::write(log(&server), &good).expect("written");
    release_told(&server);
    server.advance(HOUR);
    server.put(JOHN, &known);
    server.post("switchboard", &line(&call), &json!({"taken_for": JOHN})).expect("named");
    assert!(!server.is_yes(&call, "record"));
    let asked = json!({"purpose": "record"});
    let told = server.post("recorder", &format!("/v1/sessions/{call}/agreed"), &asked);
    let told = told.expect("told");
    let until = common::ms(&told["intervals"][0]["until"]);
    assert!((first..first + 1000).contains(&until), "{until} {first} {told}");
    server.advance(MINUTE);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    assert!(server.is_yes(&call, "record"));
}

/// The lost part erased John, who had said something in it, or made acts too old. The closed server took
/// nothing, or something of Jane.
#[test]
fn a_plain_restore_has_no_two_stories() {
    for is_closed in [false, true] {
        let (mut server, call) = with_john(&format!("plain-restore-{is_closed}"));
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        withdraw(&server, &his, 0);
        let older = copy(&mut server);
        erase_john(&server);
        server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        let blank = "SELECT count(*) FROM stop WHERE act IS NULL";
        assert!(number(&server, blank) > 0);
        if is_closed {
            let good = close_beside(&mut server, &older);
            withdraw(&server, &call, 0);
            std::fs::write(log(&server), good).expect("written");
            let (_, stories) = release_told(&server);
            assert_eq!(stories, Value::Null);
        } else {
            server.restart(|files| files.restore(&older));
            assert!(is_ready(&server));
        }
        assert_eq!(number(&server, "SELECT count(*) FROM mark"), 0);
        assert_eq!(number(&server, "SELECT count(*) FROM session WHERE doubt"), 0);
    }
}

/// A release took John off file. Nobody may go on with a call without his name, and a STOP or a NO from
/// a number that nobody has is kept until everybody is on file again.
#[test]
fn nobody_goes_on_without_somebody_who_waits() {
    let (mut server, hers) = with_john("off-file");
    let late = server.call(None, JANES_NUMBER);
    for call in [&hers, &late] {
        server.press(call, 0, &json!({"record": true})).expect("filed");
    }
    assert_eq!(server.reply("+12025550177", "STOP"), "not-on-file");
    let older = copy(&mut server);
    erase_john(&server);
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    let good = close_beside(&mut server, &older);
    let his = server.post(
        "switchboard",
        &format!("/v1/sessions/{hers}/parties/0"),
        &json!({"taken_for": JOHN}),
    );
    his.expect("named");
    let body = json!({"by": "Ann", "reason": "billing", "note": "case 17"});
    server.post("staff", &format!("/v1/sessions/{hers}/hold"), &body).expect("held");
    release_with(&server, &good);
    // It takes John off file, and staff still see why the call is held.
    let holds = server.get("staff", "/v1/holds");
    let mut holds = holds["holds"].as_array().expect("a list").iter();
    let billing = holds.find(|one| one["reason"] == "billing").expect("the hold");
    assert_eq!((&billing["session"], &billing["note"]), (&json!(hers), &json!("case 17")));

    // Here nothing was in doubt.
    assert!(server.is_yes(&late, "record") || server.why(&late, "record") == ["withdrawn"]);
    server.advance(MINUTE);
    server.press(&late, 0, &json!({"record": true})).expect("filed");
    assert!(server.is_yes(&late, "record"));
    assert_eq!(join(&server, &late, &human(Some(JOHN))), refused(409, "ask-again"));
    assert!(!server.is_yes(&late, "record"));
    let parties = json!({"parties": [human(Some(JOHN)), human(None)]});
    let begun = server.post("switchboard", "/v1/sessions", &parties).expect("begun");
    assert_eq!(begun["ask_again"], true);
    let call = begun["session"].as_str().expect("a name").to_owned();
    let named = format!(
        "SELECT count(*) FROM party WHERE person IS NOT NULL AND session IN ('{call}', '{late}')"
    );
    assert_eq!(number(&server, &named), 0, "the name is on no line");
    server.press(&call, 1, &json!({"record": true})).expect("filed");
    assert!(!server.is_yes(&call, "record"));

    // Whoever is changed now asks what was kept until then.
    server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
    let (one, other) = ("+12025550177", "+12025550178");
    assert_eq!(
        (server.reply(one, "STOP"), server.reply(other, "NO")),
        ("kept".into(), "kept".into())
    );
    let of_nobody = "+12025550176";
    assert_eq!(server.reply(of_nobody, "STOP"), "kept");
    let numbers = json!([
        {"kind": "personal-mobile", "value": one}, {"kind": "personal-mobile", "value": other},
    ]);
    server.put(JOHN, &numbers);
    assert_eq!(number(&server, "SELECT count(*) FROM contact WHERE stopped"), 1);
    let disputes =
        format!("SELECT count(*) FROM dispute WHERE person = '{JOHN}' AND closed IS NULL");
    assert!(number(&server, &disputes) > 0);
    // The lines that he was named for have the name now.
    let said_of_line = |server: &Server| {
        let sql = format!(
            "SELECT count(*) FROM party WHERE person = '{JOHN}' AND (session = '{call}' AND place = 0
                OR session = '{late}' AND place > 0)"
        );
        number(server, &sql)
    };
    assert_eq!((said_of_line(&server), number(&server, &named)), (2, 2));
    assert_eq!(server.reply("+12025550179", "STOP"), "not-on-file");
    // Nobody waits any more, and what was kept is done for whoever has the number next.
    server.put(JANE, &json!([{"kind": "personal-mobile", "value": of_nobody}]));
    assert_eq!(number(&server, "SELECT count(*) FROM contact WHERE stopped"), 2);
    // He can be erased for an older copy too, whoever has him.
    let named_him = copy(&mut server);
    server.restart(|files| files.restore(&named_him));
    assert_eq!(said_of_line(&server), 2);
    assert!(!server.is_yes(&call, "record") && !server.is_yes(&late, "record"));
}

/// A name that was refused while its person waits comes to its line with the stop log too, into a copy of
/// before. A line that got another name keeps that.
#[test]
fn a_line_gets_the_name_that_was_refused_when_they_are_on_file_again() {
    let (mut server, hers) = with_john("refused-name");
    let older = copy(&mut server);
    erase_john(&server);
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    let good = close_beside(&mut server, &older);
    let line = |call: &str| format!("/v1/sessions/{call}/parties/0");
    let his = json!({"taken_for": JOHN});
    server.post("switchboard", &line(&hers), &his).expect("named");
    release_with(&server, &good);
    server.put(JANE, &json!([]));
    let [one, other, third] = [(); 3].map(|()| server.call(None, JOHNS_NUMBER));
    let released = copy(&mut server);
    for call in [&one, &one, &other, &third] {
        let answer = server.post("switchboard", &line(call), &his);
        assert_eq!(answer, refused(409, "ask-again"));
    }
    // A report whose answer was lost says once more that a name of it was refused.
    let report = json!({
        "key": "00000000-0000-4000-8000-000000000001", "call_ids": ["a@pbx"], "parties": [human(Some(JOHN))],
    });
    let [first, second] =
        [(); 2].map(|()| server.post("switchboard", "/v1/sessions", &report).expect("begun"));
    assert_eq!((&first["session"], &first["ask_again"]), (&second["session"], &json!(true)));
    assert_eq!((&second["already"], &second["ask_again"]), (&json!(true), &json!(true)));
    server.post("switchboard", &line(&other), &json!({"taken_for": JANE})).expect("named");
    server.restart(|files| files.restore(&released));
    let on = |server: &Server, person: &str| {
        let sql = format!(
            "SELECT count(*) FROM party WHERE person = '{person}'
                AND session IN ('{one}', '{other}', '{third}')"
        );
        number(server, &sql)
    };
    assert_eq!((on(&server, JOHN), on(&server, JANE)), (0, 1));
    server.put(JOHN, &json!([]));
    assert_eq!((on(&server, JOHN), on(&server, JANE)), (2, 1));
}

/// An older copy gets noes in the name of somebody from the stop log, and not their file. The line of a call
/// waits for them all the same, and what is said on it then is for all of their calls.
#[test]
fn a_line_waits_for_somebody_of_whom_the_copy_has_only_noes() {
    let contacts = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
    for (name, others) in
        [("one", json!([])), ("two", json!([{"kind": "human", "taken_for": "clerk"}]))]
    {
        let (mut server, hers) = with_john(&format!("waits-known-{name}"));
        let staff = json!({"contacts": [], "staff": true});
        server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("on file");
        let older = copy(&mut server);
        erase_john(&server);
        server.put(JOHN, &contacts);
        let good = close_beside(&mut server, &older);
        let line = format!("/v1/sessions/{hers}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        release_with(&server, &good);
        server.put(JOHN, &contacts);
        server.restart(|files| files.restore(&older));
        let count = |table: &str, whose: &str| {
            number(&server, &format!("SELECT count(*) FROM {table} WHERE {whose} = '{JOHN}'"))
        };
        assert_eq!(count("person", "id"), 0, "{name}");
        assert!(count("record", "person") > 0, "{name}");

        server.advance(MINUTE);
        let mut parties = vec![human(Some(JOHN)), json!({"kind": "machine"})];
        parties.extend(others.as_array().expect("a list").iter().cloned());
        let report = json!({"call_ids": ["a@pbx"], "parties": parties});
        let begun = server.post("switchboard", "/v1/sessions", &report).expect("begun");
        assert_eq!(begun["ask_again"], true, "{name}");
        // A line that gets the name later, and one that comes later: the call is no for good.
        let others = [(); 2].map(|()| server.call(None, JANES_NUMBER));
        let [named, joined] = &others;
        for call in &others {
            server.press(call, 0, &json!({"record": true})).expect("a yes");
        }
        let line = format!("/v1/sessions/{named}/parties/0");
        let answer = server.post("switchboard", &line, &json!({"taken_for": JOHN}));
        assert_eq!(answer, refused(409, "ask-again"), "{name}");
        let line = format!("/v1/sessions/{joined}/parties");
        let answer = server.post("switchboard", &line, &human(Some(JOHN)));
        assert_eq!(answer, refused(409, "ask-again"), "{name}");
        for call in &others {
            assert!(!server.is_yes(call, "record"), "{name}: at once");
        }
        server.put(JOHN, &contacts);
        for call in &others {
            assert!(!server.is_yes(call, "record"), "{name}");
            let sql = format!(
                "SELECT count(*) FROM party WHERE session = '{call}' AND person = '{JOHN}'"
            );
            assert_eq!(number(&server, &sql), 1, "{name}");
        }
        server.advance(MINUTE);
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &json!({"record": true})).expect("a yes");
        assert!(server.is_yes(&call, "record"), "{name}");
        server.advance(MINUTE);
        let no = json!({"session": begun["session"], "party": 0});
        let answer = server.post("website", "/v1/withdrawals", &no).expect("a no");
        assert_eq!(answer["reached"], "person", "{name}");
        assert!(!server.is_yes(&call, "record"), "{name}");
    }
}

/// Most noes of somebody who waits are gone from the copy, or their mark has an objection or a dispute. Two
/// calls agreed to something, and then a line of each gets the name.
#[test]
fn a_call_with_somebody_who_waits_stops_whatever_the_copy_has_of_them() {
    let contacts = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
    let rules = with_basis().replace("\nabout = ", "\nparties = 'one'\nabout = ");
    for how in ["noes-gone", "objection", "dispute"] {
        let mut server = Server::plain(&format!("waits-with-{how}"), &rules);
        server.john_is_known();
        let hers = server.call(None, JANES_NUMBER);
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&his, &json!({"party": 0, "link": true}));
        let older = copy(&mut server);
        if how == "objection" {
            let body = json!({"session": his, "party": 0});
            server.post("website", "/v1/objections", &body).expect("filed");
        }
        erase_john(&server);
        server.put(JOHN, &contacts);
        let good = close_beside(&mut server, &older);
        let line = format!("/v1/sessions/{hers}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        if how == "dispute" {
            let body = json!({"session": hers, "party": 0});
            server.post("website", "/v1/disputes", &body).expect("opened");
        }
        release_with(&server, &good);
        server.put(JOHN, &contacts);
        server.restart(|files| files.restore(&older));
        if how == "noes-gone" {
            server.stop();
            let path = server.files.place.join("data").join("consent.sqlite");
            let database = rusqlite::Connection::open(path).expect("the database");
            let sql = "DELETE FROM record WHERE person = ?1
                AND seq < (SELECT max(seq) FROM record WHERE person = ?1)";
            assert!(database.execute(sql, [JOHN]).expect("gone") > 0);
            drop(database);
            server.restart(|_| ());
        }
        server.advance(MINUTE);
        let calls = [(); 2].map(|()| server.call(None, JANES_NUMBER));
        let is_kept =
            |call: &str| server.ask(call, "call-data")["other_basis"].to_string().contains("fraud");
        for call in &calls {
            server.press(call, 0, &json!({"record": true})).expect("a yes");
            assert!(server.is_yes(call, "record") && is_kept(call), "{how}");
        }
        let [named, joined] = &calls;
        let line = format!("/v1/sessions/{named}/parties/0");
        let answer = server.post("switchboard", &line, &json!({"taken_for": JOHN}));
        assert_eq!(answer, refused(409, "ask-again"), "{how}");
        assert_eq!(join(&server, joined, &human(Some(JOHN))), refused(409, "ask-again"), "{how}");
        for when in ["at once", "on file again"] {
            for call in &calls {
                assert!(!server.is_yes(call, "record") && !is_kept(call), "{how}, {when}");
            }
            server.put(JOHN, &contacts);
        }
    }
}

/// The line has his name in the copy, and he is not on file. The lost part took the name off, and then the
/// closed server hears it once more.
#[test]
fn a_name_said_again_to_a_closed_server_is_on_the_line_of_somebody_who_waits() {
    let contacts = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
    let (mut server, hers) = with_john("waits-said-again");
    let other = server.call(None, JANES_NUMBER);
    let older = copy(&mut server);
    erase_john(&server);
    server.put(JOHN, &contacts);
    let good = close_beside(&mut server, &older);
    let name = |server: &Server, call: &str| {
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN}))
    };
    name(&server, &hers).expect("named");
    release_with(&server, &good);
    server.put(JOHN, &contacts);
    name(&server, &other).expect("named");
    server.restart(|files| files.restore(&older));
    let named =
        format!("SELECT count(*) FROM party WHERE session = '{other}' AND person = '{JOHN}'");
    let on_file = format!("SELECT count(*) FROM person WHERE id = '{JOHN}'");
    assert_eq!((number(&server, &named), number(&server, &on_file)), (1, 0));
    let second = copy(&mut server);
    server.put(JOHN, &contacts);
    was_somebody_else(&server, &[&other]);
    assert_eq!(number(&server, &named), 0);

    let good = close_beside(&mut server, &second);
    assert_eq!(name(&server, &other), refused(409, "ask-again"));
    release_with(&server, &good);
    server.put(JOHN, &contacts);
    assert_eq!(number(&server, &named), 1);
    server.advance(MINUTE);
    assert_eq!(withdraw(&server, &other, 0)["reached"], "person");
}

/// The power goes while the acts of this request are written: for each number of them that the stop log
/// can have then, the server starts with these and gets the request again. What it shows has to be the same as
/// without that.
fn cut_off(server: &mut Server, request: impl Fn(&Server), shows: impl Fn(&mut Server) -> Value) {
    let before = copy(server);
    server.stop();
    let (path, folder) = (log(server), server.files.place.join("stop-log"));
    let kept = server.files.place.join("stop-log-before");
    common::copy_files(&folder, &kept);
    server.restart(|_| ());
    let lines = || std::fs::read_to_string(&path).expect("the stop log");
    let count = lines().lines().count();
    request(server);
    let all = lines();
    let expected = shows(server);
    let acts = all.lines().count() - count;
    assert!(acts > 1, "one act cannot be cut");
    for number in 1..=acts {
        let text: String = all.split_inclusive('\n').take(count + number).collect();
        server.restart(|files| {
            files.restore(&before);
            std::fs::remove_dir_all(&folder).expect("removed");
            common::copy_files(&kept, &folder);
            std::fs::write(&path, text).expect("written");
        });
        assert!(is_ready(server), "{number}: {:?}", server.not_ready());
        request(server);
        assert_eq!(shows(server), expected, "{number} of {acts} acts were written");
    }
}

/// A release took John off file, and two lines wait for him.
fn john_waits(name: &str) -> Server {
    let (mut server, hers) = with_john(name);
    let older = copy(&mut server);
    erase_john(&server);
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    let good = close_beside(&mut server, &older);
    let line = |call: &str| format!("/v1/sessions/{call}/parties/0");
    let his = json!({"taken_for": JOHN});
    server.post("switchboard", &line(&hers), &his).expect("named");
    release_with(&server, &good);
    for _ in 0..2 {
        let call = server.call(None, JOHNS_NUMBER);
        let answer = server.post("switchboard", &line(&call), &his);
        assert_eq!(answer, refused(409, "ask-again"));
    }
    server.advance(MINUTE);
    server
}

/// Somebody new has the number of John, who waits. It can have been either of them.
#[test]
fn a_no_from_a_number_is_kept_as_long_as_somebody_else_waits() {
    let server = john_waits("no-of-two");
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "kept");
    let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
    for person in ["per_new", JOHN] {
        server.put(person, &known);
        let sql = format!("SELECT count(*) FROM dispute WHERE person = '{person}'");
        assert_eq!(number(&server, &sql), 1, "{person}");
    }
}

/// A NO came from his number too.
#[test]
fn whoever_is_put_on_file_twice_has_said_all_that_waited() {
    let mut server = john_waits("put-cut-off");
    let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "kept");
    cut_off(
        &mut server,
        |server| server.put(JOHN, &known),
        |server| {
            let count = |sql: &str| number(server, &format!("SELECT count({sql}"));
            json!([
                count("*) FROM party WHERE person = 'per_john'"),
                count(
                    "DISTINCT purpose) FROM record WHERE person = 'per_john' AND session IS NULL"
                ),
                count("*) FROM dispute WHERE person = 'per_john' AND closed IS NULL"),
            ])
        },
    );
}

/// John agreed to everything for all his calls, and then to less with a report that is refused.
#[test]
fn a_refused_yes_for_less_that_comes_twice_ends_all_of_the_one_for_more() {
    let mut server = Server::plain("less-cut-off", RULES);
    server.john_is_known();
    let call = johns(&server);
    say(&server, &call, &json!({"scope": "all"})).expect("filed");
    server.advance(HOUR);
    let call = johns(&server);
    assert!(server.is_yes(&call, "record"));
    let mut less = said(&server.time(), 0, "record", true);
    (less["scope"], less["detail"]) = ("all".into(), "summary".into());
    less.as_object_mut().expect("one").remove("prompt");
    cut_off(
        &mut server,
        |server| assert_eq!(send(server, &call, &less), refused(400, "bad-request")),
        |server| {
            let sql = "SELECT count(*) FROM record WHERE session IS NULL AND ends_for IS NULL";
            json!([number(server, sql), server.why(&call, "record")])
        },
    );
}

/// His call was deleted and he was erased, and only the act of that has his objection. Then a release takes him off file.
#[test]
fn an_objection_of_before_an_erasure_waits_too() {
    let (mut server, hers) = with_john("erased-objection");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&his, &json!({"party": 0, "link": true}));
    let older = copy(&mut server);
    server.post("website", "/v1/objections", &json!({"session": his, "party": 0})).expect("filed");
    let theirs = "SELECT count(*) FROM objection WHERE person = 'per_john'";
    tell(&server, &his, "end");
    let by = json!({"by": "Ann", "reason": "asked"});
    server.post("staff", &format!("/v1/sessions/{his}/delete"), &by).expect("deleted");
    assert_eq!(number(&server, theirs), 1);
    erase_john(&server);
    server.put(JOHN, &json!([]));
    let good = close_beside(&mut server, &older);
    let line = format!("/v1/sessions/{hers}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    release_with(&server, &good);
    assert_eq!(number(&server, theirs), 0);
    server.put(JOHN, &json!([]));
    assert_eq!(number(&server, theirs), 1);
}

/// A call with a line without a name, whose own name is the last one in the order of the names: a
/// finding looks at the calls in that order.
fn call_after(server: &Server, others: &[&str]) -> String {
    let mut call = String::new();
    while others.iter().any(|other| call.as_str() < *other) {
        call = server.call(None, JANES_NUMBER);
    }
    call
}

/// Staff find that John was on the first line of none of these calls.
fn was_somebody_else(server: &Server, calls: &[&str]) {
    let whose = json!({"session": calls[0], "party": 0});
    let dispute = server.post("website", "/v1/disputes", &whose).expect("opened");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let close = json!({"by": "Ann", "reason": "x", "outcome": "other-person", "calls": calls});
    server.post("staff", &path, &close).expect("closed");
}

/// John said no for all calls three times, the second time when another line agreed. That line gets his
/// name and loses it. The second time it can also be a yes for less: then only his erasure is about it.
/// Or he said it twice, first by the clock of the switchboard, and the line agreed 15 seconds later.
#[test]
fn a_no_at_the_time_of_a_yes_stays_when_the_name_goes() {
    for second in ["no", "twice", "less"] {
        let server = server(&format!("same-time-{second}"));
        server.john_is_known();
        let (his, more) = (johns(&server), johns(&server));
        let other = call_after(&server, &[&his, &more]);
        say(&server, &other, &json!({})).expect("filed");
        server.advance(MINUTE);
        let first = ms(&json!(server.time()));
        for round in 0..3 {
            say(&server, &his, &json!({})).expect("filed");
            server.advance(MINUTE);
            if round == 1 {
                let mut yes = said(&server.time(), 0, "record", true);
                if second == "twice" {
                    let mut no = said(&server.time(), 0, "record", false);
                    no["scope"] = "all".into();
                    send(&server, &his, &no).expect("filed");
                    withdraw(&server, &more, 0);
                    server.advance(15 * SECOND);
                    yes["at"] = server.time().into();
                } else if second == "less" {
                    let mut less = yes.clone();
                    (less["scope"], less["detail"]) = ("all".into(), "summary".into());
                    send(&server, &his, &less).expect("filed");
                } else {
                    withdraw(&server, &his, 0);
                }
                send(&server, &other, &yes).expect("filed");
            } else {
                withdraw(&server, &his, 0);
            }
            server.advance(MINUTE);
        }
        let line = format!("/v1/sessions/{other}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        if second == "less" {
            erase_john(&server);
        } else {
            was_somebody_else(&server, &[&his, &more, &other]);
        }
        let path = format!("/v1/sessions/{other}/agreed");
        let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
        // Only what was agreed before all of that.
        let what = format!("{second}: {told}");
        assert!(ms(&told["intervals"][0]["until"]) < first + 2 * MINUTE.unsigned_abs(), "{what}");
        assert_eq!(told["intervals"][1], Value::Null, "{what}");
    }
}

/// John said no for all calls three times, the last two while the clock was an hour behind. A line that
/// had no name then agreed between these two.
#[test]
fn a_no_by_a_wrong_clock_stays_when_the_name_goes() {
    let server = server("wrong-name");
    server.john_is_known();
    let his = [(); 3].map(|()| johns(&server));
    let other = call_after(&server, &[&his[0], &his[1], &his[2]]);
    say(&server, &other, &json!({})).expect("filed");
    let first = ms(&json!(server.time()));
    for (at, call) in his.iter().enumerate() {
        let behind = if at > 0 { HOUR } else { 0 };
        server.advance(MINUTE - behind);
        withdraw(&server, call, 0);
        server.advance(MINUTE + behind);
        if at == 1 {
            say(&server, &other, &json!({})).expect("filed");
            server.advance(MINUTE);
            server.call(None, JANES_NUMBER);
        }
    }
    let line = format!("/v1/sessions/{other}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    was_somebody_else(&server, &[&his[0], &his[1], &his[2], &other]);
    let path = format!("/v1/sessions/{other}/agreed");
    let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
    assert!(ms(&told["intervals"][0]["until"]) < first + 2 * MINUTE.unsigned_abs(), "{told}");
    assert_eq!(told["intervals"][1], Value::Null, "{told}");
    // It counts as said when the next yes comes.
    assert_eq!(say(&server, &other, &json!({})), refused(409, "said-before"));
    server.advance(12 * SECOND);
    say(&server, &other, &json!({})).expect("filed");
}

/// A program sends the same no to a closed server again and again, and John is erased after the release.
/// Then his other line gets what these say, and not each of them.
#[test]
fn many_noes_to_a_closed_server_leave_few_on_each_other_line() {
    let mut server = server("many");
    server.john_is_known();
    let (his, other) = (johns(&server), johns(&server));
    server.advance(MINUTE);
    let older = copy(&mut server);
    let good = close_beside(&mut server, &older);
    for _ in 0..60 {
        withdraw(&server, &his, 0);
        server.advance(SECOND);
    }
    server.advance(MINUTE);
    release_with(&server, &good);
    erase_john(&server);
    let sql = format!(
        "SELECT count(*) FROM record r JOIN event e USING (seq) WHERE r.session = '{other}'
            AND r.purpose = 'record' AND e.body ->> '$.record.by' = 'name-removed'"
    );
    let left = number(&server, &sql);
    assert!((1..=4).contains(&left), "{left}");
    assert!(!server.is_yes(&other, "record"));
}

/// He says no in one call and then in another one, and goes off file. Ten seconds later a yes in the
/// second call is surely later than the no of that one alone. The two can be apart by more than that.
#[test]
fn a_no_of_another_call_holds_on_a_line_as_long_as_before_when_the_name_goes() {
    for (pause, is_late) in [(2, false), (2, true), (11, false), (11, true)] {
        let server = server(&format!("no-elsewhere-{pause}-{is_late}"));
        let (first, second) = (johns(&server), johns(&server));
        server.advance(MINUTE);
        let no = |call: &str| {
            let mut no = said(&server.time(), 0, "record", false);
            no["scope"] = "all".into();
            send(&server, call, &no).expect("filed");
        };
        no(&first);
        server.advance(pause * SECOND);
        no(&second);
        erase_john(&server);
        server.advance(if is_late { 21 } else { 12 - pause } * SECOND);
        let answer = say(&server, &second, &json!({}));
        assert_eq!(answer.is_ok(), is_late, "{pause}: {answer:?}");
        assert_eq!(server.is_yes(&second, "record"), is_late, "{pause}");
    }
}

/// John was erased in a copy that has neither call, or went off file there with two stories. The other copy has the yes, and lacks the no that ended
/// it, which he said in a later call, and the one of this call after that.
#[test]
fn an_erasure_keeps_until_when_it_was_agreed_in_a_call_that_its_copy_lacked() {
    for way in ["erased", "off-file"] {
        let mut server = server(&format!("elsewhere-{way}"));
        let first = copy(&mut server);
        let call = johns(&server);
        server.advance(MINUTE);
        say(&server, &call, &json!({})).expect("filed");
        let with_yes = copy(&mut server);
        let other = johns(&server);
        let no = |call: &str, scope: &str| {
            server.advance(5 * MINUTE);
            let mut no = said(&server.time(), 0, "record", false);
            no["scope"] = scope.into();
            send(&server, call, &no).expect("filed");
        };
        no(&other, "all");
        no(&call, "this");
        let until = |server: &Server| {
            let path = format!("/v1/sessions/{call}/agreed");
            let agreed =
                server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
            assert_eq!(agreed["intervals"].as_array().expect("some").len(), 1, "{agreed}");
            agreed["intervals"][0]["until"].clone()
        };
        let before = until(&server);
        server.restart(|files| files.restore(&first));
        let lacking = copy(&mut server);
        erase_john(&server);
        if way == "off-file" {
            let good = close_beside(&mut server, &lacking);
            assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
            std::fs::write(log(&server), &good).expect("written");
            assert_eq!(release_told(&server).1["off_file"], 1);
        }
        server.restart(|files| files.restore(&with_yes));
        assert_eq!(until(&server), before, "{way}");
    }
}

/// The same with a yes for less for all calls that only the acts about him said. In its own database the
/// yes itself limits what was agreed.
#[test]
fn an_erasure_says_what_was_said_for_less() {
    for way in ["erased", "off-file", "erased-here"] {
        let mut server = server(&format!("less-elsewhere-{way}"));
        let first = copy(&mut server);
        let call = johns(&server);
        server.advance(MINUTE);
        say(&server, &call, &json!({})).expect("filed");
        let with_yes = copy(&mut server);
        server.advance(5 * MINUTE);
        say(&server, &call, &json!({"scope": "all", "detail": "summary"})).expect("filed");
        assert!(!is_open(&server, &call));
        if way != "erased-here" {
            server.restart(|files| files.restore(&first));
        }
        let lacking = copy(&mut server);
        erase_john(&server);
        if way == "off-file" {
            let good = close_beside(&mut server, &lacking);
            assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
            std::fs::write(log(&server), &good).expect("written");
            assert_eq!(release_told(&server).1["off_file"], 1);
        }
        server.restart(|files| files.restore(&with_yes));
        assert!(!is_open(&server, &call), "{way}");
    }
}

/// Somebody else was on John's line, and agreed to a summary there. The copy is from before that.
#[test]
fn a_closing_that_comes_twice_leaves_on_the_line_what_was_said_for_less() {
    let mut server = server("close-cut-off");
    server.john_is_known();
    let call = johns(&server);
    let older = copy(&mut server);
    say(&server, &call, &json!({"detail": "summary"})).expect("filed");
    let whose = json!({"session": call, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &whose).expect("opened");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let close = json!({"by": "Ann", "reason": "asked", "outcome": "other-person", "calls": [call]});
    cut_off(
        &mut server,
        |server| {
            let answer = server.post("staff", &path, &close);
            assert!(answer.is_ok() || answer == refused(409, "closed"), "{answer:?}");
        },
        |server| {
            server.restart(|files| files.restore(&older));
            let sql = "SELECT count(*) > 0 FROM record r JOIN event e USING (seq)
                WHERE r.person IS NULL AND e.body ->> '$.record.by' = 'cut-down'";
            let named = number(server, "SELECT count(*) FROM party WHERE person = 'per_john'");
            assert_eq!((number(server, sql), named), (1, 0));
            Value::Null
        },
    );
}

/// The copy is from before the call. Its stop log has the dispute, the end of it and the deletion.
#[test]
fn a_deleted_call_leaves_no_closed_dispute_in_a_copy_that_lacks_it() {
    let mut server = server("dispute-deleted");
    server.john_is_known();
    let older = copy(&mut server);
    let by = json!({"by": "Ann", "reason": "asked"});
    let dispute = |call: &str| {
        let whose = json!({"session": call, "party": 0, "about": call});
        let opened = server.post("website", "/v1/disputes", &whose).expect("opened");
        opened["dispute"].as_str().expect("a name").to_owned()
    };
    let [deleted, open] = [(); 2].map(|()| server.call(Some(JOHN), JOHNS_NUMBER));
    let close = json!({"by": "Ann", "reason": "asked", "outcome": "same-person"});
    let path = format!("/v1/disputes/{}/close", dispute(&deleted));
    dispute(&open);
    server.post("staff", &path, &close).expect("closed");
    tell(&server, &deleted, "end");
    server.post("staff", &format!("/v1/sessions/{deleted}/delete"), &by).expect("deleted");
    let count = |server: &Server, which: &str| {
        number(server, &format!("SELECT count(*) FROM dispute WHERE closed IS {which}"))
    };
    assert_eq!((count(&server, "NULL"), count(&server, "NOT NULL")), (1, 0));
    server.restart(|files| files.restore(&older));
    assert!(is_ready(&server));
    assert_eq!((count(&server, "NULL"), count(&server, "NOT NULL")), (1, 0));
}

/// John and Jane have one number. A release takes John off file, and what comes from the number then
/// can be his. When he is on file again he has said it.
#[test]
fn what_a_shared_number_said_while_somebody_waits_is_theirs_too() {
    for word in ["NO", "STOP"] {
        let (mut server, _) = with_john(&format!("shared-number-{word}"));
        let shared = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
        server.put(JANE, &shared);
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let older = copy(&mut server);
        erase_john(&server);
        server.put(JOHN, &shared);
        let good = close_beside(&mut server, &older);
        withdraw(&server, &his, 0);
        std::fs::write(log(&server), &good).expect("written");
        let (_, stories) = release_told(&server);
        assert_eq!(stories["off_file"], 1, "{stories}");
        server.advance(MINUTE);
        server.reply(JOHNS_NUMBER, word);
        for hold in server.get("staff", "/v1/holds")["holds"].as_array().expect("a list") {
            if hold["reason"] == "two-stories" {
                let session = hold["session"].as_str().expect("a name");
                let body = json!({"by": "x", "reason": "two-stories"});
                let path = format!("/v1/sessions/{session}/hold/end");
                server.post("staff", &path, &body).expect("over");
            }
        }
        // Without her the STOP would have nobody. After a NO there is a dispute about her.
        if word == "STOP" {
            let path = format!("/v1/people/{JANE}");
            server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
        }
        server.advance(MINUTE);
        server.put(JOHN, &shared);
        if word == "STOP" {
            let sql = "SELECT count(*) FROM contact WHERE NOT stopped";
            assert_eq!(number(&server, sql), 0);
            continue;
        }
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.advance(MINUTE);
        // It is about all that he said, so a new yes waits until staff have looked.
        let _ = server.press(&call, 0, &json!({"record": true}));
        assert!(server.why(&call, "record").contains(&"disputed".to_owned()));
    }
}

/// It has a reason of its own, and it is there beside another hold.
#[test]
fn the_hold_of_a_release_ends_only_by_its_name() {
    let (mut server, call) = with_john("hold-of-a-release");
    let hold = format!("/v1/sessions/{call}/hold");
    server.post("staff", &hold, &json!({"by": "x", "reason": "billing"})).expect("on hold");
    server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
    let older = copy(&mut server);
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JANE})).expect("named");
    let good = close_beside(&mut server, &older);
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    std::fs::write(log(&server), good).expect("written");
    let (_, stories) = release_told(&server);
    assert_eq!(stories, json!({"calls": 1, "off_file": 0, "held": 0, "asked_again": 2}));
    let reasons = |server: &Server| {
        let holds = server.get("staff", "/v1/holds")["holds"].clone();
        let mut all: Vec<_> =
            holds.as_array().expect("a list").iter().map(|one| one["reason"].clone()).collect();
        all.sort_by_key(ToString::to_string);
        json!(all)
    };
    assert_eq!(reasons(&server), json!(["billing", "two-stories"]));
    let end = format!("{hold}/end");
    let left = server.post("staff", &end, &json!({"by": "x"})).expect("ended");
    assert_eq!((left["held"].clone(), reasons(&server)), (json!(false), json!(["two-stories"])));
    assert_eq!(server.ask(&call, "record")["held"], true);
    server.post("staff", &end, &json!({"by": "x", "reason": "two-stories"})).expect("ended");
    server.restart(|_| ());
    assert_eq!(reasons(&server), json!([]));
    assert_eq!(server.ask(&call, "record")["allow"], false);
    assert_eq!(number(&server, "SELECT count(*) FROM session WHERE doubt"), 1);
}

/// A deletion that waits for the end of the call takes nothing away before staff have looked. One that
/// was done leaves nothing to look at.
#[test]
fn a_call_with_two_stories_is_on_hold_as_long_as_it_has_data() {
    for is_over in [false, true] {
        let (mut server, call) = with_john(&format!("hold-with-data-{is_over}"));
        server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
        let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
        let day = server.time()[..10].to_owned();
        let older = copy(&mut server);
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JANE})).expect("named");
        if is_over {
            let end = format!("/v1/sessions/{call}/end");
            server.post("switchboard", &end, &json!({})).expect("over");
        }
        let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
        let done = server.post("website", "/v1/withdrawals", &body).expect("done");
        assert_eq!(done["own_data"]["state"] == "removed", is_over, "{done}");
        if is_over {
            // The deletion leaves no name in the stop log, so the story is that of John himself.
            erase_john(&server);
        }
        let good = close_beside(&mut server, &older);
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        std::fs::write(log(&server), good).expect("written");
        assert_eq!(release_told(&server).1["calls"], 1, "{is_over}");
        let holds = server.get("staff", "/v1/holds")["holds"].clone();
        let reasons: Vec<_> =
            holds.as_array().expect("a list").iter().map(|one| &one["reason"]).collect();
        let left: &[&str] = if is_over { &[] } else { &["two-stories"] };
        assert_eq!(reasons, left);
        let is_there = "SELECT count(*) FROM session WHERE NOT removed";
        assert_eq!(number(&server, is_there), u64::from(!is_over));
    }
}

/// Both sides have the same acts then, and who joined is not told twice.
#[test]
fn the_same_stop_log_after_a_release_is_no_other_story() {
    let (mut server, call) = with_john("same-log-again");
    let older = copy(&mut server);
    join(&server, &call, &human(None)).expect("there");
    let good = close_beside(&mut server, &older);
    withdraw(&server, &call, 0);
    std::fs::write(log(&server), &good).expect("written");
    assert_eq!(release_told(&server).1, Value::Null);
    server.restart(|files| {
        std::fs::write(files.place.join("stop-log/stops.log"), &good).expect("written");
    });
    if !is_ready(&server) {
        let again = json!({"by": "x", "reason": "x", "database": "restored"});
        assert_eq!(server.open(&again).expect("open").1, Value::Null);
    }
}

/// What staff did is part of what they need to look at such a call.
#[test]
fn what_staff_did_stays_as_long_as_a_call_has_two_stories() {
    let rules = format!("{RULES}[keep]\nrecord_days = 30\n");
    let mut server = Server::plain("two-stories-kept", &rules);
    for (person, number) in [(JANE, JANES_NUMBER), (JOHN, JOHNS_NUMBER)] {
        server.put(person, &json!([{"kind": "personal-mobile", "value": number}]));
    }
    let call = server.call(None, JANES_NUMBER);
    let hold = format!("/v1/sessions/{call}/hold");
    server.post("staff", &hold, &json!({"by": "x", "reason": "billing"})).expect("on hold");
    server.post("staff", &format!("{hold}/end"), &json!({"by": "x"})).expect("ended");
    let older = copy(&mut server);
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JANE})).expect("named");
    let good = close_beside(&mut server, &older);
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    std::fs::write(log(&server), good).expect("written");
    release_told(&server);
    let acts = format!("SELECT count(*) FROM staff_act WHERE session = '{call}'");
    let later = |server: &mut Server| {
        server.advance(400 * DAY);
        server.confirm_time();
        server.restart(|_| ());
        number(server, &acts)
    };
    let before = number(&server, &acts);
    assert!(before > 0);
    assert_eq!(later(&mut server), before);
    let end = json!({"by": "x", "reason": "two-stories"});
    server.post("staff", &format!("{hold}/end"), &end).expect("ended");
    assert_eq!(later(&mut server), 0);
}

/// John and Jane are both said to be on the line. She wanted the data deleted, which waits for the
/// hold. The copy from before the call is in use for more than a year, and then one that has the call.
#[test]
fn the_stop_log_keeps_what_was_said_in_a_call_with_two_stories() {
    let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
    let mut server = Server::plain("stories-for-years", &rules);
    for (person, number) in [(JANE, JANES_NUMBER), (JOHN, JOHNS_NUMBER)] {
        server.put(person, &json!([{"kind": "personal-mobile", "value": number}]));
    }
    let before = copy(&mut server);
    let call = server.call(None, JANES_NUMBER);
    let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
    let day = server.time()[..10].to_owned();
    let later = copy(&mut server);
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JANE})).expect("named");
    let good = close_beside(&mut server, &later);
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    std::fs::write(log(&server), good).expect("written");
    release_told(&server);
    let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(done["own_data"]["why"], "two-stories");
    // An act without a time is as old as the next one that has a time.
    withdraw(&server, &server.call(None, JANES_NUMBER), 0);
    for (copy, days) in [(&before, 400), (&later, 8)] {
        server.advance(days * DAY);
        server.restart(|files| files.restore(copy));
        server.confirm_time();
        server.advance(HOUR);
        server.restart(|_| ());
    }
    let waits = "SELECT count(*) FROM session WHERE deleted AND stories IS NOT NULL";
    assert_eq!(number(&server, waits), 1);
}

/// The lost part erased John and deleted the call, and the closed server heard that he was on it. An
/// older copy that comes much later has the call again, and nothing holds it there.
#[test]
fn a_release_holds_no_call_whose_data_is_gone() {
    let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
    let mut server = Server::plain("no-hold-without-data", &rules);
    for (person, number) in [(JANE, JANES_NUMBER), (JOHN, JOHNS_NUMBER)] {
        server.put(person, &json!([{"kind": "personal-mobile", "value": number}]));
    }
    let call = server.call(None, JANES_NUMBER);
    let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
    let day = server.time()[..10].to_owned();
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let older = copy(&mut server);
    erase_john(&server);
    let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(done["own_data"]["state"], "removed");
    let good = close_beside(&mut server, &older);
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    std::fs::write(log(&server), good).expect("written");
    let (_, stories) = release_told(&server);
    assert_eq!(stories["calls"], 1);
    let is_there = "SELECT count(*) FROM session WHERE NOT removed";
    assert_eq!(number(&server, is_there), 0);
    let last = number(&server, "SELECT max(number) FROM stop");
    let texts = format!("SELECT count(act) FROM stop WHERE number <= {last}");
    let before = number(&server, &texts);
    // An act without a time is as old as the next one that has a time.
    withdraw(&server, &server.call(None, JANES_NUMBER), 0);
    server.advance(400 * DAY);
    server.confirm_time();
    server.restart(|_| ());
    // Nobody could end a hold of this call, so it does not keep what was said about people.
    assert!(number(&server, &texts) < before);
    server.restart(|files| files.restore(&older));
    server.confirm_time();
    server.advance(HOUR);
    server.restart(|_| ());
    let held = "SELECT count(*) FROM session WHERE stories IS NOT NULL";
    assert_eq!((number(&server, held), number(&server, is_there)), (0, 0));
}

/// What he took back reaches the line only through his name, and is in the stop log alone.
#[test]
fn a_closed_server_erases_and_changes_nobody() {
    let mut server = server("erased-while-closed");
    let call = server.call(Some(JOHN), JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let other = server.call(Some(JOHN), JOHNS_NUMBER);
    let older = copy(&mut server);
    withdraw(&server, &other, 0);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    let good = close_beside(&mut server, &older);
    let john = format!("/v1/people/{JOHN}");
    let erase = |server: &Server| server.send("customers", "DELETE", &john, &Value::Null);
    let first = erase(&server);
    let contacts = json!({"contacts": []});
    let changed = server.send("customers", "PUT", &john, &contacts);
    let calls = number(&server, "SELECT count(*) FROM session");
    let begun = server.post("switchboard", "/v1/sessions", &json!({"parties": [human(None)]}));
    assert_eq!(begun, refused(503, "not-ready"), "no call can begin");
    assert_eq!(number(&server, "SELECT count(*) FROM session"), calls);
    release_with(&server, &good);
    assert!(!server.is_yes(&call, "record"));
    assert_eq!((first, changed), (refused(503, "not-ready"), refused(503, "not-ready")));
    server.send("customers", "PUT", &john, &contacts).expect("changed");
    erase(&server).expect("erased");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

/// The file has a withdrawal in the call from before that.
#[test]
fn a_closed_server_deletes_a_call_after_the_release() {
    let mut server = server("deleted-while-closed");
    let call = server.call(None, JANES_NUMBER);
    let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let older = copy(&mut server);
    let mut body = json!({"reference": yes["reference"], "call_date": &server.time()[..10]});
    server.post("website", "/v1/withdrawals", &body).expect("done");
    let good = close_beside(&mut server, &older);
    body["delete"] = true.into();
    let records = format!("SELECT count(*) FROM record WHERE session = '{call}'");
    let before = number(&server, &records);
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert!(before > 0 && number(&server, &records) >= before, "nothing is removed yet");
    release_with(&server, &good);
    for _ in 0..2 {
        assert_eq!(number(&server, &records), 0);
        assert_eq!(server.why(&call, "record"), ["deleted"]);
        server.restart(|_| ());
        assert!(is_ready(&server));
    }
    assert_eq!(done["own_data"], json!({"state": "later", "why": "closed"}));
}

/// In the copy the call has its data again, and the closed server hears that it was not him.
#[test]
fn a_deletion_stays_done_whatever_a_closed_server_heard_since() {
    for is_about_all in [true, false] {
        let mut server = server(&format!("deleted-before-{is_about_all}"));
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
        let older = copy(&mut server);
        let day = &server.time()[..10];
        let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
        let done = server.post("website", "/v1/withdrawals", &body).expect("done");
        assert_eq!(done["own_data"]["state"], "removed");
        let good = close_beside(&mut server, &older);
        if is_about_all {
            let body = json!({"session": call, "party": 0});
            server.post("website", "/v1/disputes", &body).expect("a dispute");
        } else {
            dispute(&server, &call, 0);
        }
        let records = format!("SELECT count(*) FROM record WHERE session = '{call}'");
        assert!(number(&server, &records) > 0);
        release_with(&server, &good);
        for _ in 0..2 {
            assert_eq!(number(&server, &records), 0);
            assert_eq!(server.why(&call, "record"), ["deleted"]);
            server.restart(|_| ());
            assert!(is_ready(&server));
        }
    }

    // A hold of the staff keeps it, whatever its reason, and it goes when that ends.
    let mut kept = Vec::new();
    for reason in ["legal-hold", "billing", "dispute"] {
        let mut server = server(&format!("deleted-and-held-{reason}"));
        let call = server.call(None, JANES_NUMBER);
        let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
        let older = copy(&mut server);
        let day = &server.time()[..10];
        let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
        server.post("website", "/v1/withdrawals", &body).expect("done");
        let good = close_beside(&mut server, &older);
        let path = format!("/v1/sessions/{call}/hold");
        let body = json!({"by": "A. Clerk", "reason": reason});
        server.post("staff", &path, &body).expect("on hold");
        release_with(&server, &good);
        let records = format!("SELECT count(*) FROM record WHERE session = '{call}'");
        assert_eq!(server.why(&call, "record"), ["deleted"], "{reason}");
        if number(&server, &records) > 0 {
            kept.push(reason);
            server.post("staff", &format!("{path}/end"), &json!({"by": "A. Clerk"})).expect("over");
            // What had to wait goes at the next look, and a start has one.
            server.restart(|_| ());
            assert_eq!(number(&server, &records), 0, "{reason}");
        }
    }
    assert_eq!(kept, ["legal-hold", "billing", "dispute"]);
}

/// It was said five minutes before it came.
#[test]
fn a_late_no_has_its_time_after_a_restore_too() {
    let mut server = server("late-no-restored");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let older = copy(&mut server);
    server.advance(5 * MINUTE);
    let at = server.time();
    server.advance(5 * MINUTE);
    send(&server, &call, &said(&at, 0, "record", false)).expect("filed");
    let path = format!("/v1/sessions/{call}/agreed");
    let agreed = |server: &Server| {
        server.post("recorder", &path, &json!({"purpose": "record"})).expect("told")["intervals"]
            .clone()
    };
    let before = agreed(&server);
    assert_eq!(before.as_array().map(Vec::len), Some(1), "{before}");
    server.restart(|files| files.restore(&older));
    assert_eq!(agreed(&server), before);
}

/// The lost part erased him, and the closed server has a no of his since.
#[test]
fn a_release_leaves_no_text_of_whoever_goes_off_file() {
    let (mut server, _) = with_john("no-text-left");
    let named = "SELECT count(act) FROM stop WHERE number = 2";
    assert_eq!(number(&server, named), 1, "his contact");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let older = copy(&mut server);
    erase_john(&server);
    let good = close_beside(&mut server, &older);
    withdraw(&server, &his, 0);
    std::fs::write(log(&server), &good).expect("written");
    let (_, stories) = release_told(&server);
    assert_eq!(stories["off_file"], 1, "{stories}");
    assert_eq!(number(&server, named), 0);
}

/// The stop log has the end of an earlier one, and the copy can be from before that end.
#[test]
fn a_hold_of_a_closed_server_stays_after_the_release() {
    for is_in_copy in [false, true] {
        let mut server = server(if is_in_copy { "held-in-copy" } else { "held-while-closed" });
        let call = server.call(None, JANES_NUMBER);
        let path = format!("/v1/sessions/{call}/hold");
        let body = json!({"by": "A. Clerk", "reason": "legal-hold"});
        let hold = |server: &Server| server.post("staff", &path, &body).expect("on hold");
        if is_in_copy {
            hold(&server);
        }
        let older = copy(&mut server);
        if !is_in_copy {
            hold(&server);
        }
        server.post("staff", &format!("{path}/end"), &json!({"by": "A. Clerk"})).expect("over");
        let good = close_beside(&mut server, &older);
        let again = server.post("staff", &path, &body);
        release_with(&server, &good);
        let count = "SELECT count(*) FROM session WHERE hold IS NOT NULL";
        assert_eq!(number(&server, count), 1, "{is_in_copy}: {again:?}");
        server.restart(|files| files.restore(&older));
        assert_eq!(number(&server, count), 1);
        assert_eq!(server.post("staff", &path, &body), refused(409, "held"));
    }
}

/// In the lost part somebody else joined as this line, and left.
#[test]
fn whoever_joins_on_a_closed_server_is_there_after_the_release() {
    let mut server = server("joined-while-closed");
    let call = server.call_of(&json!([human(None)]));
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let older = copy(&mut server);
    join(&server, &call, &human(None)).expect("joined");
    let left = format!("/v1/sessions/{call}/parties/1/left");
    server.post("switchboard", &left, &json!({})).expect("left");
    let good = close_beside(&mut server, &older);
    join(&server, &call, &human(None)).expect("joined");
    release_with(&server, &good);
    assert!(!server.is_yes(&call, "record"));
    // It is one line for two persons, so nobody can leave it and let the others go on.
    let left = format!("/v1/sessions/{call}/parties/1/left");
    let _ = server.post("switchboard", &left, &json!({}));
    server.advance(MINUTE);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    assert!(!server.is_yes(&call, "record"));
}

/// In the lost part the number was put on file, anew under another name or for the first time.
#[test]
fn a_stop_to_a_closed_server_holds_for_the_number() {
    for is_known in [true, false] {
        let name = if is_known { "stopped-while-closed" } else { "stopped-unknown" };
        let mut server = if is_known { server(name) } else { Server::plain(name, RULES) };
        let older = copy(&mut server);
        if is_known {
            server.put(JOHN, &json!([]));
        }
        server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        let good = close_beside(&mut server, &older);
        assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        release_with(&server, &good);
        let sql = "SELECT count(*) FROM contact WHERE ended IS NULL AND stopped = ";
        let count = |server: &Server, stopped: u8| number(server, &format!("{sql}{stopped}"));
        assert_eq!((count(&server, 0), count(&server, 1)), (0, 1), "{is_known}");
        // What had the code of the number is blank, and that is listed.
        assert!(number(&server, "SELECT count(*) FROM stop WHERE act IS NULL") > 0);
        server.restart(|files| files.restore(&older));
        assert!(is_ready(&server));
        assert_eq!((count(&server, 0), count(&server, 1)), (0, 1), "{is_known}");
    }
}

/// In the lost part he got another number, so after the release nobody has the first one.
#[test]
fn a_stop_to_a_closed_server_waits_for_whoever_has_the_number_next() {
    for person in [JOHN, JANE] {
        let mut server = server(&format!("next-with-the-number-{person}"));
        let older = copy(&mut server);
        server.put(JOHN, &json!([{"kind": "personal-mobile", "value": "+12025550177"}]));
        let good = close_beside(&mut server, &older);
        assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        release_with(&server, &good);
        let sql = "SELECT count(*) FROM contact WHERE ended IS NULL AND stopped";
        assert_eq!(number(&server, sql), 0);
        // He had it once, so it holds for the number.
        assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        assert_eq!(server.reply("+12025550199", "STOP"), "not-on-file");
        server.put(person, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        assert_eq!(number(&server, sql), 1);
        server.restart(|_| ());
        // And for the next one too.
        let next = json!([{"kind": "personal-mobile", "value": "+12025550178"}]);
        server.put(person, &next);
        server.put("per_next", &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        assert_eq!(number(&server, sql), 1);
    }
}

/// Whether this person can get a message: a question in this call, or that a contact was taken away.
fn gets_a_message(server: &Server, person: &str, call: &str) -> bool {
    let asked = server.confirm(call, &share()).is_ok();
    let before = server.count_messages();
    server.put(person, &json!([]));
    asked || server.count_messages() > before
}

/// In the lost part his number was taken out and put in again. The STOP came after that, to a copy
/// that has only the first one.
#[test]
fn a_stop_to_a_closed_server_reaches_a_number_that_was_put_in_again() {
    let mut server = server("put-in-again");
    let older = copy(&mut server);
    server.put(JOHN, &json!([]));
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    server.advance(30 * DAY);
    let good = close_beside(&mut server, &older);
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    release_with(&server, &good);
    let stopped = "SELECT count(*) FROM contact WHERE ended IS NULL AND stopped";
    assert_eq!(number(&server, stopped), 1);
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    assert!(!gets_a_message(&server, JOHN, &call));
}

/// It holds under this id, also at a number that he did not have before, and after a second release
/// of a copy from before the STOP.
#[test]
fn whoever_sent_stop_and_went_off_file_gets_no_message_at_any_number() {
    for is_twice in [false, true] {
        let (mut server, hers) = with_john(&format!("stop-at-any-number-{is_twice}"));
        let line = format!("/v1/sessions/{hers}/parties/0");
        let oldest = copy(&mut server);
        assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        let older = copy(&mut server);
        erase_john(&server);
        server.put(JOHN, &json!([]));
        let copies = [older, oldest];
        for one in &copies[..=usize::from(is_twice)] {
            let good = close_beside(&mut server, one);
            server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
            std::fs::write(log(&server), &good).expect("written");
            let (_, stories) = release_told(&server);
            assert_eq!(stories["off_file"], 1, "{is_twice}: {stories}");
        }
        let numbers = json!([
            {"kind": "personal-mobile", "value": JOHNS_NUMBER},
            {"kind": "personal-mobile", "value": "+12025550177"},
        ]);
        server.put(JOHN, &numbers);
        let stopped = "SELECT count(*) FROM contact WHERE ended IS NULL AND stopped";
        assert_eq!(number(&server, stopped), 2, "{is_twice}");
        server.advance(30 * DAY);
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        assert!(!gets_a_message(&server, JOHN, &call), "{is_twice}");
    }
}

/// He stays on file, and his STOP is in the copy or in the lost part.
#[test]
fn a_stop_stays_when_a_release_takes_somebody_else_off_file() {
    for is_lost in [false, true] {
        let mut server = server(&format!("somebody-else-{is_lost}"));
        let hers = json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]);
        server.put(JANE, &hers);
        server.put("per_bob", &json!([{"kind": "personal-mobile", "value": "+12025550177"}]));
        server.advance(30 * DAY);
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let bobs = server.call(Some("per_bob"), "+12025550177");
        let line = server.call(None, JANES_NUMBER);
        server.confirm(&call, &share()).expect("asked");
        let stop = |server: &Server| assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        if !is_lost {
            stop(&server);
        }
        let older = copy(&mut server);
        if is_lost {
            stop(&server);
        }
        let jane = format!("/v1/people/{JANE}");
        server.send("customers", "DELETE", &jane, &Value::Null).expect("erased");
        server.put(JANE, &hers);
        let good = close_beside(&mut server, &older);
        let line = format!("/v1/sessions/{line}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JANE})).expect("named");
        std::fs::write(log(&server), &good).expect("written");
        let (_, stories) = release_told(&server);
        assert_eq!(stories["off_file"], 1, "{is_lost}: {stories}");
        let stopped = "SELECT count(*) FROM contact WHERE ended IS NULL AND stopped";
        assert_eq!(number(&server, stopped), 1, "{is_lost}");
        assert!(!gets_a_message(&server, JOHN, &call), "{is_lost}");
        // It is the STOP that does it, and not the release.
        assert!(gets_a_message(&server, "per_bob", &bobs), "{is_lost}");
    }
}

/// The question went out before the STOP, and its code comes after it.
#[test]
fn a_code_from_a_number_that_has_stopped_confirms_nothing() {
    for has_stopped in [false, true] {
        let server = server(&format!("code-after-stop-{has_stopped}"));
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let code = server.confirm(&call, &share()).expect("a code");
        let text = format!("{} {code}", server.word());
        if has_stopped {
            assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
        }
        let result = if has_stopped { "not-confirmed" } else { "confirmed" };
        assert_eq!(server.reply(JOHNS_NUMBER, &text), result);
    }
}

/// The copy has Jane on the line, and staff had put John there since. Who is it that says "that was not
/// me" to the closed server? Sent once more with the call it is about, it is open for both of them.
#[test]
fn a_dispute_about_a_call_reaches_both_names_that_its_line_had() {
    let mut server = server("dispute-two-names");
    server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let hers = server.call(Some(JANE), JANES_NUMBER);
    let call = server.call(Some(JANE), JANES_NUMBER);
    let nobody = server.call(None, JOHNS_NUMBER);
    let older = copy(&mut server);
    let wrong = dispute(&server, &call, 0);
    let other = json!({"outcome": "other-person", "calls": [call]});
    close(&server, &wrong, &other).expect("closed");
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    let good = close_beside(&mut server, &older);
    let as_always = json!({"session": call, "party": 0});
    server.post("website", "/v1/disputes", &as_always).expect("a dispute");
    dispute(&server, &call, 0);
    // A line without a name has only the one for this line of this call.
    let about = json!({"session": nobody, "party": 0, "about": nobody});
    assert_eq!(server.post("website", "/v1/disputes", &about), refused(503, "not-ready"));
    let as_always = json!({"session": nobody, "party": 0});
    server.post("website", "/v1/disputes", &as_always).expect("a dispute");
    std::fs::write(log(&server), &good).expect("written");
    let (_, stories) = release_told(&server);
    assert_eq!(stories["asked_again"], 2, "{stories}");
    assert_eq!([&his, &hers].map(|call| server.why(call, "record")), [["disputed"], ["disputed"]]);
    assert!(!server.is_yes(&call, "record"));
}

/// The copy is older than a year and the days of a call. A NO waits as long from the release on, and a
/// STOP has no end.
#[test]
fn what_a_number_said_to_a_very_old_copy_waits_for_whoever_has_it_next() {
    let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
    for (word, days, is_kept) in
        [("STOP", 0, true), ("NO", 0, true), ("STOP", 380, true), ("NO", 380, false)]
    {
        let mut server = Server::plain(&format!("number-of-a-very-old-copy-{word}-{days}"), &rules);
        server.john_is_known();
        server.confirm_time();
        let older = copy(&mut server);
        server.put(JOHN, &json!([{"kind": "personal-mobile", "value": "+12025550177"}]));
        server.advance_and_confirm(400 * DAY);
        let good = close_beside(&mut server, &older);
        server.reply(JOHNS_NUMBER, word);
        release_with(&server, &good);
        // What a release brought is as old as the next act that is filed here.
        withdraw(&server, &server.call(None, JANES_NUMBER), 0);
        if days > 0 {
            server.advance_and_confirm(days * DAY);
        }
        withdraw(&server, &server.call(None, JANES_NUMBER), 0);
        server.restart(|_| ());
        server.put(JANE, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        let sql = if word == "STOP" {
            "SELECT count(*) FROM contact WHERE ended IS NULL AND stopped".to_owned()
        } else {
            format!("SELECT count(*) FROM dispute WHERE person = '{JANE}' AND closed IS NULL")
        };
        assert_eq!(number(&server, &sql), u64::from(is_kept), "{word} {days}");
    }
}

/// John had this number once, and Jane has it now. In the lost part he is erased, or nothing is.
#[test]
fn a_no_to_a_closed_server_is_not_for_whoever_had_the_number_before() {
    for (is_erased, word) in [(true, "NO"), (false, "NO"), (true, "STOP")] {
        let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
        let name = format!("had-the-number-{is_erased}-{word}");
        let mut server = Server::plain(&name, &rules);
        server.john_is_known();
        server.confirm_time();
        server.put(JOHN, &json!([{"kind": "personal-mobile", "value": "+12025550177"}]));
        server.put(JANE, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        // The database has the old contact no longer, and the stop log has it.
        server.advance_and_confirm(20 * DAY);
        let older = copy(&mut server);
        assert_eq!(number(&server, "SELECT count(*) FROM contact"), 2);
        if is_erased {
            let path = format!("/v1/people/{JOHN}");
            server.send("customers", "DELETE", &path, &json!({})).expect("erased");
        }
        let good = close_beside(&mut server, &older);
        server.reply(JOHNS_NUMBER, word);
        release_with(&server, &good);
        if word == "STOP" {
            // One act, for the contact of Jane.
            let sql = "SELECT count(*) FROM event WHERE body ->> '$.event' = 'contact-stopped'";
            assert_eq!(number(&server, sql), 1);
            continue;
        }
        let disputes = |person: &str| {
            let sql = format!("SELECT count(*) FROM dispute WHERE person = '{person}'");
            number(&server, &sql)
        };
        assert_eq!((disputes(JOHN), disputes(JANE) > 0), (0, true), "{is_erased}");
    }
}

/// Only the lost part has the question, or the contact too, or the end of a dispute that the copy
/// has open.
#[test]
fn a_no_to_a_closed_server_holds_for_the_number() {
    for form in ["no-contact", "no-question", "no-end"] {
        let is_known = form != "no-contact";
        let mut server = if is_known { server(form) } else { Server::plain(form, RULES) };
        let mut opened = None;
        if form == "no-end" {
            let first = server.call(Some(JOHN), JOHNS_NUMBER);
            let body = json!({"session": first, "party": 0});
            opened = Some(server.post("website", "/v1/disputes", &body).expect("a dispute"));
        }
        let older = copy(&mut server);
        if !is_known {
            server.john_is_known();
        }
        if let Some(opened) = opened {
            let same = json!({"outcome": "same-person"});
            close(&server, &opened["dispute"], &same).expect("closed");
        }
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.confirm(&call, &json!({"party": 0, "link": true})).expect("asked");
        let good = close_beside(&mut server, &older);
        let result = server.reply(JOHNS_NUMBER, "NO");
        release_with(&server, &good);
        let sql = format!(
            "SELECT count(*) FROM dispute WHERE person = '{JOHN}' AND session IS NULL
                AND closed IS NULL"
        );
        for _ in 0..2 {
            assert_eq!(number(&server, &sql), 1, "{form}: {result}");
            server.restart(|_| ());
            assert!(is_ready(&server));
        }
        assert_eq!(result, "disputed", "{form}");
        server.restart(|files| files.restore(&older));
        assert_eq!(number(&server, &sql), 1, "{form}");
    }
}

/// For more than a week nothing happened, so a yes has to wait for staff, and a no is taken.
#[test]
fn a_yes_from_before_a_no_that_did_not_wait_for_the_clock_is_not_filed() {
    for way in ["line", "answer"] {
        let rules = format!("{RULES}[keep]\nrecord_days = 400\n");
        let server = Server::plain(&format!("no-clock-{way}"), &rules);
        let call = server.call(None, JANES_NUMBER);
        server.advance(8 * DAY);
        let first = server.time();
        let yes = said(&first, 0, "record", true);
        assert_eq!(send(&server, &call, &yes).expect_err("not ready").0, 503);
        server.advance(3 * SECOND);
        if way == "line" {
            withdraw(&server, &call, 0);
        } else {
            let no = json!({"party": 0, "answers": {"record": false}, "by": "key-press"});
            send(&server, &call, &no).expect("filed");
        }
        server.advance(3 * SECOND);
        server.confirm_time();
        assert_eq!(send(&server, &call, &yes), refused(409, "said-before"), "{way}");
        assert!(!server.is_yes(&call, "record"));
        server.advance(12 * SECOND);
        send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
        assert!(server.is_yes(&call, "record"));
    }
}

/// Who is on a line can be another person in the lost part, and nobody can tell before the release.
#[test]
fn a_closed_server_takes_nothing_that_helps_a_yes() {
    let mut server = server("closed-helps-no-yes");
    let staff = json!({"staff": true, "contacts": []});
    server.send("customers", "PUT", "/v1/people/agent", &staff).expect("a member of staff");
    let line = json!({"kind": "human", "number": JANES_NUMBER});
    let call = server.call_of(&json!([line, line, {"kind": "unknown"}]));
    let hold = format!("/v1/sessions/{call}/hold");
    server.post("staff", &hold, &json!({"by": "x", "reason": "billing"})).expect("on hold");
    let other = server.call(None, JANES_NUMBER);
    let older = copy(&mut server);
    withdraw(&server, &other, 0);
    let good = close_beside(&mut server, &older);

    let party = |place: usize| format!("/v1/sessions/{call}/parties/{place}");
    let login = json!({"taken_for": "agent", "staff_login": true});
    server.post("switchboard", &party(0), &login).expect("a name");
    let late = json!({"kind": "human", "taken_for": "agent", "staff_login": true});
    join(&server, &call, &late).expect("somebody more");
    let kind = json!({"kind": "machine"});
    assert_eq!(server.post("switchboard", &party(2), &kind), refused(503, "not-ready"));
    let end = server.post("staff", &format!("{hold}/end"), &json!({"by": "x"}));
    assert_eq!(end, refused(503, "not-ready"));

    release_with(&server, &good);
    let linked = "SELECT count(*) FROM party WHERE link LIKE '%staff-login%'";
    assert_eq!(number(&server, linked), 0);
    assert_eq!(number(&server, "SELECT count(*) FROM party WHERE kind = 'unknown'"), 1);
    assert_eq!(number(&server, "SELECT count(*) FROM session WHERE hold IS NOT NULL"), 1);
}

/// A no is taken with whatever time the clock has. A yes that was said before it is held up, and comes
/// when the clock is right. The clock was ahead, it was behind, or earlier than the last entry.
#[test]
fn a_no_by_a_wrong_clock_counts_from_when_the_clock_is_right() {
    // Not so far ahead that the clock waits, too far ahead, and behind.
    let clocks = [(3 * HOUR, MINUTE), (8 * DAY, MINUTE), (8 * DAY, 9 * DAY), (-HOUR, MINUTE)];
    for (at, (wrong, right)) in clocks.into_iter().enumerate() {
        for way in ["line", "answer", "reply"] {
            let rules = format!("{RULES}[keep]\nrecord_days = 400\n");
            let mut server = Server::plain(&format!("wrong-clock-{at}-{way}"), &rules);
            // A NO to a message is one to what it asked for.
            let is_reply = way == "reply";
            // The witness knows of a wrong clock only if staff have confirmed it.
            let is_seen = !is_reply && wrong != 3 * HOUR;
            let yes = |server: &Server| {
                let mut yes =
                    said(&server.time(), 0, if is_reply { "share" } else { "record" }, true);
                if is_reply {
                    yes["recipient"] = "acme".into();
                }
                yes
            };
            let call = if is_reply {
                server.john_is_known();
                server.confirm_time();
                let call = server.call(Some(JOHN), JOHNS_NUMBER);
                server.confirm(&call, &share()).expect("asked");
                call
            } else {
                server.call(None, JANES_NUMBER)
            };
            server.advance(right);
            let held_up = yes(&server);
            server.advance(wrong - right);
            if way == "line" {
                withdraw(&server, &call, 0);
            } else if is_reply {
                assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
            } else {
                let no = json!({"party": 0, "answers": {"record": false}, "by": "key-press"});
                send(&server, &call, &no).expect("filed");
            }
            let older = copy(&mut server);
            server.advance(right - wrong + 3 * SECOND);
            if !is_ready(&server) {
                server.confirm_time();
            }
            let too_early = refused(409, "said-before");
            assert_eq!(send(&server, &call, &held_up), too_early, "{at} {way}");
            server.restart(|_| ());
            assert_eq!(send(&server, &call, &held_up), too_early, "{at} {way}, after a start");
            server.advance(12 * SECOND);
            send(&server, &call, &yes(&server)).expect("filed");
            assert!(!is_seen || server.is_yes(&call, "record"), "{at} {way}");

            let held_up = yes(&server);
            server.restart(|files| files.restore(&older));
            if !is_ready(&server) {
                server.confirm_time();
            }
            assert_eq!(send(&server, &call, &held_up), too_early, "{at} {way}, after a restore");
            server.advance(12 * SECOND);
            send(&server, &call, &yes(&server)).expect("filed");
            assert!(!is_seen || server.is_yes(&call, "record"), "{at} {way}, after a restore");
        }
    }
}

/// In the lost part he was erased, put on file anew, and named on the line of a call that the copy has
/// without his name. The copy still has him as he was before.
#[test]
fn what_a_closed_server_took_counts_for_whoever_is_on_file_anew() {
    for how in ["no", "dispute", "withdrawal"] {
        let mut server = server(&format!("anew-{how}"));
        let [call, other] = [(); 2].map(|()| {
            let call = server.call(None, JANES_NUMBER);
            server.press(&call, 0, &json!({"record": true})).expect("filed");
            call
        });
        let older = copy(&mut server);
        let john = format!("/v1/people/{JOHN}");
        server.send("customers", "DELETE", &john, &Value::Null).expect("erased");
        server.john_is_known();
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        assert!(server.is_yes(&call, "record"));
        let good = close_beside(&mut server, &older);
        let mut place = 0;
        if how != "no" {
            let joined = join(&server, &other, &human(Some(JOHN))).expect("joined");
            place = usize::try_from(joined["party"].as_u64().expect("a number")).expect("few");
        }
        match how {
            "no" => assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed"),
            "withdrawal" => _ = withdraw(&server, &other, place),
            _ => {
                let body = json!({"session": other, "party": place});
                server.post("website", "/v1/disputes", &body).expect("a dispute");
            }
        }
        release_with(&server, &good);
        for _ in 0..2 {
            assert!(!server.is_yes(&call, "record"), "{how}");
            server.restart(|_| ());
        }
        server.restart(|files| files.restore(&older));
        assert!(is_ready(&server) && !server.is_yes(&call, "record"), "{how}");
    }
}

/// The first name stays, and here that is the one of the lost part. Jane took back everything, and
/// that reaches the line only through her name. If she was erased since, by a server that lacked the
/// call, only her erasure has the line.
#[test]
fn a_line_with_two_names_after_a_release_allows_nothing() {
    for is_erased in [false, true] {
        let mut server = server(&format!("two-names-{is_erased}"));
        server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
        let oldest = copy(&mut server);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        let hers = server.call(Some(JANE), JANES_NUMBER);
        let older = copy(&mut server);
        let name = |server: &Server, person: &str| {
            let line = format!("/v1/sessions/{call}/parties/0");
            server.post("switchboard", &line, &json!({"taken_for": person})).expect("named");
        };
        name(&server, JANE);
        withdraw(&server, &hers, 0);
        assert!(!server.is_yes(&call, "record"));
        if is_erased {
            server.restart(|files| files.restore(&oldest));
            let jane = format!("/v1/people/{JANE}");
            server.send("customers", "DELETE", &jane, &Value::Null).expect("erased");
        }
        let good = close_beside(&mut server, &older);
        name(&server, JOHN);
        let released = release_with(&server, &good);
        assert!(!server.is_yes(&call, "record"), "{is_erased}");
        // Staff hear which call it is: the answer stays no.
        assert_eq!(released["in_doubt"], json!([call]));
        server.restart(|files| files.restore(&older));
        assert!(is_ready(&server) && !server.is_yes(&call, "record"), "{is_erased}");
    }
}

/// The new contact has it from the old one, and a restore puts the new one on file again.
#[test]
fn a_stop_stays_with_a_number_after_a_change_and_a_restore() {
    let mut server = server("stopped-and-changed");
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    let older = copy(&mut server);
    server.put(JOHN, &json!([{"kind": "business", "value": JOHNS_NUMBER}]));
    let count = "SELECT count(*) FROM contact WHERE ended IS NULL AND NOT stopped";
    assert_eq!(number(&server, count), 0);
    server.restart(|files| files.restore(&older));
    assert_eq!(number(&server, count), 0);
}

/// It is the number that wants no messages, and nobody but whoever has it can say otherwise.
#[test]
fn a_stop_holds_for_a_number_until_a_start_comes_from_it() {
    let mut server = server("until-a-start");
    let mobile = json!({"contacts": [{"kind": "personal-mobile", "value": JOHNS_NUMBER}]});
    let put = |server: &Server, person: &str, body: &Value| {
        let path = format!("/v1/people/{person}");
        server.send("customers", "PUT", &path, body).expect("on file")["stopped"].clone()
    };
    assert_eq!(server.reply(JOHNS_NUMBER, "START"), "not-stopped");
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    let older = copy(&mut server);
    // Taken out, and in again later, and for somebody else.
    put(&server, JOHN, &json!({"contacts": []}));
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    assert_eq!(put(&server, "per_jane", &mobile), json!([0]));
    put(&server, "per_jane", &json!({"contacts": []}));
    assert_eq!(put(&server, JOHN, &mobile), json!([0]));
    server.advance(30 * DAY);
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    assert_eq!(server.confirm(&call, &share()).expect_err("no message").1, "no-contact");
    server.restart(|files| files.restore(&older));
    let open = "SELECT count(*) FROM contact WHERE NOT stopped";
    assert_eq!(number(&server, open), 0, "the copy lacks who has it now");

    let stopped = copy(&mut server);
    assert_eq!(server.reply(JOHNS_NUMBER, "start"), "started");
    assert_eq!(server.reply(JOHNS_NUMBER, "START"), "not-stopped");
    assert_eq!(number(&server, "SELECT count(*) FROM contact WHERE stopped"), 0);
    server.restart(|files| files.restore(&stopped));
    assert_eq!(number(&server, "SELECT count(*) FROM contact WHERE stopped"), 0);
    // A restore can leave a number without its value.
    assert_eq!(put(&server, JOHN, &mobile), Value::Null);
    server.advance(30 * DAY);
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.confirm(&call, &share()).expect("a message");
}

/// John had the number in the copy, and was no more on file with it when it was put in for Jane and Mary. The
/// last word of the number counts for all of them, by the order of what came and not by the clock.
#[test]
fn a_start_counts_for_each_one_with_the_number_in_an_older_copy_too() {
    let rules = format!("{RULES}[keep]\nrecord_days = 30\n");
    for (name, words, is_ahead) in [
        ("started", ["STOP", "START"].as_slice(), false),
        ("stopped-again", &["STOP", "START", "STOP"], false),
        ("started-clock", &["STOP", "START"], true),
    ] {
        let mut server = Server::plain(&format!("number-{name}"), &rules);
        server.john_is_known();
        let older = copy(&mut server);
        server.put(JOHN, &json!([]));
        server.advance_and_confirm(400 * DAY);
        server.restart(|_| ());
        let all = "SELECT count(*) FROM contact";
        assert_eq!(number(&server, all), 0, "his is too old");
        for person in [JANE, "per_mary"] {
            server.put(person, &json!([{"kind": "household", "value": JOHNS_NUMBER}]));
        }
        if is_ahead {
            server.advance(HOUR);
        }
        for word in words {
            server.reply(JOHNS_NUMBER, word);
            if is_ahead && *word == "STOP" {
                server.advance(-HOUR);
                server.confirm_time();
            }
        }
        let stopped = "SELECT count(*) FROM contact WHERE stopped";
        let is_stopped = words.last() == Some(&"STOP");
        assert_eq!(number(&server, stopped), if is_stopped { 2 } else { 0 }, "{name}");
        server.restart(|files| files.restore(&older));
        // The last entry of the copy is from more than a year before.
        server.confirm_time();
        assert_eq!(number(&server, stopped) > 0, is_stopped, "{name}: in the copy");
        let answer = if is_stopped { "started" } else { "not-stopped" };
        assert_eq!(server.reply(JOHNS_NUMBER, "START"), answer, "{name}");
        assert_eq!(number(&server, stopped), 0, "{name}");
    }
}

/// In the lost part START came from the number, and Jane got it. Nobody can tell whether the STOP to
/// the closed server came after that. Two places of the merge leave the START out, and this sees them
/// only together.
#[test]
fn a_start_that_only_the_stop_log_has_ends_no_stop() {
    let mut server = server("start-in-the-log");
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    let older = copy(&mut server);
    assert_eq!(server.reply(JOHNS_NUMBER, "START"), "started");
    server.put(JANE, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    let open = "SELECT count(*) FROM contact WHERE ended IS NULL AND NOT stopped";
    assert_eq!(number(&server, open), 2);
    let good = close_beside(&mut server, &older);
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    release_with(&server, &good);
    assert_eq!(number(&server, "SELECT count(*) FROM contact WHERE ended IS NULL"), 2);
    assert_eq!(number(&server, open), 0);
    assert_eq!(server.reply(JOHNS_NUMBER, "START"), "started");
    assert_eq!(number(&server, open), 2);
}

/// After an erasure nothing is left that says from which number it came.
#[test]
fn a_stop_goes_with_the_last_person_who_had_the_number() {
    let server = server("the-last-one");
    let mobile = json!({"contacts": [{"kind": "household", "value": JOHNS_NUMBER}]});
    let put = |person: &str| {
        let path = format!("/v1/people/{person}");
        server.send("customers", "PUT", &path, &mobile).expect("on file")["stopped"].clone()
    };
    let erase = |person: &str| {
        let path = format!("/v1/people/{person}");
        server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    };
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    assert_eq!(put("per_jane"), json!([0]));
    erase(JOHN);
    assert_eq!(put("per_mary"), json!([0]), "Jane still has it");
    erase("per_jane");
    erase("per_mary");
    assert_eq!(server.reply(JOHNS_NUMBER, "START"), "not-stopped");
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "not-on-file");
    assert_eq!(put("per_jane"), Value::Null);
}

/// The question of a message was asked before it, and the copy knows only the first one.
#[test]
fn a_no_said_again_has_its_time_after_a_restore() {
    for has_yes_between in [false, true] {
        let mut server = server(if has_yes_between { "again-after-a-yes" } else { "again" });
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        withdraw(&server, &call, 0);
        server.advance(MINUTE);
        if has_yes_between {
            server.john_confirms(&call, &share());
            server.advance(MINUTE);
        }
        let code = server.confirm(&call, &share()).expect("a code");
        let code = format!("{} {code}", server.word());
        let older = copy(&mut server);
        server.advance(MINUTE);
        withdraw(&server, &call, 0);
        server.restart(|files| files.restore(&older));
        assert!(is_ready(&server));
        // Another switchboard can be ten seconds ahead, and we too.
        let other = server.call(Some(JOHN), JOHNS_NUMBER);
        let early = send(&server, &other, &said(&server.time(), 0, "record", true));
        let late = server.reply(JOHNS_NUMBER, &code);
        let both = (refused(409, "said-before"), "not-confirmed".to_owned());
        assert_eq!((early, late), both, "{has_yes_between}");
        assert_eq!(server.ask_for(&call, "share", Some("acme"))["allow"], false);
        server.john_confirms(&call, &share());
        assert_eq!(server.ask_for(&call, "share", Some("acme"))["allow"], true);
    }
}

/// Nothing is in the journal between the last two, so both are at the same place.
#[test]
fn a_no_said_twice_again_has_the_last_time_after_a_restore() {
    let mut server = server("again-and-again");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    withdraw(&server, &call, 0);
    server.advance(MINUTE);
    withdraw(&server, &call, 0);
    let place = "SELECT max(said) FROM record";
    let before = number(&server, place);
    let between = copy(&mut server);
    server.advance(MINUTE);
    let yes = said(&server.time(), 0, "record", true);
    server.advance(2 * SECOND);
    withdraw(&server, &call, 0);
    assert_eq!(number(&server, place), before);
    server.restart(|files| files.restore(&between));
    assert!(is_ready(&server));
    assert_eq!(send(&server, &call, &yes), refused(409, "said-before"));
    assert!(!server.is_yes(&call, "record"));
}

fn stop_log_files(server: &mut Server) -> Vec<(PathBuf, Vec<u8>)> {
    server.stop();
    let path = log(server);
    let folder = std::fs::read_dir(path.parent().expect("a folder")).expect("the files");
    let files = folder.map(|file| file.expect("a file").path());
    let files = files.filter_map(|file| std::fs::read(&file).ok().map(|bytes| (file, bytes)));
    let files = files.collect();
    server.restart(|_| ());
    files
}

/// The database and the stop log of then, so the server is open and can remove something.
fn go_back(server: &mut Server, older: &Path, files: &[(PathBuf, Vec<u8>)]) {
    server.restart(|there| {
        there.restore(older);
        for (file, bytes) in files {
            std::fs::write(file, bytes).expect("written");
        }
    });
    assert!(is_ready(server));
}

/// What the stop log has is from before something that was removed here.
fn release_late(server: &Server) -> Value {
    let release = json!({"by": "A. Clerk", "reason": "looked at it", "database": "current"});
    let answer = server.post("staff", "/v1/release", &release);
    assert_eq!(answer, refused(409, "older-database"));
    release_told(server).0
}

/// One of them is enough. He is there again, and somebody else agrees.
fn is_yes_beside_john(server: &Server) -> bool {
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    let somebody = json!({"kind": "human", "number": JANES_NUMBER});
    let call = server.call_of(&json!([human(Some(JOHN)), {"kind": "machine"}, somebody]));
    server.press(&call, 2, &json!({"record": true})).expect("filed");
    server.is_yes(&call, "record")
}

fn erase_john(server: &Server) {
    let john = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &john, &Value::Null).expect("erased");
}

/// A server on which it is enough that one agrees, and a call of Jane.
fn with_john(name: &str) -> (Server, String) {
    let one = RULES.replace("\nabout = ", "\nparties = 'one'\nabout = ");
    let server = Server::plain(name, &one);
    server.john_is_known();
    let hers = server.call(None, JANES_NUMBER);
    (server, hers)
}

/// The stop log has his erasure from a call on whose line the copy does not know his name, and the closed
/// server heard that he is on another one.
#[test]
fn the_recorder_hears_of_an_erasure_also_if_somebody_goes_off_file() {
    let (mut server, hers) = with_john("off-file-erased");
    let late = server.call(None, JOHNS_NUMBER);
    let older = copy(&mut server);
    let name = |server: &Server, call: &str| {
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    };
    name(&server, &late);
    erase_john(&server);
    let good = close_beside(&mut server, &older);
    name(&server, &hers);
    release_with(&server, &good);
    let path = format!("/v1/sessions/{late}/agreed");
    let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
    assert_eq!(told["erased"], json!([0]), "{told}");
}

/// A dispute keeps the data of a call after its deletion. The copy is from before the deletion, and the
/// closed server heard something about the call.
#[test]
fn a_release_removes_no_data_that_a_dispute_keeps() {
    let mut server = server("disputed-data");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let whose = json!({"session": call, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &whose).expect("opened");
    let older = copy(&mut server);
    let body = json!({"by": "Ann", "reason": "asked"});
    let done = server.post("staff", &format!("/v1/sessions/{call}/delete"), &body).expect("done");
    assert_eq!(done["own_data"], json!({"state": "held", "why": "dispute"}));
    let good = close_beside(&mut server, &older);
    withdraw(&server, &call, 0);
    release_with(&server, &good);
    let left = format!("SELECT count(*) FROM party WHERE session = '{call}'");
    assert!(number(&server, &left) > 0, "the lines are still there");
    let holds = server.get("staff", "/v1/holds");
    let mut holds = holds["holds"].as_array().expect("a list").iter();
    assert!(holds.any(|one| one["dispute"] == dispute["dispute"]), "and so is the dispute");
}

/// The same, if somebody in the call had it deleted with the number of their answer.
#[test]
fn a_release_removes_no_data_that_a_dispute_keeps_after_a_withdrawal() {
    let mut server = server("disputed-data-withdrawn");
    let call = server.call(None, JANES_NUMBER);
    let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let whose = json!({"session": call, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &whose).expect("opened");
    let older = copy(&mut server);
    let day = &server.time()[..10];
    let body = json!({"reference": yes["reference"], "call_date": day, "delete": true});
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(done["own_data"], json!({"state": "held", "why": "dispute"}));
    let good = close_beside(&mut server, &older);
    withdraw(&server, &call, 0);
    release_with(&server, &good);
    let left = format!("SELECT count(*) FROM party WHERE session = '{call}'");
    assert!(number(&server, &left) > 0, "the lines are still there");
    let holds = server.get("staff", "/v1/holds");
    let mut holds = holds["holds"].as_array().expect("a list").iter();
    assert!(holds.any(|one| one["dispute"] == dispute["dispute"]), "and so is the dispute");
}

/// The stop log has a line that nobody can read, after all that the database has.
#[test]
fn a_release_holds_no_call_that_was_deleted_before_the_lost_part() {
    let mut server = server("deleted-before");
    let call = server.call(None, JANES_NUMBER);
    tell(&server, &call, "end");
    let by = json!({"by": "Ann", "reason": "asked"});
    server.post("staff", &format!("/v1/sessions/{call}/delete"), &by).expect("deleted");
    let path = log(&server);
    server.restart(|_| {
        let good = std::fs::read(&path).expect("the stop log");
        std::fs::write(&path, [&good[..], b"9 - x y\n"].concat()).expect("written");
    });
    assert!(!is_ready(&server));
    release_told(&server);
    let holds = server.get("staff", "/v1/holds");
    assert_eq!(
        (&holds["count"], &holds["unconfirmed"]["count"]),
        (&json!(0), &json!(1)),
        "{holds}"
    );
}

/// The database has the erasure of John, and lacks the call that he disputes in the stop log. The
/// recording of it is kept until staff have closed the dispute.
#[test]
fn a_dispute_of_somebody_who_goes_off_file_still_keeps_the_recording() {
    for is_all in [false, true] {
        let (mut server, _) = with_john(&format!("off-file-disputed-{is_all}"));
        let older = copy(&mut server);
        let files = stop_log_files(&mut server);
        erase_john(&server);
        let newer = copy(&mut server);
        go_back(&mut server, &older, &files);
        server.advance(DAY);
        let (first, his) = (johns(&server), johns(&server));
        let mut dispute = json!({"session": first, "party": 0});
        if !is_all {
            dispute["about"] = his.as_str().into();
        }
        server.post("website", "/v1/disputes", &dispute).expect("opened");
        let body = json!({"by": "Ann", "reason": "asked"});
        server.post("staff", &format!("/v1/sessions/{his}/delete"), &body).expect("deleted");
        server.restart(|files| files.restore(&newer));
        release_late(&server);
        let agreed = |server: &Server| {
            let path = format!("/v1/sessions/{his}/agreed");
            server.post("recorder", &path, &json!({"purpose": "record"})).expect("told")
        };
        // The release holds it too, until staff have looked whether something was lost.
        let end = json!({"by": "Ann", "reason": "can-be-lost"});
        server.post("staff", &format!("/v1/sessions/{his}/hold/end"), &end).expect("looked");
        let kept = agreed(&server);
        assert_eq!((&kept["state"], &kept["held"]), (&json!("deleted"), &json!(true)), "{is_all}");
        let holds = server.get("staff", "/v1/holds");
        let holds = holds["holds"].as_array().expect("a list");
        assert_eq!(holds.len(), 1, "{holds:?}");
        // Nor does the stop log bring the name back to an older copy.
        let named = "SELECT count(*) FROM dispute WHERE person IS NOT NULL";
        assert_eq!(number(&server, named), 0);
        server.restart(|files| files.restore(&newer));
        assert_eq!((is_ready(&server), number(&server, named)), (true, 0));
        assert_eq!(agreed(&server)["held"], true);
        let id = holds[0]["dispute"].as_str().expect("a dispute");
        server.get("staff", &format!("/v1/disputes/{id}"));
        let close = json!({"by": "Ann", "reason": "looked", "outcome": "same-person"});
        server.post("staff", &format!("/v1/disputes/{id}/close"), &close).expect("closed");
        let over = agreed(&server);
        assert_eq!((&over["state"], &over["held"]), (&json!("deleted"), &Value::Null), "{is_all}");
    }
}

/// The copy has the erasure of John, and it can have him on file anew. The stop log went on from an
/// older copy, so it has these acts under other numbers, and what he took back after that.
#[test]
fn what_was_said_after_an_erasure_is_not_left_out() {
    for is_back in [true, false] {
        let (mut server, hers) = with_john(&format!("after-the-erasure-{is_back}"));
        let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
        let other = server.call(None, JOHNS_NUMBER);
        let older = copy(&mut server);
        erase_john(&server);
        if is_back {
            // Neither this nor the erasure has a time in the stop log.
            server.put(JOHN, &json!([]));
            let line = format!("/v1/sessions/{other}/parties/0");
            server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        }
        let newer = copy(&mut server);
        server.advance(DAY);
        let good = close_beside(&mut server, &older);
        withdraw(&server, &hers, 0);
        release_with(&server, &good);
        server.put(JOHN, &known);
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        withdraw(&server, &his, 0);
        server.restart(|files| files.restore(&newer));
        assert!(!is_ready(&server));
        if !is_back {
            // This is later than all that the stop log has.
            withdraw(&server, &hers, 0);
        }
        release_late(&server);
        let john = format!("SELECT count(*) FROM person WHERE id = '{JOHN}'");
        assert_eq!(number(&server, &john), u64::from(is_back));
        assert!(!is_yes_beside_john(&server), "{is_back}");
    }
}

/// The stop log is one from before John was on file anew, and was used with an older copy since. So
/// it has his erasure after something that is later than what he took back here.
#[test]
fn an_erasure_that_was_done_again_takes_nothing_of_whoever_is_on_file_since() {
    let (mut server, hers) = with_john("erased-again");
    let older = copy(&mut server);
    erase_john(&server);
    let good = std::fs::read(log(&server)).expect("the stop log");
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    withdraw(&server, &his, 0);
    let newer = copy(&mut server);
    server.advance(DAY);
    close_beside(&mut server, &older);
    withdraw(&server, &hers, 0);
    std::fs::write(log(&server), good).expect("written");
    server.release("restored");
    server.restart(|files| files.restore(&newer));
    assert!(!is_ready(&server));
    release_late(&server);
    assert!(!is_yes_beside_john(&server));
}

/// The stop log went on from a copy that is older than the erasure, and does not have it.
#[test]
fn nobody_comes_back_from_a_stop_log_without_their_erasure() {
    let (mut server, _) = with_john("without-the-erasure");
    let older = copy(&mut server);
    let files = stop_log_files(&mut server);
    erase_john(&server);
    let newer = copy(&mut server);
    go_back(&mut server, &older, &files);
    server.advance(DAY);
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    withdraw(&server, &his, 0);
    server.restart(|files| files.restore(&newer));
    assert!(!is_ready(&server));
    release_late(&server);
    for table in ["contact", "dispute", "objection", "party", "record"] {
        let sql = format!("SELECT count(*) FROM {table} WHERE person = '{JOHN}'");
        assert_eq!(number(&server, &sql), 0, "{table}");
    }
}

/// Each of the two deletions says what it took out of the stop log, and the second one may not take
/// out the first. The second one was done beside the stop log of the copy.
#[test]
fn a_release_leaves_a_good_stop_log_if_a_call_was_deleted_twice() {
    let mut server = server("deleted-twice");
    let call = server.call(None, JANES_NUMBER);
    let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let delete = json!({
        "reference": yes["reference"], "call_date": &server.time()[..10], "delete": true,
    });
    let older = copy(&mut server);
    let path = log(&server);
    let files = stop_log_files(&mut server);
    let done = server.post("website", "/v1/withdrawals", &delete).expect("done");
    assert_eq!(done["own_data"]["state"], "removed");
    let good = std::fs::read(&path).expect("the stop log");
    go_back(&mut server, &older, &files);
    withdraw(&server, &call, 0);
    let done = server.post("website", "/v1/withdrawals", &delete).expect("done");
    assert_eq!(done["own_data"]["state"], "removed");
    server.restart(|_| std::fs::write(&path, good).expect("written"));
    assert!(!is_ready(&server));
    release_late(&server);
    server.restart(|_| ());
    assert!(is_ready(&server));
    // One that somebody else takes out is still missed.
    let text = std::fs::read_to_string(&path).expect("the stop log");
    let mut lines: Vec<_> = text.lines().map(ToOwned::to_owned).collect();
    let line = lines.iter_mut().find(|line| line.split(' ').nth(1) != Some("-")).expect("an act");
    let act = line.split(' ').nth(1).expect("an act").to_owned();
    *line = line.replacen(&act, "-", 1);
    server.restart(|_| std::fs::write(&path, lines.join("\n") + "\n").expect("written"));
    assert!(!is_ready(&server));
    let why = server.ask(&call, "record")["reasons"].to_string();
    assert!(why.contains("taken out of the stop log"), "{why}");
}

/// This database had it already deleted.
#[test]
fn a_release_names_the_hold_that_it_does_not_take_over() {
    let mut server = server("hold-left-out");
    let call = server.call(None, JANES_NUMBER);
    let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let older = copy(&mut server);
    let files = stop_log_files(&mut server);
    let body = json!({"by": "A. Clerk", "reason": "legal-hold"});
    server.post("staff", &format!("/v1/sessions/{call}/hold"), &body).expect("on hold");
    let path = log(&server);
    let good = std::fs::read(&path).expect("the stop log");
    go_back(&mut server, &older, &files);
    let delete = json!({
        "reference": yes["reference"], "call_date": &server.time()[..10], "delete": true,
    });
    server.post("website", "/v1/withdrawals", &delete).expect("done");
    server.restart(|_| std::fs::write(&path, good).expect("written"));
    let mut left_out = release_late(&server)["left_out"].clone();
    assert!(left_out[0]["since"].take().is_string());
    assert_eq!(left_out, json!([{"session": call, "why": "legal-hold", "since": null}]));
}

#[test]
fn without_a_good_stop_log_staff_say_which_database_it_is() {
    let rules = with_basis()
        + "[basis.billing]\nlawful_basis = 'contract'\nfields = ['start']\ndays = 90\n\
           document = 'section 2'\nresponsible = 'role:billing'\nreview = 2027-12-31\n";
    for word in ["current", "restored"] {
        let mut server = Server::plain(&format!("which-{word}"), &rules);
        server.john_is_known();
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        let stopped = server.call(None, JANES_NUMBER);
        withdraw(&server, &stopped, 0);
        server.restart(|files| {
            let path = files.place.join("stop-log").join("stops.log");
            std::fs::write(path, "1 - x y\n").expect("written");
        });
        let mut release = json!({"by": "A. Clerk", "reason": "looked at it"});
        let answer = server.post("staff", "/v1/release", &release);
        assert_eq!(answer, refused(409, "which-database"));
        assert!(!is_ready(&server));
        release["database"] = "newer".into();
        assert_eq!(server.post("staff", "/v1/release", &release).expect_err("no word").0, 400);
        let answer = server.release(word);
        assert_eq!(answer["database"], word);
        let is_backup = word == "restored";
        assert_eq!(answer["detail"].is_string(), is_backup, "{answer}");
        assert!(is_ready(&server));
        for _ in 0..2 {
            assert_eq!(server.is_yes(&call, "record"), !is_backup, "{word}");
            assert_eq!(server.why(&stopped, "record"), ["withdrawn"]);
            let kept = &server.ask(&call, "call-data")["other_basis"];
            assert_eq!(kept.to_string().contains("fraud"), !is_backup, "{kept}");
            // Nothing that somebody says ends this one, so a backup lacks nothing about it.
            assert!(kept.to_string().contains("billing"), "{word}: {kept}");
            server.restart(|_| ());
        }
        // A contact from before it says nothing until it is on file again, and that for a week.
        let later = server.call(Some(JOHN), JOHNS_NUMBER);
        assert_eq!(server.confirm(&later, &share()).is_ok(), !is_backup, "{word}");
        // Nor does it hear that it was taken off the file.
        let before = server.count_messages();
        server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
        assert_eq!(server.count_messages() > before, !is_backup, "{word}");
        server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        server.advance(8 * DAY);
        let later = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&later, &share());
        server.press(&later, 0, &json!({"record": true})).expect("filed");
        assert!(server.is_yes(&later, "record"));
    }
}

/// Since the release an objection of John can be lost. A call has his name only until he is erased. Jane
/// was in one with him, and the backup knew nothing of her.
#[test]
fn a_call_gets_no_basis_by_the_erasure_of_somebody_who_can_have_objected() {
    for way in ["once", "named-again", "named-in-an-old-call", "named-after-a-copy"] {
        let mut server = Server::plain(&format!("unsure-erased-{way}"), &with_basis());
        let offers = |server: &Server, call: &str| {
            server.ask(call, "call-data")["other_basis"].to_string().contains("fraud")
        };
        let number = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
        server.put(JOHN, &number);
        let old = server.call(None, JANES_NUMBER);
        let log = log(&server);
        server.restart(|_| {
            let good = std::fs::read(&log).expect("the stop log");
            std::fs::write(&log, [&good[..], b"1 - x y\n"].concat()).expect("written");
        });
        let release = json!({"by": "A. Clerk", "reason": "looked at it", "database": "restored"});
        server.open(&release).expect("released");
        server.put("per_jane", &json!([]));
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let line = format!("/v1/sessions/{his}/parties");
        let jane = json!({"kind": "human", "taken_for": "per_jane"});
        server.post("switchboard", &line, &jane).expect("she came too");
        let hers = server.call(Some("per_jane"), JANES_NUMBER);
        assert!(!offers(&server, &his) && offers(&server, &hers), "{way}");
        if way == "named-in-an-old-call" {
            // Somebody new, and only that call says that there can have been an objection.
            server.put("per_joan", &json!([]));
            let line = format!("/v1/sessions/{old}/parties/0");
            server.post("switchboard", &line, &json!({"taken_for": "per_joan"})).expect("named");
            let joans = server.call(Some("per_joan"), JANES_NUMBER);
            assert!(!offers(&server, &joans));
            let joan = "/v1/people/per_joan";
            server.send("customers", "DELETE", joan, &Value::Null).expect("erased");
            assert!(!offers(&server, &joans), "{way}");
        }
        // A copy from before one of his lines got the name.
        let nobodys = server.call(None, JANES_NUMBER);
        let older = (way == "named-after-a-copy").then(|| copy(&mut server));
        if older.is_some() {
            assert!(offers(&server, &nobodys));
            let line = format!("/v1/sessions/{nobodys}/parties/0");
            server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        }
        erase_john(&server);
        if let Some(older) = older {
            assert!(!offers(&server, &nobodys));
            server.restart(|files| files.restore(&older));
            assert!(!offers(&server, &nobodys), "{way}: in the copy");
        }
        assert!(!offers(&server, &his) && offers(&server, &hers), "{way}: after his erasure");
        if way == "named-again" {
            // He is somebody new, of whom only the code of the name says it.
            server.put(JOHN, &number);
            let later = server.call(Some(JOHN), JOHNS_NUMBER);
            // That says nothing of a no to a purpose.
            assert_eq!(server.ask(&later, "share")["reasons"][0]["code"], "no-record");
            erase_john(&server);
            assert!(!offers(&server, &later));
        }
        server.send("customers", "DELETE", "/v1/people/per_jane", &Value::Null).expect("erased");
        assert!(!offers(&server, &his) && offers(&server, &hers), "{way}: after hers");
    }
}

/// A copy from before a line got the name does the erasure again. Then the line has no more in it than the
/// one in use: not the number, and the objection of the person.
#[test]
fn an_erasure_in_a_copy_from_before_a_line_got_the_name_leaves_the_same_on_it() {
    let mut server = Server::plain("erased-before-named", &with_basis());
    server.john_is_known();
    let body = json!({"call_ids": ["a@192.0.2.1"], "parties": [human(None)]});
    let call = server.post("switchboard", "/v1/sessions", &body).expect("a session");
    let call = call["session"].as_str().expect("a name").to_owned();
    let hers = server.call(None, JANES_NUMBER);
    // What staff wrote about the call is free text.
    let hold = json!({"by": "Ann", "reason": "billing", "note": "asked about it".repeat(50)});
    for what in ["hold", "hold/end"] {
        server.post("staff", &format!("/v1/sessions/{call}/{what}"), &hold).expect("done");
    }
    let older = copy(&mut server);
    for call in [&call, &hers] {
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    }
    let objection = json!({"session": call, "party": 0});
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    server.post("website", "/v1/objections", &objection).expect("done");
    erase_john(&server);
    for stage in ["in use", "the copy"] {
        if stage == "the copy" {
            server.restart(|files| files.restore(&older));
        }
        let left = "SELECT count(*) FROM party WHERE number IS NOT NULL OR person IS NOT NULL";
        assert_eq!(number(&server, left), 0, "{stage}");
        let left = "SELECT count(*) FROM session WHERE calls IS NOT NULL AND NOT codes_only";
        assert_eq!(number(&server, left), 0, "{stage}");
        let texts = "SELECT count(*) FROM staff_act WHERE length(act) > 500";
        assert_eq!(number(&server, texts), 0, "{stage}");
        for call in [&call, &hers] {
            let bases = server.ask(call, "call-data")["other_basis"].to_string();
            assert!(!bases.contains("fraud"), "{stage}: {bases}");
        }
    }
}

/// Jane's line had John's name until staff closed the dispute. John goes off file with two stories, or he
/// was erased in a copy that lacks the call. If the line got his name again after the close, it is his.
#[test]
fn a_line_on_which_staff_found_somebody_else_stays_as_it_is_when_the_person_goes() {
    for way in [
        "two-stories",
        "two-stories-closed-after-the-copy",
        "two-stories-named-again",
        "elsewhere",
        "elsewhere-named-again",
    ] {
        let (mut server, _) = with_john(&format!("not-his-{way}"));
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let before = copy(&mut server);
        let hers = server.call(None, JANES_NUMBER);
        let line = format!("/v1/sessions/{hers}/parties/0");
        let name = |server: &Server| {
            server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        };
        name(&server);
        let named = copy(&mut server);
        let opened = dispute(&server, &hers, 0);
        close(&server, &opened, &json!({"calls": [hers]})).expect("closed");
        let is_his = way.ends_with("named-again");
        if is_his {
            name(&server);
        }
        let after = copy(&mut server);
        if way.starts_with("two-stories") {
            erase_john(&server);
            let is_late = way == "two-stories-closed-after-the-copy";
            let good = close_beside(&mut server, if is_late { &named } else { &after });
            withdraw(&server, &his, 0);
            std::fs::write(log(&server), &good).expect("written");
            let (_, stories) = release_told(&server);
            assert_eq!(stories["off_file"], 1, "{way}: {stories}");
        } else {
            server.restart(|files| files.restore(&before));
            erase_john(&server);
            server.restart(|files| files.restore(&after));
        }
        let kept =
            format!("SELECT count(*) FROM party WHERE session = '{hers}' AND number IS NOT NULL");
        assert_eq!(number(&server, &kept), u64::from(!is_his), "{way}");
        let waits = format!("SELECT count(*) FROM recording WHERE session = '{hers}' AND erased");
        assert_eq!(number(&server, &waits), u64::from(is_his), "{way}");
    }
}

/// An objection since the backup can be lost. John went off file at that release or a later
/// one, staff erased him, or the backup had nothing of him but what the stop log said. So his file is a new one. Jane was not known then.
#[test]
fn a_new_file_of_somebody_whom_a_backup_knew_gets_no_basis_to_which_they_can_object() {
    for way in [
        "off-file",
        "off-file-before",
        "off-file-and-erased",
        "erased",
        "erased-in-a-copy",
        "without-a-file",
    ] {
        let mut server = Server::plain(&format!("unsure-again-{way}"), &with_basis());
        let known = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
        let before = copy(&mut server);
        server.put(JOHN, &known);
        let damage = |server: &mut Server, good: Option<&[u8]>| {
            let log = log(server);
            let good = good.map_or_else(|| std::fs::read(&log).expect("the stop log"), Vec::from);
            server.restart(|_| {
                std::fs::write(&log, [&good[..], b"1 - x y\n"].concat()).expect("written");
            });
            assert!(!is_ready(server));
            let release =
                json!({"by": "A. Clerk", "reason": "looked at it", "database": "restored"});
            server.open(&release).expect("released");
        };
        if way == "without-a-file" {
            server.restart(|files| files.restore(&before));
            assert_eq!(number(&server, "SELECT count(*) FROM person"), 0);
            damage(&mut server, None);
            // Also before he is on file again.
            let call = server.call(None, JANES_NUMBER);
            let line = format!("/v1/sessions/{call}/parties/0");
            let answer = server.post("switchboard", &line, &json!({"taken_for": JOHN}));
            assert_eq!(answer, refused(404, "unknown-person"));
            let kept = server.ask(&call, "call-data")["other_basis"].to_string();
            assert!(!kept.contains("fraud"), "{kept}");
        } else if way.starts_with("erased") {
            damage(&mut server, None);
            erase_john(&server);
            if way == "erased-in-a-copy" {
                // It is from before he was first on file, and only the erasure says anything of him.
                server.restart(|files| files.restore(&before));
                assert!(is_ready(&server));
            }
        } else {
            if way == "off-file-before" {
                damage(&mut server, None);
            }
            let older = copy(&mut server);
            erase_john(&server);
            server.put(JOHN, &json!([]));
            let good = close_beside(&mut server, &older);
            assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
            if way == "off-file" {
                damage(&mut server, Some(&good));
            } else {
                release_with(&server, &good);
            }
            if way == "off-file-and-erased" {
                server.put(JOHN, &json!([]));
                damage(&mut server, None);
                erase_john(&server);
            }
        }
        for is_new in [true, false] {
            let person = if is_new { "per_jane" } else { JOHN };
            server.put(person, &json!([]));
            let call = server.call(Some(person), JANES_NUMBER);
            let kept = server.ask(&call, "call-data")["other_basis"].to_string();
            assert_eq!(kept.contains("fraud"), is_new, "{way} {person}: {kept}");
        }
        if way == "off-file-and-erased" {
            // That he can have objected takes away nothing of what waited for him.
            let sql = "SELECT count(DISTINCT purpose) FROM record WHERE person = 'per_john'";
            assert_eq!(number(&server, sql), 4);
        }
    }
}

/// The copy is from before John was first on file, and he has no contact. So only the acts of a release
/// can say that an objection of his can be lost: of that one, or of a later one that took him off file.
#[test]
fn a_release_says_whose_file_was_unsure_also_in_a_copy_without_them() {
    for way in ["on-file", "off-file"] {
        let mut server = Server::plain(&format!("unsure-known-{way}"), &with_basis());
        let before = copy(&mut server);
        server.put(JOHN, &json!([]));
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let path = log(&server);
        let good = if way == "on-file" {
            let good = std::fs::read(&path).expect("the stop log");
            server.restart(|_| std::fs::write(&path, "1 - x y\n").expect("written"));
            good
        } else {
            let older = copy(&mut server);
            erase_john(&server);
            let good = close_beside(&mut server, &older);
            withdraw(&server, &his, 0);
            good
        };
        std::fs::write(&path, [&good[..], b"1 - x y\n"].concat()).expect("written");
        assert!(!is_ready(&server));
        let release = json!({"by": "A. Clerk", "reason": "looked at it", "database": "restored"});
        if let Err(refused) = server.open(&release) {
            panic!("{refused:?}");
        }
        for stage in ["in use", "the copy"] {
            if stage == "the copy" {
                server.restart(|files| files.restore(&before));
                assert!(is_ready(&server));
            }
            for is_new in [true, false] {
                let person = if is_new { "per_jane" } else { JOHN };
                server.put(person, &json!([]));
                let call = server.call(Some(person), JANES_NUMBER);
                let kept = server.ask(&call, "call-data")["other_basis"].to_string();
                assert_eq!(kept.contains("fraud"), is_new, "{way} {stage} {person}: {kept}");
            }
        }
    }
}

/// He went off file with two stories, came back, and agreed again. At the next release nothing new waits for
/// him: he said for less to a closed server, or the database was a backup.
#[test]
fn what_waited_for_somebody_is_said_once() {
    for way in ["less", "restored"] {
        let rules = RULES.replace("\ntext = ", "\nlevel = 0\nallow_weak = true\ntext = ");
        let mut server = Server::plain(&format!("said-once-{way}"), &rules);
        server.john_is_known();
        let his = johns(&server);
        let older = copy(&mut server);
        erase_john(&server);
        let good = close_beside(&mut server, &older);
        withdraw(&server, &his, 0);
        release_with(&server, &good);
        server.john_is_known();
        server.advance(MINUTE);
        let call = johns(&server);
        server.press(&call, 0, &json!({"share": true})).expect("filed");
        assert!(server.is_yes(&call, "share"), "{way}: {:?}", server.why(&call, "share"));
        let path = log(&server);
        let whole = std::fs::read(&path).expect("the stop log");
        server.restart(|_| {
            std::fs::write(&path, [&whole[..], b"1 - x y\n"].concat()).expect("written");
        });
        assert!(!is_ready(&server));
        let count = |server: &Server| {
            number(server, "SELECT count(*) FROM event WHERE body ->> '$.record.answer' <> 'given'")
        };
        let before = count(&server);
        let mut release =
            json!({"by": "A. Clerk", "reason": "looked at it", "database": "restored"});
        if way == "less" {
            let less = json!({"scope": "all", "detail": "summary"});
            assert_eq!(say(&server, &call, &less), refused(503, "not-ready"));
            release["database"] = "current".into();
        }
        server.open(&release).expect("released");
        assert_eq!(server.is_yes(&call, "share"), way == "less", "{way}");
        let of_less = if way == "less" {
            number(
                &server,
                "SELECT count(*) FROM event
            WHERE body ->> '$.record.by' = 'refused-yes'",
            )
        } else {
            0
        };
        assert_eq!(count(&server) - before, of_less, "{way}");
    }
}

/// The stop log has the erasure of John, whose name the line had. The closed server heard that somebody
/// else is on it, and its database is a copy from before both.
#[test]
fn a_line_of_somebody_erased_that_gets_another_name_at_the_closed_server_has_two_stories() {
    let (mut server, call) = with_john("erased-and-another");
    server.put("per_jane", &json!([]));
    let line = format!("/v1/sessions/{call}/parties/0");
    let older = copy(&mut server);
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    erase_john(&server);
    let good = close_beside(&mut server, &older);
    server.post("switchboard", &line, &json!({"taken_for": "per_jane"})).expect("named");
    let (answer, stories) = {
        std::fs::write(log(&server), &good).expect("written");
        release_told(&server)
    };
    assert!(answer["in_doubt"].to_string().contains(&call), "{answer} {stories}");
    server.advance(MINUTE);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    assert!(!server.is_yes(&call, "record"));
}

#[test]
fn a_no_for_all_calls_counts_when_its_call_was_closed_or_deleted_first() {
    for way in ["closed", "deleted", "said-again", "named-again"] {
        let server = server(&format!("first-gone-{way}"));
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        // Somebody who says that he is John, in two calls.
        let other = server.call(Some(JOHN), JANES_NUMBER);
        let yes = server.press(&other, 0, &json!({"train": true, "record": true}));
        let reference = yes.expect("filed")["reference"].clone();
        if way == "said-again" {
            // John says it too, and he keeps his name. That of the other one is not his.
            withdraw(&server, &server.call(Some(JOHN), JOHNS_NUMBER), 0);
        }
        withdraw(&server, &other, 0);
        assert_eq!(server.why(&call, "record"), ["withdrawn"]);
        if way == "deleted" {
            let path = format!("/v1/sessions/{other}/end");
            server.post("switchboard", &path, &json!({})).expect("over");
            let day = &server.time()[..10];
            let body = json!({"reference": reference, "call_date": day, "delete": true});
            let done = server.post("website", "/v1/withdrawals", &body).expect("done");
            assert_eq!(done["own_data"]["state"], "removed");
        } else {
            let opened = dispute(&server, &other, 0);
            close(&server, &opened, &json!({"calls": [other]})).expect("closed");
        }
        if way == "named-again" {
            let path = format!("/v1/sessions/{other}/parties/0");
            server.post("switchboard", &path, &json!({"taken_for": JOHN})).expect("known");
        }
        // It was not John in this one either, so it can be the same somebody.
        close(&server, &dispute(&server, &call, 0), &json!({"calls": [call]})).expect("closed");
        assert_eq!(server.why(&call, "record"), ["withdrawn"], "{way}");
    }
}

#[test]
fn a_refusal_claims_no_reach_if_no_no_was_filed() {
    let server = server("no-reach");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let path = format!("/v1/sessions/{call}/evidence");
    let send = |purpose: &str| {
        let mut body = said(&server.time(), 0, purpose, false);
        body["scope"] = "all".into();
        let answer = server.client("switchboard").request("POST", &path, &body);
        let Err(consent_client::Error::Refused { status, code, filed, .. }) = answer else {
            panic!("it was taken: {answer:?}")
        };
        (status, code, filed)
    };
    let (status, _, filed) = send("not a purpose");
    assert_eq!((status, filed), (400, None));
    // The rules can name this one later, and then the no is there.
    let (status, code, filed) = send("sing");
    let filed = filed.expect("what was filed");
    assert_eq!((status, code.as_str()), (400, "purpose-not-configured"));
    assert_eq!((&filed["reached"], &filed["second_copy"]), (&json!("person"), &json!(true)));
    assert_eq!(filed["records"][0]["purpose"], "sing");
    let count = "SELECT count(*) FROM record WHERE purpose = 'sing'";
    assert_eq!(number(&server, count), 2, "of the line and of the person");
}

#[test]
fn a_deletion_names_no_yes_that_was_taken_back() {
    for is_ended in [false, true] {
        let server = server(&format!("named-yes-{is_ended}"));
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let link = json!({"party": 0, "link": true});
        server.john_confirms(&call, &link);
        let reference = server.press(&call, 0, &json!({"record": true})).expect("filed");
        let mut all = said(&server.time(), 0, "record", true);
        all["scope"] = "all".into();
        send(&server, &call, &all).expect("filed");
        if is_ended {
            let mut no = said(&server.time(), 0, "record", false);
            no["scope"] = "all".into();
            send(&server, &call, &no).expect("filed");
        }
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
        let day = &server.time()[..10];
        let body = json!({
            "reference": reference["reference"], "call_date": day, "delete": true,
        });
        let done = server.post("website", "/v1/withdrawals", &body).expect("done");
        let expected = if is_ended { Value::Null } else { "still-agreed".into() };
        assert_eq!(done["own_data"]["all_calls"], expected);
    }
}

#[test]
fn the_time_before_a_late_report_is_not_agreed() {
    let server = server("late-report");
    let start = server.now();
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.advance(10 * MINUTE);
    let since = server.time();
    server.advance(10 * MINUTE);
    let last = || {
        let path = format!("/v1/sessions/{call}/agreed");
        let found = server.post("recorder", &path, &json!({"purpose": "record"}));
        let found = found.expect("an answer")["intervals"].clone();
        let until = &found.as_array().expect("a list").last().expect("one")["until"];
        let until = common::ms(until);
        (until - start) / u64::try_from(MINUTE).expect("a number")
    };
    let mut party = human(None);
    // Whoever is reported without a time is there from now on.
    join(&server, &call, &party).expect("joined");
    assert_eq!(last(), 20);
    // One of the future is none: they are here.
    server.advance(MINUTE);
    party["since"] = "2999-01-01T00:00:00Z".into();
    join(&server, &call, &party).expect("joined");
    assert_eq!(last(), 20);
    party["since"] = since.into();
    join(&server, &call, &party).expect("joined");
    assert_eq!(last(), 10);
    // One that cannot be read is refused, and somebody is there.
    party["since"] = "ten minutes ago".into();
    assert_eq!(join(&server, &call, &party).expect_err("no time").0, 400);
    // The start of the call is the first moment of all.
    party["since"] = "1999-01-01T00:00:00Z".into();
    assert_eq!(join(&server, &call, &party).expect("joined")["party"], 6);
    let path = format!("/v1/sessions/{call}/agreed");
    let found = server.post("recorder", &path, &json!({"purpose": "record"}));
    assert_eq!(found.expect("an answer")["intervals"], json!([]));
}

#[test]
fn whoever_is_reported_twice_is_one_party_only_with_a_name_of_the_line() {
    let server = server("two-reports");
    let call = server.call(None, JANES_NUMBER);
    let place = |party: &Value| join(&server, &call, party).expect("joined");
    // Two people can look the same.
    assert_eq!(
        (place(&human(None))["party"].clone(), place(&human(None))["party"].clone()),
        (2.into(), 3.into())
    );
    let mut leg = human(None);
    leg["leg"] = "a84b4c76e66710".into();
    assert_eq!(place(&leg)["party"], 4);
    let again = place(&leg);
    assert_eq!((&again["party"], &again["already"]), (&json!(4), &json!(true)));
    // It says something new, so in doubt it is one more.
    let mut child = leg.clone();
    child["child"] = true.into();
    assert_eq!(place(&child)["party"], 5);
    // Whoever left and comes back is a new line.
    for party in [4, 5] {
        let path = format!("/v1/sessions/{call}/parties/{party}/left");
        let left = server.post("switchboard", &path, &json!({})).expect("known");
        assert_eq!(left["already"], Value::Null);
        assert_eq!(server.post("switchboard", &path, &json!({})).expect("known")["already"], true);
    }
    assert_eq!(place(&leg)["party"], 6);
    // In another call it is somebody else.
    let other = server.call(None, JANES_NUMBER);
    assert_eq!(join(&server, &other, &leg).expect("joined")["party"], 2);
}

#[test]
fn what_is_said_twice_stands_already() {
    let server = server("twice");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let line = json!({"session": call, "party": 0});
    let open = || server.post("website", "/v1/disputes", &line).expect("open");
    let (first, second) = (open(), open());
    assert_eq!((&first["already"], &second["already"]), (&Value::Null, &json!(true)));
    assert_eq!(first["dispute"], second["dispute"]);
    let same = json!({"outcome": "same-person"});
    close(&server, &first["dispute"], &same).expect("closed");
    // Another finding does not change the first one.
    let other = json!({"calls": [call]});
    assert_eq!(close(&server, &first["dispute"], &other), refused(409, "closed"));
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let path = format!("/v1/sessions/{call}/hold");
    let hold = json!({"by": "x", "reason": "billing"});
    server.post("staff", &path, &hold).expect("held");
    assert_eq!(server.post("staff", &path, &hold), refused(409, "held"));
    let (path, end) = (format!("{path}/end"), json!({"by": "x"}));
    server.post("staff", &path, &end).expect("over");
    assert_eq!(server.post("staff", &path, &end), refused(409, "not-held"));
    let object = || server.post("website", "/v1/objections", &line).expect("done");
    assert_eq!(object()["objection"], object()["objection"]);
    assert!(server.is_yes(&call, "record"));
}

#[test]
fn a_stop_for_a_call_without_data_says_whom_it_reached() {
    let server = server("without-data");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let answer = server.press(&call, 0, &json!({"record": true})).expect("filed");
    let other = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&other, 0, &json!({"record": true})).expect("filed");
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let day = &server.time()[..10];
    let body = json!({"reference": answer["reference"], "call_date": day, "delete": true});
    server.post("website", "/v1/withdrawals", &body).expect("done");
    // Nobody knows any more who was on this line, and a name that the request claims shows nothing.
    let done = withdraw(&server, &call, 0);
    assert_eq!((&done["done"], &done["reached"]), (&json!(true), &json!("conversation")));
    let mut claimed = json!({"session": call, "party": 0});
    claimed["person"] = JOHN.into();
    server.post("website", "/v1/withdrawals", &claimed).expect_err("no such member");
    assert!(server.is_yes(&other, "record"));
}

#[test]
fn the_same_id_after_an_erasure_is_somebody_new() {
    let server = server("same-id");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    withdraw(&server, &call, 0);
    let path = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    assert_eq!(
        server.send("customers", "DELETE", &path, &Value::Null),
        refused(404, "unknown-person")
    );
    server.john_is_known();
    let later = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&later, 0, &json!({"record": true})).expect("filed");
    assert!(server.is_yes(&later, "record"), "what he said before is not his any more");
    assert_eq!(server.why(&call, "record"), ["withdrawn"], "and stays with the line");
}

/// The first act that this version writes. Nothing else in the file tells an earlier one that it
/// does not know what comes.
#[test]
fn a_stop_log_says_its_format_once() {
    let mut server = server("format");
    let count = |server: &Server| {
        let text = std::fs::read_to_string(log(server)).expect("the stop log");
        text.lines().count()
    };
    let before = count(&server);
    let format = |server: &Server| number(server, "SELECT format FROM head");
    assert_eq!(format(&server), 5);
    server.restart(|_| ());
    assert_eq!(count(&server), before);
    // One that lacks it, as one of 0.3 after its update.
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        database.execute("UPDATE head SET format = 0", []).expect("done");
    });
    assert_eq!((count(&server), format(&server)), (before + 1, 5));
}

/// The yeses of after the update
/// go by the new rule.
#[test]
fn an_update_allows_nothing() {
    for is_old in [false, true] {
        let mut server = server(&format!("allows-{is_old}"));
        let all = |server: &Server, call: &str, days: u64| {
            server.john_confirms(call, &json!({"party": 0, "link": true}));
            let mut yes = said(&server.time(), 0, "record", true);
            (yes["scope"], yes["days"]) = ("all".into(), days.into());
            send(server, call, &yes).expect("filed");
        };
        let first = server.call(Some(JOHN), JOHNS_NUMBER);
        all(&server, &first, 60);
        server.advance(HOUR);
        let second = server.call(Some(JOHN), JOHNS_NUMBER);
        all(&server, &second, 60);
        let epoch = "SELECT count(*) FROM epoch";
        let before = number(&server, epoch);
        server.restart(|files| {
            if is_old {
                let path = files.place.join("data").join("consent.sqlite");
                let database = rusqlite::Connection::open(path).expect("the database");
                database.execute("UPDATE record SET old = 1", []).expect("done");
            }
        });
        assert_eq!(server.is_yes(&first, "record"), !is_old);
        assert!(server.is_yes(&second, "record"));
        assert_eq!(number(&server, epoch), before);
    }
}

/// The first no ended a yes, and a later yes stood before the second one.
#[test]
fn a_name_that_goes_leaves_each_no_with_its_time() {
    for how in ["erased", "somebody-else"] {
        let server = server(&format!("each-no-{how}"));
        server.john_is_known();
        let [call, other] = [(); 2].map(|()| server.call(Some(JOHN), JOHNS_NUMBER));
        for call in [&call, &other] {
            server.john_confirms(call, &json!({"party": 0, "link": true}));
        }
        server.advance(MINUTE);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        // What John said in another call was never said by somebody else.
        let where_said = if how == "erased" { &other } else { &call };
        for wait in [5 * MINUTE, 10 * MINUTE] {
            server.advance(wait);
            let no = json!({"session": where_said, "party": 0, "purpose": "record"});
            server.post("switchboard", "/v1/withdrawals", &no).expect("done");
            server.advance(30 * MINUTE);
            let mut yes = said(&server.time(), 0, "record", true);
            yes["scope"] = "all".into();
            send(&server, where_said, &yes).expect("filed");
        }
        server.advance(MINUTE);
        let agreed = || {
            let path = format!("/v1/sessions/{call}/agreed");
            server.post("recorder", &path, &json!({"purpose": "record"})).expect("told")
                ["intervals"]
                .clone()
        };
        let before = agreed();
        if how == "erased" {
            erase_john(&server);
        } else {
            let open = dispute(&server, &call, 0);
            close(&server, &open, &json!({})).expect("closed");
        }
        eprintln!("{how}: {before} {}", agreed());
        assert_eq!(agreed()[0]["until"], before[0]["until"], "{how}");
    }
}

/// The clock was ahead, and staff say that it is right now.
#[test]
fn a_restore_after_a_wrong_clock_takes_a_yes_when_staff_confirm_it() {
    let rules = format!("{RULES}[keep]\nrecord_days = 400\n");
    let mut server = Server::plain("copy-of-a-wrong-clock", &rules);
    let call = server.call(None, JANES_NUMBER);
    let before = copy(&mut server);
    server.advance(3 * DAY);
    withdraw(&server, &call, 0);
    let ahead = copy(&mut server);
    server.advance(MINUTE - 3 * DAY);
    for (copy, is_settled) in [(&ahead, false), (&before, true)] {
        server.restart(|files| files.restore(copy));
        server.advance(MINUTE);
        if !is_ready(&server) {
            server.confirm_time();
        } else if !is_settled {
            // The no is from a later time than now, so it counts as said now. The stop log has that
            // for the next copy.
            let yes = said(&server.time(), 0, "record", true);
            assert_eq!(send(&server, &call, &yes), refused(409, "said-before"));
        }
        assert_eq!(server.why(&call, "record"), ["withdrawn"]);
        server.advance(MINUTE);
        send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
    }
}

/// The lost part has the name too.
#[test]
fn the_same_name_twice_to_a_closed_server_is_no_other_story() {
    let (mut server, call) = with_john("name-twice");
    let older = copy(&mut server);
    let line = format!("/v1/sessions/{call}/parties/0");
    let name = |server: &Server| {
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    };
    name(&server);
    let good = close_beside(&mut server, &older);
    name(&server);
    name(&server);
    std::fs::write(log(&server), good).expect("written");
    let (_, stories) = release_told(&server);
    assert_eq!(stories, Value::Null);
}

/// Whatever order they come in: what was agreed gets no longer when the name goes.
#[test]
fn no_order_of_yes_and_no_makes_an_interval_longer_when_the_name_goes() {
    for parties in ["all", "one"] {
        orders(parties);
    }
}

/// His first no is older than the call. It stopped the yes of somebody else, and then he said it again.
#[test]
fn a_no_from_before_the_call_stays_when_the_name_goes() {
    let rules = RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'");
    let server = Server::with_rules("no-before-the-call", &rules);
    server.john_is_known();
    let no = |server: &Server| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        let no = json!({"session": call, "party": 0, "purpose": "record"});
        server.post("switchboard", "/v1/withdrawals", &no).expect("done");
        server.advance(MINUTE);
    };
    no(&server);
    let parties = json!({"parties": [human(Some(JOHN)), human(None)]});
    let begun = server.post("switchboard", "/v1/sessions", &parties).expect("begun");
    let call = begun["session"].as_str().expect("a name").to_owned();
    server.press(&call, 1, &json!({"record": true})).expect("filed");
    server.advance(MINUTE);
    no(&server);
    let agreed = || {
        let path = format!("/v1/sessions/{call}/agreed");
        server.post("recorder", &path, &json!({"purpose": "record"})).expect("told")["intervals"]
            .clone()
    };
    assert_eq!(agreed(), json!([]));
    erase_john(&server);
    assert_eq!(agreed(), json!([]));
}

fn orders(parties: &str) {
    let rules = RULES
        .replace("about = 'participant'", &format!("about = 'participant'\nparties = '{parties}'"));
    let mut server = Server::with_rules(&format!("orders-{parties}"), &rules);
    let plain = |time: &Value| match time.as_str() {
        Some(text) => {
            let (day, part) = text
                .trim_end_matches('Z')
                .split_once('.')
                .unwrap_or((text.trim_end_matches('Z'), ""));
            format!("{day}.{part:0<3}")
        }
        None => "9999".to_owned(),
    };
    let spans = |server: &Server, call: &str| -> Vec<(String, String)> {
        let path = format!("/v1/sessions/{call}/agreed");
        let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
        let all = told["intervals"].as_array().expect("a list").clone();
        all.iter().map(|one| (plain(&one["from"]), plain(&one["until"]))).collect()
    };
    for seed in 0..36_u64 {
        let mut random = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5DEE_CE66;
        let mut one_of = |count: u64| -> i64 {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            i64::try_from((random >> 33) % count).expect("a small one")
        };
        server.john_is_known();
        let [call, other] = [(); 2].map(|()| server.call(Some(JOHN), JOHNS_NUMBER));
        for call in [&call, &other] {
            server.john_confirms(call, &json!({"party": 0, "link": true}));
        }
        // What John said in another call was never said by somebody else.
        let other = if seed % 3 == 1 { call.clone() } else { other };
        // The second one on the call is a program.
        if parties == "one" {
            join(&server, &call, &human(None)).expect("there");
        }
        let older = (seed % 3 == 2).then(|| copy(&mut server));
        let mut done = Vec::new();
        for _ in 0..7 {
            server.advance((1 + one_of(9)) * MINUTE);
            let what = one_of(if parties == "one" { 5 } else { 4 });
            done.push(what);
            let mut yes = said(&server.time(), 0, "record", true);
            let no = |session: &str| json!({"session": session, "party": 0, "purpose": "record"});
            _ =
                match what {
                    0 => send(&server, &call, &yes),
                    1 => {
                        yes["scope"] = "all".into();
                        send(&server, &other, &yes)
                    }
                    2 => server.post("switchboard", "/v1/withdrawals", &no(&call)),
                    4 => Ok(send(&server, &call, &said(&server.time(), 2, "record", true))
                        .expect("filed")),
                    _ => server.post("switchboard", "/v1/withdrawals", &no(&other)),
                };
        }
        server.advance(MINUTE);
        let before = spans(&server, &call);
        if seed % 3 == 1 {
            let open = dispute(&server, &call, 0);
            close(&server, &open, &json!({})).expect("closed");
        }
        erase_john(&server);
        if let Some(older) = older {
            server.restart(|files| files.restore(&older));
        }
        for (from, until) in spans(&server, &call) {
            let is_in = before.iter().any(|(first, last)| *first <= from && until <= *last);
            assert!(is_in, "{parties} {seed} {done:?}: {from} to {until} is not in {before:?}");
        }
    }
}

/// Each case: the answers for all calls, and what is asked for. The last of them has ended for this
/// purpose, and by age alone nothing becomes a yes.
#[test]
fn no_answer_for_all_calls_goes_by_age_before_the_others_of_this_person() {
    let (whole, summary) = (json!({}), json!({"detail": "summary"}));
    let cases = [
        ("shorter", vec![("record", 365, &whole), ("record", 1, &whole)], "record"),
        (
            "summary",
            vec![("record", 365, &whole), ("record", 1, &whole), ("record", 365, &summary)],
            "record",
        ),
        ("source", vec![("transcribe", 365, &whole), ("record", 1, &whole)], "transcribe"),
    ];
    let rules = format!(
        "{RULES}[purpose.transcribe]\nabout = 'participant'\nfrom = 'record'\n[keep]\nrecord_days = 30\n"
    );
    for (what, answers, asked) in cases {
        let mut server = Server::plain(&format!("age-{what}"), &rules);
        server.john_is_known();
        server.confirm_time();
        let linked = |server: &Server| {
            let call = server.call(Some(JOHN), JOHNS_NUMBER);
            server.john_confirms(&call, &json!({"party": 0, "link": true}));
            call
        };
        let call = linked(&server);
        for (purpose, days, more) in answers {
            server.advance(MINUTE);
            let mut yes = said(&server.time(), 0, purpose, true);
            (yes["scope"], yes["days"]) = ("all".into(), days.into());
            yes.as_object_mut().expect("one").extend(more.as_object().expect("one").clone());
            send(&server, &call, &yes).expect("filed");
            if days == 365 && purpose == "record" && *more == whole {
                assert!(server.is_yes(&linked(&server), purpose), "it counts for a new call");
            }
        }
        let end = |server: &Server, call: &str| {
            server
                .post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({}))
                .expect("ended")
        };
        end(&server, &call);
        // What is stored for all calls stays only as long as one of these answers runs.
        for round in 0..24 {
            server.advance(20 * DAY);
            server.confirm_time();
            server.restart(|_| ());
            let later = linked(&server);
            assert!(!server.is_yes(&later, asked), "{what} {round}");
            end(&server, &later);
        }
        assert_eq!(
            number(&server, "SELECT count(*) FROM record WHERE session IS NULL"),
            0,
            "{what}"
        );
    }
}

/// Nobody asks about the call for an hour after that.
#[test]
fn a_no_by_a_clock_that_was_ahead_has_its_time_when_staff_confirm_the_clock() {
    let mut server = Server::plain("no-ahead", &format!("{RULES}[keep]\nrecord_days = 400\n"));
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let until = |server: &Server| {
        let path = format!("/v1/sessions/{call}/agreed");
        let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
        told["intervals"][0]["until"].as_str().expect("an end").to_owned()
    };
    let before = copy(&mut server);
    server.advance(22 * HOUR);
    withdraw(&server, &call, 0);
    let ahead = copy(&mut server);
    // Said again by the same clock.
    server.advance(MINUTE);
    withdraw(&server, &call, 0);
    server.advance(-22 * HOUR);
    server.confirm_time();
    server.advance(MINUTE);
    let right = server.time();
    server.advance(HOUR);
    let first = until(&server);
    assert!(first < right, "{first}");
    server.restart(|_| ());
    assert_eq!(until(&server), first);
    // The time is in the stop log too, whether the copy has the no or not.
    for copy in [&ahead, &before] {
        server.advance(30 * DAY);
        server.restart(|files| files.restore(copy));
        if !is_ready(&server) {
            server.confirm_time();
        }
        assert_eq!(until(&server), first);
    }
}

/// The first no is by a clock that is ahead, and has its time since. The yes is later than that, and
/// the closed server hears the same no once more after it.
#[test]
fn a_no_that_is_said_again_is_later_than_the_yes_before_it() {
    for how in ["ahead", "both"] {
        let mut server = Server::plain(&format!("no-again-{how}"), RULES);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        server.advance(22 * HOUR);
        withdraw(&server, &call, 0);
        let ahead = copy(&mut server);
        server.advance(MINUTE - 22 * HOUR);
        server.confirm_time();
        server.advance(MINUTE);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        assert!(server.is_yes(&call, "record"), "{how}");
        let both = copy(&mut server);
        server.advance(MINUTE);
        let good = close_beside(&mut server, if how == "both" { &both } else { &ahead });
        withdraw(&server, &call, 0);
        server.advance(MINUTE);
        release_with(&server, &good);
        assert_eq!(server.why(&call, "record"), ["withdrawn"], "{how}");
        server.advance(MINUTE);
        server.restart(|_| ());
        assert_eq!(server.why(&call, "record"), ["withdrawn"], "{how}");
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        assert!(server.is_yes(&call, "record"), "{how}: a later yes counts");
    }
}

/// One yes is enough here, and it is that of somebody else.
#[test]
fn a_no_for_all_calls_does_not_end_by_age() {
    let rules = RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'");
    let mut server = Server::plain("no-for-years", &format!("{rules}[keep]\nrecord_days = 30\n"));
    server.john_is_known();
    server.confirm_time();
    let first = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&first, &json!({"party": 0, "link": true}));
    let older = copy(&mut server);
    withdraw(&server, &first, 0);
    let end = |server: &Server, call: &str| {
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("ended")
    };
    end(&server, &first);
    let month = |server: &mut Server| {
        server.advance(30 * DAY);
        server.confirm_time();
        server.restart(|_| ());
        let parties = json!({"parties": [human(Some(JOHN)), human(None)]});
        let begun = server.post("switchboard", "/v1/sessions", &parties).expect("begun");
        let call = begun["session"].as_str().expect("a name").to_owned();
        server.press(&call, 1, &json!({"record": true})).expect("filed");
        let why = server.why(&call, "record");
        end(server, &call);
        why
    };
    for one in 0..15 {
        assert_eq!(month(&mut server), ["withdrawn"], "{one}");
    }
    // The stop log has it as long.
    server.restart(|files| files.restore(&older));
    if !is_ready(&server) {
        server.confirm_time();
    }
    assert_eq!(month(&mut server), ["withdrawn"], "in an older copy");

    // Of a contact in a backup nobody knows what came after it.
    server.john_is_known();
    server.confirm_time();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    for purpose in ["record", "share", "train"] {
        let mut yes = said(&server.time(), 0, purpose, true);
        (yes["scope"], yes["days"]) = ("all".into(), 1.into());
        if purpose == "share" {
            yes["recipient"] = "acme".into();
        }
        send(&server, &call, &yes).expect("filed");
    }
    end(&server, &call);
    // Of a line that is not surely his, only the no counts. So a yes that has ended does not take it along.
    for one in 0..15 {
        assert_eq!(month(&mut server), ["withdrawn"], "{one} after a yes");
    }
    let left = "SELECT count(*) FROM record WHERE session IS NULL";
    assert_eq!(number(&server, left), 6);
    erase_john(&server);
    assert_eq!(number(&server, left), 0);
}

/// A copy from before the call, for more than a year, and then one that has the call.
#[test]
fn a_hold_and_a_dispute_stay_in_the_stop_log_until_it_has_their_end() {
    for how in ["hold", "dispute", "ended", "closed", "all", "all-closed", "all-ahead-closed"] {
        let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
        let mut server = Server::plain(&format!("held-for-years-{how}"), &rules);
        server.john_is_known();
        server.confirm_time();
        let before = copy(&mut server);
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        let later = copy(&mut server);
        server.advance(MINUTE);
        withdraw(&server, &call, 0);
        let last = "SELECT max(number) FROM stop";
        let no = number(&server, last);
        let hold = format!("/v1/sessions/{call}/hold");
        if how == "dispute" || how == "closed" {
            let open = dispute(&server, &call, 0);
            if how == "closed" {
                close(&server, &open, &json!({"outcome": "same-person"})).expect("closed");
            }
        } else if how.starts_with("all") {
            // About all in his name, so it says nothing of the call.
            server.john_confirms(&call, &json!({"party": 0, "link": true}));
            let all = json!({"session": call, "party": 0});
            // By a clock that is ahead, which staff confirm when it is right again.
            let ahead = if how == "all-ahead-closed" { 3 * HOUR } else { 0 };
            server.advance(ahead);
            let open = server.post("website", "/v1/disputes", &all).expect("a dispute");
            if how.ends_with("closed") {
                close(&server, &open["dispute"], &json!({"outcome": "same-person"}))
                    .expect("closed");
            }
            if ahead > 0 {
                server.advance(MINUTE - ahead);
                server.confirm_time();
            }
        } else {
            server.post("staff", &hold, &json!({"by": "x", "reason": "billing"})).expect("on hold");
        }
        let on_hold = number(&server, last);
        if how == "ended" {
            server.post("staff", &format!("{hold}/end"), &json!({"by": "x"})).expect("ended");
        }
        let put_back = |server: &mut Server, copy: &_, days: i64| {
            server.advance(days * DAY);
            server.restart(|files| files.restore(copy));
            server.confirm_time();
            server.advance(HOUR);
            server.restart(|_| ());
        };
        put_back(&mut server, &before, 400);
        put_back(&mut server, &later, 8);
        // What a restore did again came from another journal. It is old when an act that was filed here
        // after it is.
        let texts =
            |at: u64| number(&server, &format!("SELECT count(act) FROM stop WHERE number = {at}"));
        assert_eq!(texts(no), 1, "{how}");
        let other = server.call(Some(JOHN), JOHNS_NUMBER);
        withdraw(&server, &other, 0);
        server.advance_and_confirm(400 * DAY);
        server.restart(|_| ());
        let path = format!("/v1/sessions/{call}/agreed");
        let agreed = server.post("recorder", &path, &json!({"purpose": "record"}));
        let is_over = how == "ended" || how.ends_with("closed");
        let texts =
            |at: u64| number(&server, &format!("SELECT count(act) FROM stop WHERE number = {at}"));
        assert_eq!(texts(no), u64::from(!is_over), "{how}");
        if how == "hold" || how == "ended" {
            assert_eq!(texts(on_hold), u64::from(!is_over), "{how}");
        }
        if is_over {
            assert_eq!(agreed, Err((404, "unknown-session".to_owned())));
        } else {
            let agreed = agreed.expect(how);
            let state = if how == "hold" { "ok" } else { "disputed" };
            assert_eq!((&agreed["state"], &agreed["held"]), (&json!(state), &json!(true)));
            let has_interval = agreed["intervals"][0]["until"].is_string();
            assert_eq!(has_interval, how == "hold", "his no is there too: {agreed}");
            assert_eq!(server.ask(&call, "record")["allow"], false);
        }
    }
}

/// The copy is from before the call, and what is filed there makes the acts before it old.
#[test]
fn a_hold_stays_in_the_stop_log_while_the_copy_lacks_its_call() {
    for is_over in [false, true] {
        let rules = format!("{RULES}[keep]\nrecord_days = 10\n");
        let mut server = Server::plain(&format!("held-elsewhere-{is_over}"), &rules);
        server.john_is_known();
        server.confirm_time();
        let before = copy(&mut server);
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        let later = copy(&mut server);
        server.advance(MINUTE);
        withdraw(&server, &call, 0);
        let last = "SELECT max(number) FROM stop";
        let no = number(&server, last);
        let hold = format!("/v1/sessions/{call}/hold");
        server.post("staff", &hold, &json!({"by": "x", "reason": "billing"})).expect("on hold");
        let on_hold = number(&server, last);
        if is_over {
            server.post("staff", &format!("{hold}/end"), &json!({"by": "x"})).expect("ended");
        }
        server.advance(HOUR);
        server.restart(|files| files.restore(&before));
        let other = server.call(Some(JOHN), JOHNS_NUMBER);
        withdraw(&server, &other, 0);
        server.advance_and_confirm(400 * DAY);
        server.restart(|_| ());
        for at in [no, on_hold] {
            let text = format!("SELECT count(act) FROM stop WHERE number = {at}");
            assert_eq!(number(&server, &text), u64::from(!is_over), "{at}, {is_over}");
        }
        server.restart(|files| files.restore(&later));
        server.confirm_time();
        let has_it =
            format!("SELECT count(*) FROM session WHERE id = '{call}' AND hold IS NOT NULL");
        assert_eq!(number(&server, &has_it), u64::from(!is_over), "{is_over}");
        if !is_over {
            assert_eq!(server.ask(&call, "record")["allow"], false);
        }
    }
}

/// A yes for all calls is lost, and with it what the dispute about its call reached. An earlier one of
/// the same person, for all calls or for one, does not take its place while the dispute is open.
#[test]
fn a_dispute_about_one_call_lets_no_yes_take_the_place_of_a_lost_one() {
    for (is_closed, is_for_all, outcome, is_in_copy) in [
        (false, true, "same-person", false),
        (false, false, "other-person", false),
        (true, true, "other-person", false),
        (true, false, "same-person", false),
        (false, true, "same-person", true),
        (false, false, "other-person", true),
        (true, true, "same-person", true),
    ] {
        let text = format!("{is_closed}-{is_for_all}-{outcome}-{is_in_copy}");
        let mut server = server(&format!("no-other-yes-{text}"));
        let [first, disputed, later] = [(); 3].map(|()| {
            let call = server.call(Some(JOHN), JOHNS_NUMBER);
            server.john_confirms(&call, &json!({"party": 0, "link": true}));
            server.advance(MINUTE);
            call
        });
        let agree = |call: &str, is_for_all: bool| {
            let mut yes = said(&server.time(), 0, "record", true);
            if is_for_all {
                yes["scope"] = "all".into();
            }
            send(&server, call, &yes).expect("filed");
            server.advance(MINUTE);
        };
        // The dispute can be older than both of these and the backup. Then it leaves the first one alone.
        let opened = is_in_copy.then(|| dispute(&server, &disputed, 0));
        server.advance(MINUTE);
        agree(if is_for_all { &first } else { &later }, is_for_all);
        assert!(server.is_yes(&later, "record"), "{text}");
        let older = copy(&mut server);
        let mut yes = said(&server.time(), 0, "record", true);
        yes["scope"] = "all".into();
        send(&server, &disputed, &yes).expect("filed");
        server.advance(MINUTE);
        let open = opened.unwrap_or_else(|| dispute(&server, &disputed, 0));
        let why = json!([{"code": "disputed", "party": 0}]);
        assert_eq!(server.ask(&later, "record")["reasons"], why, "{text}, in use");
        server.advance(MINUTE);
        if is_closed {
            let good = close_beside(&mut server, &older);
            release_with(&server, &good);
        } else {
            server.restart(|files| files.restore(&older));
        }
        assert_eq!(server.ask(&later, "record")["reasons"], why, "{text}");
        // As before the restore, a newer one does not lift it.
        server.press(&later, 0, &json!({"record": true})).expect("filed");
        assert_eq!(server.ask(&later, "record")["reasons"], why, "{text}, a newer yes");
        // It keeps nothing of the other calls.
        server.post("switchboard", &format!("/v1/sessions/{first}/end"), &json!({})).expect("over");
        let body = json!({"by": "Ann", "reason": "asked"});
        let done = server.post("staff", &format!("/v1/sessions/{first}/delete"), &body);
        assert_eq!(done.expect("done")["own_data"]["state"], "removed", "{text}");
        assert_eq!(server.ask(&later, "record")["allow"], false, "{text}");
        let calls = if outcome == "other-person" { json!([disputed]) } else { json!([]) };
        close(&server, &open, &json!({"outcome": outcome, "calls": calls})).expect("closed");
        assert_eq!(server.ask(&later, "record")["allow"], true, "{text}, closed");
    }
}

/// Each dispute about one call of a person stops what they said before a restore, also after a second one
/// and if it is opened after it. One about a call that began after it stops that call only. Nobody else is
/// stopped, and with the last one it ends.
#[test]
fn a_yes_from_before_a_restore_waits_for_each_dispute_about_one_call() {
    let mut server = server("waits-for-each");
    server.put(JANE, &json!([]));
    let call_of = |server: &Server, person: &str| {
        let call = server.call(Some(person), JOHNS_NUMBER);
        server.advance(MINUTE);
        call
    };
    let [one, other, third] = [(); 3].map(|()| call_of(&server, JOHN));
    let [his, hers] = [JOHN, JANE].map(|person| {
        let call = call_of(&server, person);
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        call
    });
    let first = dispute(&server, &one, 0);
    server.advance(MINUTE);
    let older = copy(&mut server);
    let second = dispute(&server, &other, 0);
    server.advance(MINUTE);
    assert!(server.is_yes(&his, "record"));
    let restore = |server: &mut Server| {
        server.restart(|files| files.restore(&older));
        server.advance(MINUTE);
    };
    let counts = |server: &Server| [&his, &hers].map(|call| server.is_yes(call, "record"));
    let body = json!({"outcome": "same-person"});
    restore(&mut server);
    assert_eq!(counts(&server), [false, true]);
    close(&server, &first, &body).expect("closed");
    assert_eq!(counts(&server), [false, true], "the other one is open");
    server.advance(MINUTE);
    restore(&mut server);
    assert_eq!(counts(&server), [false, true], "after one more restore");
    close(&server, &second, &body).expect("closed");
    assert_eq!(counts(&server), [true, true]);
    let later = dispute(&server, &third, 0);
    assert_eq!(counts(&server), [false, true], "opened after it");
    close(&server, &later, &body).expect("closed");
    assert_eq!(counts(&server), [true, true]);
    let new = call_of(&server, JOHN);
    dispute(&server, &new, 0);
    assert_eq!(counts(&server), [true, true], "nothing of this call can be lost");
    assert!(!server.is_yes(&new, "record"));
}

/// Without an earlier yes of the same person, what they agree to after the restore counts.
#[test]
fn a_dispute_about_one_call_leaves_what_is_said_after_a_restore() {
    let mut server = server("said-after-restore");
    let [disputed, later] = [(); 2].map(|()| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        server.advance(MINUTE);
        call
    });
    let older = copy(&mut server);
    dispute(&server, &disputed, 0);
    server.advance(MINUTE);
    server.restart(|files| files.restore(&older));
    server.advance(MINUTE);
    server.press(&later, 0, &json!({"record": true})).expect("filed");
    assert_eq!(server.ask(&later, "record")["allow"], true);
    assert_eq!(server.ask(&disputed, "record")["allow"], false);
}

#[test]
fn a_call_is_gone_when_its_time_is_over_and_not_only_after_the_sweep() {
    let server = Server::plain("past", &format!("{RULES}[keep]\nrecord_days = 10\n"));
    server.john_is_known();
    server.confirm_time();
    let [call, held, disputed] = [(); 3].map(|()| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let mut yes = said(&server.time(), 0, "record", true);
        yes["days"] = 1.into();
        send(&server, &call, &yes).expect("filed");
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("ended");
        call
    });
    let billing = json!({"by": "x", "reason": "billing"});
    server.post("staff", &format!("/v1/sessions/{held}/hold"), &billing).expect("on hold");
    dispute(&server, &disputed, 0);
    let ask = |call: &str| {
        let decision = json!({"purpose": "record", "session": call, "used_by": "x"});
        let data = json!({"purpose": "call-data", "session": call, "used_by": "x"});
        let agreed = format!("/v1/sessions/{call}/agreed");
        [
            server.post("recorder", "/v1/decisions", &decision),
            server.post("recorder", "/v1/decisions", &data),
            server.post("recorder", &agreed, &json!({"purpose": "record"})),
        ]
    };
    // The confirmation starts the daily removal, and nothing after it does.
    server.advance(11 * DAY - 2 * HOUR);
    server.confirm_time();
    assert!(ask(&call).iter().all(Result::is_ok), "{:?}", ask(&call));
    server.advance(3 * HOUR);
    for answer in ask(&call) {
        assert_eq!(answer, Err((404, "unknown-session".to_owned())));
    }
    for kept in [&held, &disputed] {
        assert!(ask(kept).iter().all(Result::is_ok), "{:?}", ask(kept));
    }
}

/// An older act of a no on a line does not say whether it was for all calls, so it can have been.
#[test]
fn a_no_that_can_be_for_all_calls_reaches_each_call_of_a_dispute() {
    for is_older in [true, false] {
        let mut server = server(&format!("older-no-{is_older}"));
        let [agreed, refused] = [true, false].map(|yes| {
            let call = server.call(Some(JOHN), JOHNS_NUMBER);
            send(&server, &call, &said(&server.time(), 0, "record", yes)).expect("filed");
            call
        });
        assert!(server.is_yes(&agreed, "record"));
        server.restart(|files| {
            let path = files.place.join("data").join("consent.sqlite");
            let database = rusqlite::Connection::open(path).expect("the database");
            let sql = "UPDATE record SET old = ?1 WHERE session = ?2";
            let done = database.execute(sql, rusqlite::params![is_older, refused]);
            assert!(done.expect("changed") > 0);
        });
        let body = json!({"session": refused, "party": 0});
        let open = server.post("website", "/v1/disputes", &body).expect("a dispute");
        close(&server, &open["dispute"], &json!({"calls": [agreed, refused]})).expect("closed");
        assert_eq!(server.is_yes(&agreed, "record"), !is_older);
    }
}

/// The older copy has not the yes for one day, so the line has a no in its place there. That no is in
/// that copy alone: when the name goes, the line keeps the first no of John all the same, and a newer
/// copy gets it.
#[test]
fn a_line_keeps_the_first_no_of_somebody_for_a_newer_copy_too() {
    let mut server = server("first-no-newer-copy");
    let call = server.call(None, JANES_NUMBER);
    let agree = |server: &Server, days: u64| {
        let mut yes = said(&server.time(), 0, "record", true);
        yes["days"] = days.into();
        send(server, &call, &yes).expect("filed");
        server.advance(MINUTE);
    };
    agree(&server, 60);
    let older = copy(&mut server);
    agree(&server, 1);
    let first_no = server.now();
    withdraw(&server, &server.call(Some(JOHN), JOHNS_NUMBER), 0);
    let newer = copy(&mut server);
    server.advance(HOUR);
    withdraw(&server, &server.call(Some(JOHN), JOHNS_NUMBER), 0);
    server.restart(|files| files.restore(&older));
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    server.advance(HOUR);
    erase_john(&server);
    server.restart(|files| files.restore(&newer));
    assert!(is_ready(&server));
    let path = format!("/v1/sessions/{call}/agreed");
    let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
    for one in told["intervals"].as_array().expect("some") {
        assert!(common::ms(&one["until"]) <= first_no + 1000, "{first_no}: {told}");
    }
}

/// The copy has Jane on the line, and staff had put John there since. What the line says for all calls
/// to the closed server is about the line too, so it counts for both of them after the release.
#[test]
fn a_no_for_all_calls_to_a_closed_server_counts_for_both_names_of_its_line() {
    for how in ["withdrawals", "evidence", "objections"] {
        let mut server = Server::plain(&format!("no-two-names-{how}"), &with_basis());
        server.john_is_known();
        server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        let items = json!([{"purpose": "record", "scope": "all"}]);
        server.john_confirms(&his, &json!({"party": 0, "link": true, "items": items}));
        let call = server.call(Some(JANE), JANES_NUMBER);
        server.advance(MINUTE);
        let older = copy(&mut server);
        let wrong = dispute(&server, &call, 0);
        let other = json!({"outcome": "other-person", "calls": [call]});
        close(&server, &wrong, &other).expect("closed");
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        server.advance(MINUTE);
        assert!(server.is_yes(&his, "record"));
        let good = close_beside(&mut server, &older);
        if how == "evidence" {
            let mut no = said(&server.time(), 0, "record", false);
            no["scope"] = "all".into();
            send(&server, &call, &no).expect("filed");
        } else {
            let body = json!({"session": call, "party": 0});
            server.post("website", &format!("/v1/{how}"), &body).expect("done");
        }
        std::fs::write(log(&server), &good).expect("written");
        let (_, stories) = release_told(&server);
        assert_eq!(stories["asked_again"], 2, "{how}: {stories}");
        assert!(!server.is_yes(&his, "record"), "{how}");
        for person in [JOHN, JANE] {
            let sql = format!("SELECT count(*) FROM objection WHERE person = '{person}'");
            assert_eq!(number(&server, &sql) > 0, how == "objections", "{how} {person}");
        }
    }
}

/// The yes is only in the newer copy, so the server that erases John cannot know what his no ended.
/// He says it before that copy was made, or after the older one is back. That one comes back with a
/// good stop log, or staff release the server with it.
#[test]
fn a_no_beside_a_yes_that_is_only_in_another_copy_stays_when_the_name_goes() {
    for (how, is_before, days) in [
        ("day", true, 1),
        ("no-before-it", true, 60),
        ("long", true, 60),
        ("after", false, 60),
        ("release", true, 60),
        ("release-after", false, 60),
    ] {
        let mut server = server(&format!("no-beside-lost-yes-{how}"));
        let call = server.call(None, JANES_NUMBER);
        let agree = |server: &Server, days: u64| {
            let mut yes = said(&server.time(), 0, "record", true);
            yes["days"] = days.into();
            send(server, &call, &yes).expect("filed");
            server.advance(MINUTE);
        };
        let stop = |server: &Server| {
            let his = server.call(Some(JOHN), JOHNS_NUMBER);
            let no = server.now();
            withdraw(server, &his, 0);
            server.advance(HOUR);
            no
        };
        agree(&server, 60);
        stop(&server);
        let older = copy(&mut server);
        if how == "no-before-it" {
            stop(&server);
        }
        agree(&server, days);
        let before = is_before.then(|| stop(&server));
        let newer = copy(&mut server);
        if is_before {
            stop(&server);
        }
        let is_released = how.starts_with("release");
        if is_released {
            let good = close_beside(&mut server, &older);
            release_with(&server, &good);
        } else {
            server.restart(|files| files.restore(&older));
        }
        let no = before.unwrap_or_else(|| stop(&server));
        stop(&server);
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        erase_john(&server);
        // A release ends what was agreed before it, so there the answers cannot show it.
        let last = no + SECOND.unsigned_abs();
        let sql = format!(
            "SELECT count(*) FROM record r JOIN event e USING (seq) WHERE r.session = '{call}'
                AND r.party = 0 AND r.purpose = 'record'
                AND e.body ->> '$.record.time' BETWEEN {no} AND {last}"
        );
        assert_eq!(number(&server, &sql), 1, "{how}");
        server.restart(|files| files.restore(&newer));
        assert!(is_ready(&server), "{how}");
        let path = format!("/v1/sessions/{call}/agreed");
        let told = server.post("recorder", &path, &json!({"purpose": "record"})).expect("told");
        let all = told["intervals"].as_array().expect("some");
        // One from before the yes is filed again too, after all that is in the copy. In doubt it ends
        // the yes.
        let has_yes = !is_released && how != "no-before-it";
        assert!(!has_yes || all.len() == 2, "{how}: {told}");
        assert!(all.iter().all(|one| common::ms(&one["until"]) <= last), "{how} {no}: {told}");
        assert!(!server.is_yes(&call, "record"), "{how}");
    }
}

/// One no is in the copy, with the time of its switchboard, and one is only in the stop log. Both
/// are on the line already when the erasure is done again.
#[test]
fn a_line_gets_no_no_twice_when_an_erasure_is_done_again() {
    let mut server = server("no-no-twice");
    let call = server.call(Some(JOHN), JANES_NUMBER);
    send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
    server.advance(MINUTE);
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let mut no = said(&server.time(), 0, "record", false);
    no["scope"] = "all".into();
    send(&server, &his, &no).expect("filed");
    let backup = copy(&mut server);
    server.advance(MINUTE);
    let later = server.call(Some(JOHN), JOHNS_NUMBER);
    withdraw(&server, &later, 0);
    erase_john(&server);
    let sql = format!(
        "SELECT count(*) FROM record WHERE session = '{call}' AND party = 0
            AND purpose = 'record' AND person IS NULL"
    );
    let count = number(&server, &sql);
    assert_eq!(count, 3, "a yes, and the first and the last no");
    server.restart(|files| files.restore(&backup));
    assert_eq!(number(&server, &sql), count);
}

/// The yes was on its way when he said no in another call. The no is one of the line then, with the
/// time at which he said it.
#[test]
fn a_no_that_stays_when_the_name_goes_keeps_its_time() {
    let server = server("no-keeps-time");
    let call = server.call(Some(JOHN), JANES_NUMBER);
    let yes = said(&server.time(), 0, "record", true);
    server.advance(5 * SECOND);
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    withdraw(&server, &his, 0);
    erase_john(&server);
    assert_eq!(send(&server, &call, &yes), refused(409, "said-before"));
    assert!(!server.is_yes(&call, "record"));
    server.advance(20 * SECOND);
    send(&server, &call, &said(&server.time(), 0, "record", true)).expect("filed");
    assert!(server.is_yes(&call, "record"));
}
