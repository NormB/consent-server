// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! A report of a new call that is sent twice, because the first answer was lost.

mod common;

use common::{DAY, JOHN, JOHNS_NUMBER, MINUTE, Outcome, RULES, SECOND, Server};
use serde_json::{Value, json};

const KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
const CALL_ID: &str = "3c26@pbx.example";

fn report() -> Value {
    json!({
        "key": KEY, "call_ids": [CALL_ID], "recorder": "relay-1",
        "parties": [{"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER}, {"kind": "human"}],
    })
}

fn server(name: &str) -> Server {
    let server = Server::plain(name, RULES);
    server.john_is_known();
    server
}

fn begin(server: &Server, report: &Value) -> Outcome {
    server.post("switchboard", "/v1/sessions", report)
}

fn used() -> Outcome {
    Err((409, "key-used".to_owned()))
}

/// The Call-IDs that the recorder gets.
fn listed(server: &Server) -> Vec<Value> {
    let found = server.get("recorder", "/v1/recordings?recorder=relay-1");
    let found = found["recordings"].as_array().expect("a list").clone();
    found.iter().flat_map(|one| one["call_ids"].as_array().expect("some").clone()).collect()
}

/// Also after the reads of a recorder and the question of its gate. The order of the members says nothing.
#[test]
fn the_same_report_with_its_key_is_the_same_call() {
    let server = server("key-same");
    let first = begin(&server, &report()).expect("begun");
    assert_eq!(first["already"], Value::Null);
    let call = first["session"].as_str().expect("a name");
    assert!(!server.is_yes(call, "record"));
    server
        .post("recorder", &format!("/v1/sessions/{call}/agreed"), &json!({"purpose": "record"}))
        .expect("told");
    assert_eq!(listed(&server), [CALL_ID]);
    server.advance(50 * SECOND);
    let other_order = format!(
        r#"{{"parties": [{{"number": "{JOHNS_NUMBER}", "taken_for": "{JOHN}", "kind": "human"}},
            {{"kind": "human"}}], "recorder": "relay-1", "call_ids": ["{CALL_ID}"], "key": "{KEY}"}}"#
    );
    let (status, again) = server.post_text("switchboard", "/v1/sessions", &other_order);
    assert_eq!((status, &again["already"]), (200, &json!(true)), "{again}");
    assert_eq!((&again["session"], &again["began"]), (&first["session"], &first["began"]));
    assert_eq!(listed(&server), [CALL_ID], "it is one call, so it can be recorded");
}

