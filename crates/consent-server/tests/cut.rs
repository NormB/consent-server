// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The power goes in the middle of a request. The stop log has the first acts of it then, and the
//! database nothing. Whoever sent it got no answer, and sends it again. `common/cut.rs` does that here
//! for each request and each number of acts.

mod common;

use std::collections::BTreeSet;

use common::cut::Cuts;
use common::{DAY, JANES_NUMBER, JOHN, JOHNS_NUMBER, MINUTE, RULES, Server};
use serde_json::{Value, json};

const JANE: &str = "per_jane";

/// The requests that write two acts or more. One that is new here has to be in this file too.
const WITH_MORE: [&str; 9] = [
    "DELETE /v1/people/ID",
    "POST /v1/disputes/ID/close",
    "POST /v1/objections",
    "POST /v1/replies",
    "POST /v1/sessions/ID/evidence",
    "POST /v1/sessions/ID/parties",
    "POST /v1/sessions/ID/parties/ID",
    "POST /v1/withdrawals",
    "PUT /v1/people/ID",
];

fn server(name: &str) -> Server {
    let rules = format!(
        "{RULES}[purpose.call-data]\nabout = 'participant'\n[basis.fraud]\n\
         lawful_basis = 'legitimate_interests'\nfields = ['from']\ndays = 90\n\
         document = 'assessment 1'\nresponsible = 'role:security'\nreview = 2027-12-31\n"
    );
    let mut server = Server::plain(name, &rules);
    // A yes, a dispute of it, and the end of that: the first of the two others knows none of them.
    server.cuts = Some(Cuts::from_so_many(2));
    server.john_is_known();
    server
}

/// A call in which John confirms that it is him. There are only so many messages in a day.
fn johns(server: &Server) -> String {
    server.advance(DAY);
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    call
}

/// Somebody presses a key. What is in `more` goes beside it. A yes can be refused.
fn press(server: &Server, call: &str, answers: &Value, more: &Value) -> common::Outcome {
    server.wait_before(answers);
    let mut body = json!({
        "party": 0, "answers": answers, "by": "key-press", "at": server.time(),
        "prompt": {"id": "record-en", "version": 3, "language": "en"},
    });
    body.as_object_mut().expect("one").extend(more.as_object().expect("one").clone());
    server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body)
}

fn dispute(server: &Server, body: &Value) -> String {
    let opened = server.post("website", "/v1/disputes", body).expect("opened");
    opened["dispute"].as_str().expect("a name").to_owned()
}

fn close(server: &Server, dispute: &str, more: &Value) {
    let mut body = json!({"by": "A. Clerk", "reason": "asked"});
    body.as_object_mut().expect("one").extend(more.as_object().expect("one").clone());
    server.post("staff", &format!("/v1/disputes/{dispute}/close"), &body).expect("closed");
}

fn mobile(number: &str) -> Value {
    json!([{"kind": "personal-mobile", "value": number}])
}

/// What people say, and what staff do with it.
fn on_an_open_server() -> BTreeSet<String> {
    let server = server("cut-open");
    server.put(JANE, &mobile(JANES_NUMBER));
    server.advance(8 * DAY);
    let (yes, all) = (json!({"record": true}), json!({"scope": "all"}));

    // A yes for all calls, a second call, and then one for less that is refused.
    let first = johns(&server);
    press(&server, &first, &yes, &all).expect("filed");
    let second = johns(&server);
    assert!(server.is_yes(&second, "record"));
    let less = json!({"scope": "all", "detail": "summary", "prompt": null});
    press(&server, &second, &yes, &less).expect_err("nobody says what the text was");

    // Somebody else was on his line, and agreed to a summary there.
    let call = johns(&server);
    press(&server, &call, &yes, &json!({"detail": "summary"})).expect("filed");
    let opened = dispute(&server, &json!({"session": call, "party": 0}));
    close(&server, &opened, &json!({"outcome": "other-person", "calls": [call]}));

    // A no to two things, and one to everything, in one call and in all of them.
    let noes = json!({"record": false, "call-data": false});
    for more in [json!({}), all] {
        press(&server, &johns(&server), &noes, &more).expect("filed");
    }
    let call = johns(&server);
    let line = json!({"session": call, "party": 0});
    server.post("website", "/v1/withdrawals", &line).expect("done");
    server.post("website", "/v1/objections", &line).expect("done");
    let path = format!("/v1/sessions/{call}/parties");
    let hers = json!({"kind": "human", "taken_for": JANE, "number": JANES_NUMBER});
    server.post("switchboard", &path, &hers).expect("joined");
    let nobodys = server.call(None, JANES_NUMBER);
    let named = json!({"taken_for": JANE, "child": true});
    let path = format!("/v1/sessions/{nobodys}/parties/0");
    server.post("switchboard", &path, &named).expect("named");
    let reference = json!({"session": nobodys, "party": 0, "about": nobodys});
    let opened = dispute(&server, &reference);
    close(&server, &opened, &json!({"outcome": "same-person"}));

    // One number goes and another one comes. Both of them have a STOP, and Jane has the first one too.
    server.put(JANE, &mobile(JOHNS_NUMBER));
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    server.put(JOHN, &mobile("+12025550177"));
    server.put(JOHN, &mobile(JOHNS_NUMBER));
    for person in [JOHN, JANE] {
        let path = format!("/v1/people/{person}");
        server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    }

    // John is on file anew, gets a question, and says that it was not him. Then he gets two, and says it
    // once.
    server.john_is_known();
    let asked = || {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.confirm(&call, &json!({"party": 0, "link": true})).expect("asked");
    };
    asked();
    assert_eq!(server.reply(JOHNS_NUMBER, &format!("NO {}", server.word())), "disputed");
    server.advance(DAY);
    asked();
    asked();
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
    kinds(&server)
}

/// A release took John off file. Two lines wait for him, and a NO came from his number.
fn after_two_stories() -> BTreeSet<String> {
    let mut server = server("cut-stories");
    let hers = server.call(None, JANES_NUMBER);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    let path = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    server.put(JOHN, &mobile(JOHNS_NUMBER));
    let log = server.files.place.join("stop-log").join("stops.log");
    let good = std::fs::read(&log).expect("the stop log");
    server.restart(|files| {
        files.restore(&older);
        std::fs::write(&log, "1 - x y\n").expect("written");
    });
    let his = json!({"taken_for": JOHN});
    let line = |call: &str| format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line(&hers), &his).expect("named");
    std::fs::write(&log, good).expect("written");
    server.open(&json!({"by": "A. Clerk", "reason": "looked at it"})).expect("released");
    for _ in 0..2 {
        let call = server.call(None, JOHNS_NUMBER);
        server.post("switchboard", &line(&call), &his).expect_err("he is off file");
    }
    server.advance(MINUTE);
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "kept");
    server.put(JOHN, &mobile(JOHNS_NUMBER));
    kinds(&server)
}

fn kinds(server: &Server) -> BTreeSet<String> {
    let cuts = server.cuts.as_ref().expect("they are there").lock().expect("no panic");
    cuts.counts.keys().cloned().collect()
}

#[test]
fn a_request_that_is_cut_off_and_comes_again_allows_no_more_and_loses_no_no() {
    let mut kinds = on_an_open_server();
    kinds.extend(after_two_stories());
    assert_eq!(kinds, WITH_MORE.map(ToOwned::to_owned).into());
}
