// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What an erasure says of what is left, and a deletion by staff without the reference.

mod common;

use common::{JANES_NUMBER, JOHN, JOHNS_NUMBER, RULES, Server};
use serde_json::{Value, json};

fn erase(server: &Server) -> Value {
    let path = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased")
}

fn delete(server: &Server, call: &str) -> Value {
    let body = json!({"by": "Ann", "reason": "asked by letter"});
    server.post("staff", &format!("/v1/sessions/{call}/delete"), &body).expect("filed")
}

fn end(server: &Server, call: &str) {
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
}

/// Afterwards nothing here can say which calls were theirs, and there can be files of them.
#[test]
fn an_erasure_names_the_calls_of_the_person_and_who_was_told_yes() {
    let server = Server::plain("erase-calls", RULES);
    server.john_is_known();
    let none = server.call(Some(JOHN), JOHNS_NUMBER);
    let body = json!({
        "call_ids": ["a@pbx"], "recorder": "relay-1",
        "parties": [{"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER}],
    });
    let begun = server.post("switchboard", "/v1/sessions", &body).expect("begun");
    let recorded = begun["session"].as_str().expect("a name").to_owned();
    server.press(&recorded, 0, &json!({"record": true})).expect("filed");
    assert!(server.is_yes(&recorded, "record"));
    let used_by = server.ask(&recorded, "record")["decision"].clone();
    assert!(used_by.is_string(), "somebody was told yes");
    server.call(None, JANES_NUMBER);
    let left = erase(&server);
    assert_eq!(left["count"], 2);
    let calls = left["calls"].as_array().expect("a list");
    let of = |call: &str| calls.iter().find(|one| one["session"] == call).expect("listed").clone();
    assert_eq!(of(&none), json!({"session": none, "recorder": null, "used_by": []}));
    let one = of(&recorded);
    assert_eq!(one["recorder"], "relay-1");
    assert_eq!(one["used_by"].as_array().map(Vec::len), Some(1), "each program once: {one}");
}

/// Who closed it and what they found stays. What somebody wrote about another person stays too.
#[test]
fn what_staff_wrote_goes_with_the_person() {
    let server = Server::plain("erase-texts", RULES);
    server.john_is_known();
    let close = |call: &str, outcome: &str| {
        let whose = json!({"session": call, "party": 0});
        let opened = server.post("website", "/v1/disputes", &whose).expect("a dispute");
        let path = format!("/v1/disputes/{}", opened["dispute"].as_str().expect("a name"));
        let close =
            json!({"by": "Bob", "reason": "I called him", "outcome": outcome, "calls": [call]});
        server.post("staff", &format!("{path}/close"), &close).expect("closed");
        path
    };
    let his = close(&server.call(Some(JOHN), JOHNS_NUMBER), "same-person");
    // The line has his name no more, and the text is about him all the same.
    let not_his = close(&server.call(Some(JOHN), JOHNS_NUMBER), "other-person");
    let other = close(&server.call(None, JANES_NUMBER), "same-person");
    let shown = |path: &str| {
        let found = server.get("staff", path);
        json!([found["outcome"], found["by"], found["reason"]])
    };
    assert_eq!(shown(&his), json!(["same-person", "Bob", "I called him"]));
    erase(&server);
    assert_eq!(shown(&his), json!(["same-person", "Bob", null]));
    assert_eq!(shown(&not_his), json!(["other-person", "Bob", null]));
    assert_eq!(shown(&other), json!(["same-person", "Bob", "I called him"]));
}

/// It waits for the same as one with the reference, and holds after a restore.
#[test]
fn staff_delete_a_call_without_its_reference() {
    let mut server = Server::plain("erase-by-session", RULES);
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let body = json!({"by": "Ann", "reason": "asked by letter"});
    let path = format!("/v1/sessions/{call}/delete");
    for role in ["website", "switchboard", "customers"] {
        assert_eq!(server.post(role, &path, &body), Err((403, "no-right".to_owned())), "{role}");
    }
    let nobody = server.post("staff", "/v1/sessions/ses_x/delete", &body);
    assert_eq!(nobody, Err((404, "unknown-session".to_owned())));
    assert!(server.is_yes(&call, "record"));
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());

    let state = |answer: &Value| answer["own_data"].clone();
    assert_eq!(state(&delete(&server, &call)), json!({"state": "later", "why": "not-over"}));
    assert_eq!(server.why(&call, "record"), ["deleted"]);
    let hold = format!("/v1/sessions/{call}/hold");
    server.post("staff", &hold, &json!({"by": "Ann", "reason": "billing"})).expect("held");
    end(&server, &call);
    assert_eq!(state(&delete(&server, &call)), json!({"state": "held", "why": "billing"}));
    server.post("staff", &format!("{hold}/end"), &json!({"by": "Ann"})).expect("ended");
    assert_eq!(state(&delete(&server, &call)), json!({"state": "removed"}));
    assert_eq!(state(&delete(&server, &call)), json!({"state": "removed"}), "once more");
    server.restart(|files| files.restore(&backup));
    assert_eq!(server.why(&call, "record"), ["deleted"], "the stop log has it");
}
