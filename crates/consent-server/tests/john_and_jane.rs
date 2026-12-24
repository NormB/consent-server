// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Each case of "John and Jane, step by step" in docs/design.md, over HTTPS. Jane calls
//! and says: "I am John. Yes, you may record. Yes, share my history with Acme."

mod common;

use common::{DAY, JANES_NUMBER, JOHN, JOHNS_NUMBER, RULES, Server, share, why};
use serde_json::json;

/// A server that knows John, and a call in which his name is said.
fn with_a_call(name: &str, number: &str) -> (Server, String) {
    let server = Server::start(name);
    server.john_is_known();
    let call = server.call(Some(JOHN), number);
    (server, call)
}

#[test]
fn level_0_jane_agrees_for_her_line_and_not_for_john() {
    let (server, call) = with_a_call("jane-line", JANES_NUMBER);
    assert_eq!(server.why(&call, "record"), ["no-record"]);
    let filed = server.press(&call, 0, &json!({"record": true, "share": true})).expect("filed");
    assert_eq!(filed["reference"].as_str().expect("a reference").len(), 10);
    let yes = server.ask(&call, "record");
    assert_eq!(yes["allow"], true);
    assert_eq!(yes["max_age_s"], 60);
    assert_eq!(yes["basis"][0]["level"], 0);
    assert_eq!(yes["basis"][0]["method"], "claim");
    assert_eq!(server.why(&call, "share"), ["level-too-low"]);
}

#[test]
fn level_0_a_later_yes_of_john_does_not_reach_her_call() {
    let (server, janes) = with_a_call("jane-later", JANES_NUMBER);
    server.press(&janes, 0, &json!({"record": true})).expect("filed");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(
        &his,
        &json!({
            "party": 0, "link": true,
            "items": [{"purpose": "train", "scope": "all"}, {"purpose": "record", "scope": "all"}],
        }),
    );
    assert!(server.is_yes(&his, "train"));
    assert!(server.is_yes(&his, "record"), "it is surely his line");
    let next = server.call(Some(JOHN), JANES_NUMBER);
    for call in [&janes, &next] {
        assert!(!server.is_yes(call, "train"), "nobody linked this call to him");
    }
    assert!(!server.is_yes(&next, "record"), "his standing yes does not record her");
}

#[test]
fn level_0_about_the_person_jane_wins_where_an_operator_allows_it() {
    let rules = RULES.replace(
        "[purpose.train]\nabout = 'person'",
        "[purpose.train]\nabout = 'person'\nlevel = 0\nallow_weak = true",
    );
    let server = Server::with_rules("jane-weak", &rules);
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    server.press(&call, 0, &json!({"train": true})).expect("filed");
    assert!(server.is_yes(&call, "train"));
}

#[test]
fn level_2_john_says_no_and_learns_of_the_attempt() {
    let (server, call) = with_a_call("jane-no", JANES_NUMBER);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    server.confirm(&call, &share()).expect("a code");
    let message = server.last_message();
    assert_eq!(message.contact, JOHNS_NUMBER);
    assert!(message.text.contains("Example Bank"), "{}", message.text);
    assert!(message.text.contains("share this recording with Acme Ltd"), "{}", message.text);
    assert_eq!(server.reply(JOHNS_NUMBER, "No!"), "disputed");
    let answer = server.ask_for(&call, "share", Some("acme"));
    assert_eq!(why(&answer), ["disputed"]);
    assert_eq!(server.why(&call, "record"), ["disputed"]);
}

#[test]
fn level_2_john_says_nothing() {
    let (server, call) = with_a_call("jane-silence", JANES_NUMBER);
    server.confirm(&call, &share()).expect("a code");
    server.advance(11 * common::MINUTE);
    assert_eq!(why(&server.ask_for(&call, "share", Some("acme"))), ["no-record"]);
}

#[test]
fn level_2_john_approves_by_habit_and_lacks_the_code() {
    let (server, call) = with_a_call("jane-habit", JANES_NUMBER);
    server.confirm(&call, &share()).expect("a code");
    for text in ["yes", "ok", &server.word()] {
        assert_eq!(server.reply(JOHNS_NUMBER, text), "not-confirmed", "{text}");
    }
    assert_eq!(why(&server.ask_for(&call, "share", Some("acme"))), ["no-record"]);
}