/// What shows that somebody has the first answer, also if it is refused, and each other way in which it
/// is not the same report. With a new key it is the case of two sessions with one Call-ID.
#[test]
fn a_key_that_was_used_begins_no_call_and_joins_none() {
    for way in [
        "late",
        "ended",
        "answer",
        "refused",
        "left",
        "joined",
        "confirmation",
        "withdrawal",
        "objection",
        "dispute",
        "hold",
        "signed",
        "asks",
        "report",
        "recorder",
        "deleted",
        "erased",
        "restored",
    ] {
        let mut server = server(&format!("key-{way}"));
        let first = begin(&server, &report()).expect("begun");
        let call = first["session"].as_str().expect("a name").to_owned();
        let path = |what: &str| format!("/v1/sessions/{call}/{what}");
        let whose = json!({"session": call, "party": 0});
        let mut again = report();
        match way {
            "late" => server.advance(MINUTE + SECOND),
            "ended" => _ = server.post("switchboard", &path("end"), &json!({})).expect("over"),
            "answer" => _ = server.press(&call, 0, &json!({"record": true})).expect("filed"),
            // Nothing of it is right, but it had the name.
            "refused" => {
                let done =
                    server.post("switchboard", &path("parties/7"), &json!({"kind": "human"}));
                assert!(done.is_err(), "{done:?}");
            }
            "left" => {
                _ = server.post("switchboard", &path("parties/1/left"), &json!({})).expect("gone");
            }
            "joined" => {
                let done = server.post("switchboard", &path("parties"), &json!({"kind": "human"}));
                done.expect("joined");
            }
            "confirmation" => {
                _ = server.post("switchboard", &path("confirmations"), &json!({"party": 1}));
            }
            "withdrawal" => _ = server.post("website", "/v1/withdrawals", &whose).expect("done"),
            "objection" => _ = server.post("website", "/v1/objections", &whose),
            "dispute" => _ = server.post("website", "/v1/disputes", &whose),
            "hold" => {
                let body = json!({"by": "x", "reason": "legal-hold"});
                server.post("staff", &path("hold"), &body).expect("held");
            }
            "signed" => {
                _ = server.post("switchboard", &path("signed-number"), &json!({"party": 0}));
            }
            "asks" => {
                let name = path("confirmations/con_x");
                _ = server.send("switchboard", "GET", &name, &Value::Null).expect_err("unknown");
            }
            "report" => again["parties"][1]["kind"] = "machine".into(),
            "recorder" => again["recorder"] = "relay-2".into(),
            "deleted" => {
                let yes = server.press(&call, 0, &json!({"record": true})).expect("filed");
                let body = json!({
                    "reference": yes["reference"], "call_date": &server.time()[..10], "delete": true,
                });
                server.post("website", "/v1/withdrawals", &body).expect("deleted");
            }
            "erased" => {
                let john = format!("/v1/people/{JOHN}");
                server.send("customers", "DELETE", &john, &Value::Null).expect("erased");
                server.john_is_known();
            }
            _ => {
                server.stop();
                let copy = server.files.back_up();
                server.restart(|_| ());
                // Something of which the copy knows nothing.
                let other = server.call(None, JOHNS_NUMBER);
                let body = json!({"session": other, "party": 0});
                server.post("website", "/v1/withdrawals", &body).expect("done");
                server.restart(|files| files.restore(&copy));
            }
        }
        assert_eq!(begin(&server, &again), used(), "{way}");
        // A new key is a new call, and nobody records either as long as both go on.
        let mut new = report();
        new["key"] = KEY.replace("2b", "2c").into();
        let other = begin(&server, &new).expect("begun");
        assert_ne!(other["session"], first["session"], "{way}");
        if !matches!(way, "ended" | "deleted" | "late" | "erased") {
            assert!(listed(&server).is_empty(), "{way}: {:?}", listed(&server));
        }
    }
}

/// Whoever calls chooses the Call-ID. And a report without one is found by no recorder.
#[test]
fn a_key_is_long_and_not_made_from_the_call_id() {
    let server = server("key-bad");
    for (key, call_ids) in [
        ("short", json!([CALL_ID])),
        ("with a space and long enough", json!([CALL_ID])),
        (KEY, json!([])),
        (KEY, json!([KEY])),
        (KEY, json!([format!("{KEY}@pbx.example")])),
        (KEY, json!(["28aed2a6abf7@pbx.example"])),
    ] {
        let mut wrong = report();
        (wrong["key"], wrong["call_ids"]) = (key.into(), call_ids);
        assert_eq!(begin(&server, &wrong), Err((400, "bad-key".to_owned())), "{wrong}");
    }
    // What was refused has used no key.
    begin(&server, &report()).expect("begun");
}

/// The codes stay for a day, also when the call is over, and then they go.
#[test]
fn the_codes_of_a_key_go_after_a_day() {
    let mut server = server("key-day");
    let first = begin(&server, &report()).expect("begun");
    let path = server.files.place.join("data").join("consent.sqlite");
    let count = |sql: &str| -> u64 {
        let database = rusqlite::Connection::open(&path).expect("the database");
        database.query_row(sql, [], |row| row.get(0)).expect("a number")
    };
    let keys = "SELECT count(*) FROM session WHERE key IS NOT NULL";
    assert_eq!(count(keys), 1);
    let plain = format!("SELECT count(*) FROM session WHERE key || report LIKE '%{KEY}%'");
    assert_eq!(count(&plain), 0, "only a code over it is there");
    let end = format!("/v1/sessions/{}/end", first["session"].as_str().expect("a name"));
    server.post("switchboard", &end, &json!({})).expect("over");
    server.restart(|_| ());
    assert_eq!(count(keys), 1);
    server.advance(DAY + MINUTE);
    server.restart(|_| ());
    let start = std::time::Instant::now();
    while count(keys) > 0 {
        assert!(start.elapsed() < std::time::Duration::from_secs(30), "the key is still there");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}
