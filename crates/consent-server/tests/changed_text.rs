// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Somebody changes a signed text in the database while the server runs, after the server has read it
//! and found it good. It is refused as if the server had never seen it.

mod common;

use common::{HOUR, JANES_NUMBER, Outcome, Server, receipts};
use serde_json::{Value, json};

fn database(server: &Server) -> rusqlite::Connection {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    database.busy_timeout(std::time::Duration::from_secs(10)).expect("a time");
    database
}

fn texts(server: &Server, table: &str) -> Vec<(u64, String)> {
    let sql = format!("SELECT seq, e.signed FROM {table} r JOIN event e USING (seq) ORDER BY seq");
    let database = database(server);
    let mut found = database.prepare(&sql).expect("a question");
    let rows = found.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).expect("an answer");
    rows.collect::<Result<_, _>>().expect("the texts")
}

fn set(server: &Server, seq: u64, text: &str) {
    let sql = "UPDATE event SET signed = ?1 WHERE seq = ?2";
    let done = database(server).execute(sql, rusqlite::params![text, seq]).expect("changed");
    assert_eq!(done, 1);
}

/// What somebody can make of a good text, if they know another good one.
fn changed(good: &str, other: &str) -> Vec<(&'static str, String)> {
    let parts: Vec<&str> = good.split('.').collect();
    let others: Vec<&str> = other.split('.').collect();
    let [header, payload, signature] = parts[..] else { panic!("three parts") };
    let turned = |text: &str| {
        let place = text.len() / 2;
        let new = if text.as_bytes()[place] == b'A' { 'B' } else { 'A' };
        format!("{}{new}{}", &text[..place], &text[place + 1..])
    };
    vec![
        ("the text", format!("{header}.{}.{signature}", turned(payload))),
        ("the signature", format!("{header}.{payload}.{}", turned(signature))),
        ("the text of another one", format!("{header}.{}.{signature}", others[1])),
        ("the signature of another one", format!("{header}.{payload}.{}", others[2])),
        ("another good one", other.to_owned()),
        ("no signature", format!("{header}.{payload}.")),
        ("the header", format!("{}.{payload}.{signature}", turned(header))),
        ("nothing", String::new()),
    ]
}

fn ask(server: &Server, call: &str, what: &str) -> Outcome {
    if what == "decisions" {
        let body = json!({"purpose": "record", "session": call, "used_by": "x"});
        server.post("recorder", "/v1/decisions", &body)
    } else {
        let path = format!("/v1/sessions/{call}/agreed");
        server.post("recorder", &path, &json!({"purpose": "record"}))
    }
}

fn agree(server: &Server) -> (String, String) {
    let call = server.call(None, JANES_NUMBER);
    let filed = server.press(&call, 0, &json!({"record": true})).expect("filed");
    (call, filed["reference"].as_str().expect("a reference").to_owned())
}

#[test]
fn a_record_that_is_changed_under_the_server_gives_no_answer() {
    let server = Server::start("changed-record");
    let (call, _) = agree(&server);
    let (other, _) = agree(&server);
    let good = texts(&server, "record");
    assert_eq!(good.len(), 2);
    let failed: Outcome = Err((500, "storage-failed".to_owned()));
    for round in 0..2 {
        for (what, text) in changed(&good[0].1, &good[1].1) {
            // Both are known as good.
            for _ in 0..2 {
                assert!(
                    server.is_yes(&call, "record") && server.is_yes(&other, "record"),
                    "{what}"
                );
            }
            set(&server, good[0].0, &text);
            // The second time it could be known as well.
            for _ in 0..3 {
                for question in ["decisions", "agreed"] {
                    assert_eq!(ask(&server, &call, question), failed, "{round} {what} {question}");
                }
                assert!(server.is_yes(&other, "record"), "{what}: another call is as it was");
            }
            set(&server, good[0].0, &good[0].1);
        }
    }
    assert!(server.is_yes(&call, "record"));
}

/// A receipt is the proof that is left after a deletion, and is made from good records only.
#[test]
fn a_receipt_is_of_good_texts_only() {
    let server = Server::start("changed-receipt");
    let delete = |reference: &str| {
        let day = &server.time()[..10];
        let body = json!({"reference": reference, "call_date": day, "delete": true});
        server.post("website", "/v1/withdrawals", &body).expect("done")
    };
    let end = |call: &str| {
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    };
    let (call, reference) = agree(&server);
    let (other, others) = agree(&server);
    // The record of this one is changed before its deletion.
    let (third, thirds) = agree(&server);
    for call in [&call, &other, &third] {
        assert!(server.is_yes(call, "record"));
        end(call);
    }
    let records = texts(&server, "record");
    let (_, wrong) = changed(&records[2].1, &records[0].1).remove(1);
    set(&server, records[2].0, &wrong);
    for reference in [&reference, &others, &thirds] {
        delete(reference);
    }
    assert_eq!(receipts(&server, "reference", &thirds), Vec::<Value>::new());

    let good = texts(&server, "receipt");
    assert_eq!(good.len(), 2);
    let find = || {
        let body = json!({"call_date": &server.time()[..10], "reference": reference});
        server.post("staff", "/v1/receipts", &body)
    };
    let found = find().expect("an answer");
    assert_eq!(found["receipts"].as_array().map(Vec::len), Some(1), "{found}");
    let failed: Outcome = Err((500, "storage-failed".to_owned()));
    for (what, text) in changed(&good[0].1, &good[1].1) {
        assert_eq!(find().as_ref(), Ok(&found), "{what}");
        set(&server, good[0].0, &text);
        for _ in 0..3 {
            if what == "another good one" {
                // It is signed by this server, and the codes in it are of another call.
                assert_eq!(find().expect("an answer")["receipts"], json!([]), "{what}");
            } else {
                assert_eq!(find(), failed, "{what}");
            }
        }
        set(&server, good[0].0, &good[0].1);
    }
    server.advance(HOUR);
}