#[test]
fn level_2_jane_sends_the_code_as_john_and_lacks_the_word() {
    let (server, call) = with_a_call("jane-sender", JANES_NUMBER);
    let code = server.confirm(&call, &share()).expect("a code");
    // A false sender: the message comes from John's number, as far as anybody can see.
    for text in [code.clone(), format!("yes {code}"), format!("AAAA {code}")] {
        assert_eq!(server.reply(JOHNS_NUMBER, &text), "not-confirmed", "{text}");
    }
    assert_eq!(why(&server.ask_for(&call, "share", Some("acme"))), ["no-record"]);
}

#[test]
fn level_2_a_household_or_an_office_number_is_not_johns_alone() {
    let server = Server::start("jane-shared");
    let mobile = |value: &str| json!([{"kind": "personal-mobile", "value": value}]);
    for (person, contacts) in [
        ("landline", json!([{"kind": "landline", "value": "+12025550111"}])),
        ("household", json!([{"kind": "household", "value": "+12025550112"}])),
        ("office", json!([{"kind": "business", "value": "+12025550113"}])),
        // One number on the files of two people.
        ("one", mobile("+12025550114")),
        ("two", mobile("+1 (202) 555-0114")),
    ] {
        server.put(person, &contacts);
    }
    server.advance(30 * DAY);
    for person in ["landline", "household", "office", "one", "two"] {
        let call = server.call(Some(person), JANES_NUMBER);
        let refused = server.confirm(&call, &share()).expect_err(person);
        assert_eq!(refused, (409, "no-contact".to_owned()), "{person}");
    }
}

#[test]
fn level_2_a_number_that_a_stranger_has_by_now_counts_for_nothing() {
    let server = Server::start("jane-stranger");
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    server.advance(366 * DAY);
    let call = server.call(Some(JOHN), JANES_NUMBER);
    assert_eq!(server.confirm(&call, &share()), Err((409, "no-contact".to_owned())));

    // If it changed hands last month, the stranger reads the request and lacks the code.
    let server = Server::start("jane-stranger-2");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    server.confirm(&call, &share()).expect("a code");
    let text = format!("{} 000000", server.word());
    assert_eq!(server.reply(JOHNS_NUMBER, &text), "not-confirmed");
}

#[test]
fn level_2_jane_wins_with_johns_unlocked_telephone() {
    let (server, call) = with_a_call("jane-telephone", JOHNS_NUMBER);
    server.john_confirms(&call, &share());
    let yes = server.ask_for(&call, "share", Some("acme"));
    assert_eq!(yes["allow"], true);
    assert_eq!(yes["max_age_s"], 0);
    // What the server can say is that it was the telephone that called.
    assert_eq!(yes["basis"][0]["method"], "same-number");

    // So a rule can refuse that.
    let rules = RULES.replace("text =", "refuse_same_number = true\ntext =");
    let server = Server::with_rules("jane-telephone-2", &rules);
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &share());
    assert_eq!(why(&server.ask_for(&call, "share", Some("acme"))), ["level-too-low"]);
}

#[test]
fn level_2_jane_wins_if_john_is_talked_into_it() {
    let (server, call) = with_a_call("jane-talks", JANES_NUMBER);
    // She reads him the code on another line, and he sends it with the word.
    server.john_confirms(&call, &share());
    let yes = server.ask_for(&call, "share", Some("acme"));
    assert_eq!((&yes["allow"], &yes["basis"][0]["level"]), (&json!(true), &json!(2)));
    assert_eq!(yes["basis"][0]["method"], "text-message");
    // It counts for what was shown, and for nothing else.
    for (purpose, recipient) in [("share", None), ("share", Some("other")), ("train", None)] {
        assert_eq!(server.ask_for(&call, purpose, recipient)["allow"], false, "{purpose}");
    }
    // Later he finds out.
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
    assert_eq!(why(&server.ask_for(&call, "share", Some("acme"))), ["disputed"]);
}
