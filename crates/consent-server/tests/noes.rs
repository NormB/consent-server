// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Whom a no reaches, and what it outlives: a wrong name, a restore, an erasure, a deletion, and
//! whatever else is wrong with the request.

mod common;

use std::path::PathBuf;

use common::{DAY, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, MINUTE, Outcome, RULES, SECOND, Server};
use serde_json::{Value, json};

const JANE: &str = "per_jane";

fn yes() -> Value {
    json!({"record": true})
}

fn human(name: Option<&str>) -> Value {
    json!({"kind": "human", "taken_for": name})
}

/// A server for which one yes is enough, and that knows John.
fn server(name: &str) -> Server {
    let rules = RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'");
    let server = Server::plain(name, &rules);
    server.john_is_known();
    server
}

fn stop(server: &Server, call: &str, party: usize) {
    let done = server.post("website", "/v1/withdrawals", &json!({"session": call, "party": party}));
    assert_eq!(done.expect("done")["second_copy"], true);
}

/// In a call of their own somebody takes back everything.
fn stop_all(server: &Server, person: &str) -> String {
    let call = server.call(Some(person), JOHNS_NUMBER);
    stop(server, &call, 0);
    call
}

fn agreed(server: &Server, parties: &Value) -> String {
    let call = server.call_of(parties);
    server.press(&call, 0, &yes()).expect("filed");
    call
}

fn answer(server: &Server, call: &str, party: usize, answers: &Value, scope: &str) -> Outcome {
    server.wait_before(answers);
    let body = json!({
        "party": party, "answers": answers, "by": "key-press", "at": server.time(),
        "prompt": {"id": "record-en", "version": 3, "language": "en"}, "scope": scope,
    });
    server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body)
}

fn take_for(server: &Server, call: &str, party: usize, person: &str) -> Outcome {
    let path = format!("/v1/sessions/{call}/parties/{party}");
    server.post("switchboard", &path, &json!({"taken_for": person}))
}

fn erase(server: &Server, person: &str) -> Outcome {
    server.send("customers", "DELETE", &format!("/v1/people/{person}"), &Value::Null)
}

fn dispute(server: &Server, call: &str, party: usize) -> String {
    let body = json!({"session": call, "party": party});
    let opened = server.post("website", "/v1/disputes", &body).expect("a dispute");
    format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"))
}

fn close(server: &Server, dispute: &str, more: &Value) -> Outcome {
    let mut body = json!({"by": "A. Clerk", "reason": "asked", "outcome": "other-person"});
    body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
    server.post("staff", dispute, &body)
}

fn copy(server: &mut Server) -> PathBuf {
    server.stop();
    let copy = server.files.back_up();
    server.restart(|_| ());
    copy
}

fn restore(server: &mut Server, copy: &std::path::Path) {
    server.restart(|files| files.restore(copy));
}

fn sql(server: &Server, sql: &str) -> usize {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    database.execute(sql, []).expect("done")
}

fn number(server: &Server, sql: &str) -> u64 {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    database.query_row(sql, [], |row| row.get(0)).expect("a number")
}

fn refused(code: &str, status: u16) -> Outcome {
    Err((status, code.to_owned()))
}

/// She has no contact, so nothing but her no is in the stop log.
#[test]
fn after_a_restore_a_name_that_only_a_stop_has_still_reaches_the_line() {
    let mut server = server("only-a-stop");
    let [joined, named] = [(); 2].map(|()| agreed(&server, &json!([human(None)])));
    let backup = copy(&mut server);
    server.put(JANE, &json!([]));
    stop_all(&server, JANE);
    restore(&mut server, &backup);
    assert!(server.is_yes(&joined, "record") && server.is_yes(&named, "record"));
    // Her file is missing, and that is still said.
    let path = format!("/v1/sessions/{joined}/parties");
    let answer = server.post("switchboard", &path, &human(Some(JANE)));
    assert_eq!(answer, refused("unknown-person", 404));
    assert_eq!(take_for(&server, &named, 0, JANE), refused("unknown-person", 404));
    for call in [&joined, &named] {
        assert_eq!(server.why(call, "record"), ["withdrawn"]);
    }
}

/// The name of a member of staff without a login reaches no other call, and this one all the same.
#[test]
fn a_no_to_one_call_reaches_each_line_with_that_name() {
    let server = server("one-call");
    let staff = json!({"contacts": [], "staff": true});
    server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("a person");
    for name in [JOHN, "clerk"] {
        for scope in ["this", "all"] {
            let elsewhere = agreed(&server, &json!([human(Some("clerk"))]));
            let call = agreed(&server, &json!([human(None), human(Some(name))]));
            answer(&server, &call, 1, &json!({"record": false}), scope).expect("filed");
            answer(&server, &call, 1, &yes(), "this").expect("filed");
            assert!(server.is_yes(&call, "record"), "{name} {scope}: the line took it back");
            take_for(&server, &call, 0, name).expect("named");
            assert_eq!(server.why(&call, "record"), ["refused"], "{name} {scope}");
            assert!(server.is_yes(&elsewhere, "record"), "{name} {scope}");
        }
    }
}

#[test]
fn a_confirmation_links_only_the_person_who_was_asked() {
    let server = Server::plain("late-reply", RULES);
    server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
    server.john_is_known();
    let link = json!({"party": 0, "link": true});
    // She agreed to everything, on a line that is surely hers.
    let hers = server.call(Some(JANE), JANES_NUMBER);
    let code = server.confirm(&hers, &link).expect("a code");
    let said = format!("{} {code}", server.word());
    assert_eq!(server.reply(JANES_NUMBER, &said), "confirmed");
    answer(&server, &hers, 0, &yes(), "all").expect("filed");

    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let code = server.confirm(&call, &link).expect("a code");
    let said = format!("{} {code}", server.word());
    close(&server, &dispute(&server, &call, 0), &json!({"calls": [call]})).expect("closed");
    take_for(&server, &call, 0, JANE).expect("named");
    assert_eq!(server.reply(JOHNS_NUMBER, &said), "not-confirmed");
    assert!(!server.is_yes(&call, "record"), "his telephone says nothing about her");
    // It could still be said that this was not him.
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
}

/// Whoever was on the line of the second call was also on that of the first one.
#[test]
fn a_no_said_in_one_named_call_stays_with_the_lines_of_the_others() {
    let mut server = server("one-finding");
    let first = agreed(&server, &json!([human(Some(JOHN))]));
    // One that is not named stays his.
    let his = agreed(&server, &json!([human(Some(JOHN))]));
    let backup = copy(&mut server);
    let second = stop_all(&server, JOHN);
    let calls = json!({"calls": [first, second]});
    close(&server, &dispute(&server, &first, 0), &calls).expect("closed");
    for _ in 0..2 {
        assert_eq!(server.why(&first, "record"), ["withdrawn"]);
        assert_eq!(server.why(&his, "record"), ["withdrawn"], "he is asked again");
        restore(&mut server, &backup);
    }
    // It is a no of the line, and the line can agree again.
    server.press(&first, 0, &yes()).expect("filed");
    assert!(server.is_yes(&first, "record"));
}

/// The clerk has no login there, so the dispute has no person and is about its line alone. In another
/// call staff still say which line it was.
#[test]
fn a_dispute_about_a_line_alone_keeps_its_no_and_asks_which_line_of_another_call() {
    let server = server("line-alone");
    let staff = json!({"contacts": [], "staff": true});
    server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("a person");
    let logged_in = json!({"kind": "human", "taken_for": "clerk", "staff_login": true});
    let first = agreed(&server, &json!([logged_in]));
    let clerk = human(Some("clerk"));
    let own = agreed(&server, &json!([clerk]));
    let other = agreed(&server, &json!([clerk, clerk]));
    stop(&server, &first, 0);
    // From here on nobody can tell whether it was the clerk who took it back.
    close(&server, &dispute(&server, &first, 0), &json!({"calls": [first]})).expect("closed");
    assert_eq!(server.why(&own, "record"), ["withdrawn"]);
    close(&server, &dispute(&server, &own, 0), &json!({})).expect("closed");
    assert_eq!(server.why(&own, "record"), ["withdrawn"]);
    server.press(&own, 0, &yes()).expect("filed");
    assert!(server.is_yes(&own, "record"));

    let last = agreed(&server, &json!([clerk]));
    let opened = dispute(&server, &last, 0);
    let calls = json!([last, other]);
    assert_eq!(close(&server, &opened, &json!({"calls": calls})), refused("which-lines", 409));
    let lines = json!([{"session": last, "party": 0}, {"session": other, "party": 1}]);
    close(&server, &opened, &json!({"calls": calls, "lines": lines})).expect("closed");
}

/// Somebody else used John's name on two lines of a call and said no on one of them. When both lose
/// the name, the no stays on both.
#[test]
fn a_no_to_one_call_stays_on_each_line_that_loses_the_name() {
    let mut server = server("both-lines");
    let call = agreed(&server, &json!([human(Some(JOHN)), human(Some(JOHN))]));
    answer(&server, &call, 1, &json!({"record": false}), "this").expect("filed");
    let lines = [0, 1].map(|party| json!({"session": call, "party": party}));
    let body = json!({"calls": [call], "lines": lines});
    close(&server, &dispute(&server, &call, 0), &body).expect("closed");
    answer(&server, &call, 1, &yes(), "this").expect("filed");
    for _ in 0..2 {
        assert_eq!(server.why(&call, "record"), ["refused"]);
        server.restart(|_| ());
    }
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
}

/// Before 0.4 a no in a name was filed for the name only, and nothing says on which line it was.
#[test]
fn a_no_from_before_0_4_stays_on_the_line_that_loses_the_name() {
    let mut server = server("name-only");
    let call = agreed(&server, &json!([human(None), human(Some(JOHN))]));
    answer(&server, &call, 1, &json!({"record": false}), "this").expect("filed");
    let of_line = format!("DELETE FROM record WHERE session = '{call}' AND party = 1");
    assert_eq!(sql(&server, &of_line), 1);
    assert_eq!(server.why(&call, "record"), ["refused"]);
    close(&server, &dispute(&server, &call, 1), &json!({"calls": [call]})).expect("closed");
    for _ in 0..2 {
        assert_eq!(server.why(&call, "record"), ["refused"]);
        server.restart(|_| ());
    }
    server.press(&call, 1, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
}

#[test]
fn a_closing_asks_which_line_it_was() {
    let mut server = server("which-line");
    let call = agreed(&server, &json!([human(Some(JOHN)), human(Some(JOHN))]));
    let other = agreed(&server, &json!([human(Some(JOHN))]));
    stop(&server, &call, 1);
    let backup = copy(&mut server);
    let opened = dispute(&server, &call, 0);
    let calls = json!([call, other]);
    let line = |call: &str, party: usize| json!({"session": call, "party": party});
    assert_eq!(close(&server, &opened, &json!({"calls": calls})), refused("which-lines", 409));
    let unknown = server.call(None, JANES_NUMBER);
    for lines in [json!([line(&call, 2)]), json!([line(&call, 0), line(&unknown, 0)])] {
        let body = json!({"calls": calls, "lines": lines});
        assert_eq!(close(&server, &opened, &body), refused("bad-lines", 400));
    }
    assert_eq!(server.why(&call, "record"), ["disputed", "disputed"], "nothing was closed");

    let body = json!({"calls": calls, "lines": [line(&call, 0)]});
    close(&server, &opened, &body).expect("closed");
    for _ in 0..2 {
        // His own line keeps his name and his no. What he said is not about the other two.
        assert_eq!(server.why(&call, "record"), ["withdrawn"]);
        assert!(server.is_yes(&other, "record"));
        server.press(&call, 1, &yes()).expect("filed");
        assert!(server.is_yes(&call, "record"));
        restore(&mut server, &backup);
    }
}

#[test]
fn a_yes_and_a_no_for_all_calls_outlive_the_call_in_which_they_were_said() {
    let server = Server::plain("deleted-origin", RULES);
    server.john_is_known();
    let link = json!({"party": 0, "link": true});
    let his = || {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&call, &link);
        call
    };
    let delete = |call: &str, reference: &Value| {
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
        let day = &server.time()[..10];
        let body = json!({"reference": reference, "call_date": day, "delete": true});
        server.post("website", "/v1/withdrawals", &body).expect("done")["own_data"].clone()
    };
    let first = server.call(Some(JOHN), JOHNS_NUMBER);
    let reference = server.press(&first, 0, &yes()).expect("filed")["reference"].clone();
    assert_eq!(delete(&first, &reference), json!({"state": "removed"}));

    let second = his();
    let reference = server.press(&second, 0, &yes()).expect("filed")["reference"].clone();
    answer(&server, &second, 0, &yes(), "all").expect("filed");
    let own_data = delete(&second, &reference);
    assert_eq!(
        (&own_data["state"], &own_data["all_calls"]),
        (&"removed".into(), &"still-agreed".into())
    );
    assert!(own_data["withdraw"].as_str().is_some_and(|how| how.contains("withdrawal")));
    let later = his();
    assert!(server.is_yes(&later, "record"));

    let third = server.call(Some(JOHN), JOHNS_NUMBER);
    let reference = server.press(&third, 0, &yes()).expect("filed")["reference"].clone();
    stop(&server, &third, 0);
    delete(&third, &reference);
    assert_eq!(server.why(&later, "record"), ["withdrawn"]);
}

#[test]
fn a_withdrawal_and_a_doubled_answer_count_as_a_no() {
    let server = server("bad-stops");
    for (fault, code) in [
        (json!({"recipient": "Acme Ltd."}), "bad-recipient"),
        (json!({"recipient": 7}), "bad-request"),
        (json!({"purpose": "to record"}), "bad-purpose"),
        (json!({"purpose": ["record"]}), "bad-request"),
        (json!({"purposes": ["share"]}), "bad-request"),
        (json!({"client": "\n"}), "bad-name"),
        (json!({"delete": true}), "bad-withdrawal"),
    ] {
        let call = agreed(&server, &json!([human(None)]));
        let mut body = json!({"session": call, "party": 0});
        body.as_object_mut().expect("an object").extend(fault.as_object().expect("one").clone());
        let answer = server.post("website", "/v1/withdrawals", &body);
        assert_eq!(answer, refused(code, 400), "{fault}");
        assert_eq!(server.why(&call, "record"), ["withdrawn"], "{fault}");
    }
    for (first, second) in [(true, false), (false, true), (true, true)] {
        let call = agreed(&server, &json!([human(None)]));
        let (path, time) = (format!("/v1/sessions/{call}/evidence"), server.time());
        let body = format!(
            r#"{{"party": 0, "answers": {{"record": {first}, "record": {second}}}, "at": "{time}",
            "by": "key-press", "prompt": {{"id": "p", "version": 1, "language": "en"}}}}"#
        );
        let (status, answer) = server.post_text("switchboard", &path, &body);
        assert_eq!((status, &answer["code"]), (400, &"bad-request".into()), "{answer}");
        assert_eq!(server.is_yes(&call, "record"), first && second, "{first} {second}");
    }
    // One value that is there twice is still that one, and two are none.
    let call = agreed(&server, &json!([human(None), human(None)]));
    let body = format!(r#"{{"session": "{call}", "party": 1, "party": 1, "purpose": "share"}}"#);
    assert_eq!(server.post_text("website", "/v1/withdrawals", &body).0, 400);
    assert!(server.is_yes(&call, "record"));
    let body =
        format!(r#"{{"session": "{call}", "party": 1, "purpose": "share", "purpose": "record"}}"#);
    assert_eq!(server.post_text("website", "/v1/withdrawals", &body).0, 400);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    // For whom it is cannot be read.
    let [call, other] = [(); 2].map(|()| server.call_of(&json!([human(Some(JOHN))])));
    server.press(&other, 0, &yes()).expect("filed");
    let said = answer(&server, &call, 0, &json!({"record": false}), "ALL");
    assert_eq!(said, refused("bad-request", 400));
    assert_eq!(server.why(&other, "record"), ["refused"]);

    // Who is there, and that it was not them.
    for wrong in [json!({"kind": "robot"}), json!({}), json!({"kind": "human", "mood": "bad"})] {
        let call = agreed(&server, &json!([human(None)]));
        let mut body = wrong.clone();
        body["taken_for"] = JOHN.into();
        stop_all(&server, JOHN);
        let path = format!("/v1/sessions/{call}/parties");
        assert_eq!(server.post("switchboard", &path, &body), refused("bad-request", 400));
        assert!(!server.is_yes(&call, "record"), "{wrong}");
    }
    let call = agreed(&server, &json!([human(None)]));
    let body = json!({"session": call, "party": 0, "mood": "bad"});
    assert_eq!(server.post("website", "/v1/disputes", &body), refused("bad-request", 400));
    assert_eq!(server.why(&call, "record"), ["disputed"]);
}

#[test]
fn an_act_that_the_stop_log_has_already_is_not_added_again() {
    let mut server = server("added-once");
    let call = agreed(&server, &json!([human(None)]));
    let stopped = agreed(&server, &json!([human(None)]));
    let backup = copy(&mut server);
    stop(&server, &stopped, 0);
    // The process ended after the file had the acts, and before the database knew that.
    server.restart(|_| ());
    server.stop();
    assert!(sql(&server, "UPDATE stop SET copied = 0 WHERE number > 1") > 0);
    server.restart(|_| ());
    for _ in 0..2 {
        assert!(server.is_yes(&call, "record"));
        assert_eq!(server.why(&stopped, "record"), ["withdrawn"]);
        // The file can still be read, and has the next one too.
        stop_all(&server, JOHN);
        restore(&mut server, &backup);
    }
}

/// What was said while an older copy was in use has numbers of its own journal.
#[test]
fn a_newer_copy_after_an_older_one_brings_no_yes_back() {
    // The line had a no already, and in the newer copy it took that back.
    let mut server = server("two-lines-of-time");
    let call = server.call_of(&json!([human(Some(JOHN))]));
    let older = copy(&mut server);
    stop(&server, &call, 0);
    server.press(&call, 0, &yes()).expect("filed");
    let newer = copy(&mut server);
    restore(&mut server, &older);
    let second = stop_all(&server, JOHN);
    let calls = json!({"calls": [call, second]});
    close(&server, &dispute(&server, &call, 0), &calls).expect("closed");
    restore(&mut server, &newer);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

/// The name went with the place that the no had in the journal of the older copy.
#[test]
fn a_place_in_the_journal_of_an_older_copy_is_none_in_a_newer_one() {
    let mut server = server("two-journals");
    let call = server.call_of(&json!([human(Some(JOHN))]));
    let older = copy(&mut server);
    for _ in 0..20 {
        server.call(None, JANES_NUMBER);
    }
    server.press(&call, 0, &yes()).expect("filed");
    let newer = copy(&mut server);
    restore(&mut server, &older);
    stop_all(&server, JOHN);
    // The no has a place before this.
    agreed(&server, &json!([human(None)]));
    let opened = dispute(&server, &call, 0);
    let second = stop_all(&server, JOHN);
    agreed(&server, &json!([human(None)]));
    close(&server, &opened, &json!({"calls": [call, second]})).expect("closed");
    restore(&mut server, &newer);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

/// Both journals count on from the older copy.
#[test]
fn one_number_is_another_place_in_each_journal() {
    let mut server = server("equal-numbers");
    let last = |server: &Server| number(server, "SELECT seq FROM head");
    let said = |server: &Server| number(server, "SELECT max(said) FROM record");
    let first = stop_all(&server, JOHN);
    let older = copy(&mut server);
    for _ in 0..20 {
        server.call(None, JANES_NUMBER);
    }
    stop(&server, &first, 0);
    let place = said(&server);
    let call = agreed(&server, &json!([human(None)]));
    let newer = copy(&mut server);
    restore(&mut server, &older);
    while last(&server) < place {
        server.call(None, JANES_NUMBER);
    }
    stop(&server, &first, 0);
    assert_eq!(said(&server), place);
    restore(&mut server, &newer);
    take_for(&server, &call, 0, JOHN).expect("named");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

/// The line got his no when it lost his name, and agreed since. Then he says that no once more, and
/// the line gets his name again. When he is erased, the no that the line has is not enough.
#[test]
fn a_no_said_again_after_a_yes_of_the_line_stays_beside_its_older_copy() {
    let server = server("again-beside-copy");
    let line = agreed(&server, &json!([human(Some(JOHN))]));
    let first = stop_all(&server, JOHN);
    let calls = json!({"calls": [line, first]});
    close(&server, &dispute(&server, &first, 0), &calls).expect("closed");
    assert_eq!(server.why(&line, "record"), ["withdrawn"]);
    server.press(&line, 0, &yes()).expect("filed");
    assert!(server.is_yes(&line, "record"));
    take_for(&server, &first, 0, JOHN).expect("named");
    stop(&server, &first, 0);
    take_for(&server, &line, 0, JOHN).expect("named");
    let again = format!("SELECT count(*) FROM record WHERE person = '{JOHN}' AND said IS NOT NULL");
    assert!(number(&server, &again) > 0, "it was filed anew");
    erase(&server, JOHN).expect("erased");
    assert_eq!(server.why(&line, "record"), ["withdrawn"]);
}

/// The line gets the no that the restore filed again, the first one after it and the last one.
#[test]
fn repeated_noes_after_a_restore_do_not_grow() {
    let mut server = server("repeated-after-restore");
    let call = agreed(&server, &json!([human(None)]));
    let backup = copy(&mut server);
    server.advance(MINUTE);
    stop_all(&server, JOHN);
    restore(&mut server, &backup);
    for _ in 0..5 {
        server.advance(MINUTE);
        stop_all(&server, JOHN);
    }
    take_for(&server, &call, 0, JOHN).expect("named");
    erase(&server, JOHN).expect("erased");
    let sql = format!(
        "SELECT count(*) FROM record WHERE session = '{call}' AND party = 0
            AND purpose = 'record' AND person IS NULL"
    );
    assert_eq!(number(&server, &sql), 4, "with its own yes");
}

#[test]
fn repeated_noes_of_a_person_do_not_grow_with_the_yeses_of_others() {
    let server = server("many-repeated");
    let call = agreed(&server, &json!([human(None)]));
    for round in 0..12 {
        let his = stop_all(&server, JOHN);
        answer(&server, &his, 0, &yes(), "this").expect("filed");
        agreed(&server, &json!([human(None)]));
        if round == 6 {
            take_for(&server, &call, 0, JOHN).expect("named");
        }
    }
    stop_all(&server, JOHN);
    let count = |server: &Server| {
        let journal = server.get("staff", "/v1/journal?from=1").to_string();
        journal.matches("name-removed").count()
    };
    let opened = dispute(&server, &call, 0);
    let closed = json!({"by": "A. Clerk", "reason": "asked", "outcome": "same-person"});
    server.post("staff", &opened, &closed).expect("closed");
    erase(&server, JOHN).expect("erased");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    // The first and the last one for each purpose, on each line that needs them: his own had their own.
    assert!(count(&server) <= 2 * 13 * 3, "{}", count(&server));
    let of_call = format!(
        "UPDATE record SET void = void WHERE session = '{call}' AND party = 0 AND handle IN
            (SELECT handle FROM record JOIN event USING (seq)
                WHERE body ->> '$.record.by' = 'name-removed')"
    );
    assert_eq!(sql(&server, &of_call), 6);
}

/// Before the update John agreed to a transcript of all his calls, and not to the recording. That goes on
/// in the calls of then. A call that began later needs his yes to the recording too, although the yes
/// to the transcript is an old one (SRV-373, SRV-390).
#[test]
fn an_old_yes_to_the_transcript_of_all_calls_is_not_enough_in_a_later_call() {
    let rules = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.transcribe]
about = 'participant'
";
    let mut server = Server::plain("old-yes-later-call", rules);
    server.john_is_known();
    let johns = |server: &Server| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        call
    };
    let agree = |server: &Server, call: &str, purpose: &str| {
        let answer = json!({
            "party": 0, "answers": {purpose: true}, "scope": "all", "by": "key-press",
            "at": server.time(), "prompt": {"id": "record-en", "version": 3, "language": "en"},
        });
        let path = format!("/v1/sessions/{call}/evidence");
        server.post("switchboard", &path, &answer).expect("filed");
    };
    let then = johns(&server);
    agree(&server, &then, "transcribe");
    // What the update does with the calls and the records that are there.
    assert!(sql(&server, "UPDATE session SET old = 1") > 0);
    assert_eq!(sql(&server, "UPDATE head SET old_until = seq"), 1);
    server.advance(MINUTE);
    let later = johns(&server);
    for is_again in [false, true] {
        if is_again {
            server.restart(|_| ());
        }
        let answer = server.ask(&then, "transcribe");
        assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &json!(true)));
        assert_eq!(server.why(&later, "transcribe"), ["source-missing"], "{is_again}");
    }
    // It was only the yes to the recording that was missing, and with it no old rule is needed.
    agree(&server, &later, "record");
    let answer = server.ask(&later, "transcribe");
    assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &Value::Null), "{answer}");
    let answer = server.ask(&then, "transcribe");
    assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &json!(true)), "{answer}");
}

#[test]
fn a_closed_server_claims_no_second_copy() {
    let mut server = server("closed-copy");
    let call = agreed(&server, &json!([human(None)]));
    let log = server.files.place.join("stop-log").join("stops.log");
    stop_all(&server, JOHN);
    let backup = copy(&mut server);
    let text = std::fs::read(&log).expect("the stop log");
    // The noes that were said again are missing, and the rest fits.
    server.restart(|_| std::fs::remove_file(log.with_file_name("repeated.log")).expect("removed"));
    let body = json!({"session": call, "party": 0});
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(done["second_copy"], false);
    assert!(std::fs::read(&log).expect("the stop log") == text, "it was written to");
    server.release("current");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(done["second_copy"], true);
    restore(&mut server, &backup);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

#[test]
fn a_refusal_beside_a_stop_says_what_was_filed_and_whom_it_reached() {
    let server = server("beside");
    let post = |path: &str, mut body: Value| {
        body["mood"] = "bad".into();
        let who = if path.starts_with("/v1/sessions/") { "switchboard" } else { "website" };
        let (status, answer) = server.post_text(who, path, &body.to_string());
        assert_eq!((status, &answer["code"]), (400, &json!("bad-request")), "{answer}");
        answer
    };
    let named = server.call_of(&json!([human(Some(JOHN))]));
    let other = server.call_of(&json!([human(None)]));
    let gone = server.call_of(&json!([human(Some(JOHN))]));
    let reference = server.press(&gone, 0, &yes()).expect("filed")["reference"].clone();
    delete(&server, &gone, &reference);
    for (call, whom) in [(&named, "person"), (&other, "conversation"), (&gone, "conversation")] {
        for path in ["/v1/withdrawals", "/v1/objections"] {
            let answer = post(path, json!({"session": call, "party": 0}));
            assert_eq!((&answer["reached"], &answer["second_copy"]), (&json!(whom), &json!(true)));
            let detail = answer["detail"].as_str().expect("a text");
            assert_eq!(detail.contains("tell the operator"), whom == "conversation", "{detail}");
        }
    }
    for (call, whom) in [(&named, "person"), (&other, "conversation")] {
        let body = json!({
            "party": 0, "answers": {"record": false, "train": true}, "by": "key-press",
            "scope": "all",
        });
        let answer = post(&format!("/v1/sessions/{call}/evidence"), body);
        assert_eq!(answer["reached"], whom);
        // One for the line, and one for the person if there is a name. The yes has none.
        let records = answer["records"].as_array().expect("a list");
        assert_eq!(records.len(), if whom == "person" { 2 } else { 1 }, "{answer}");
        for one in records {
            assert_eq!(one["purpose"], "record");
            let handle = one["handle"].as_str().expect("a name");
            let found = format!("UPDATE record SET void = void WHERE handle = '{handle}'");
            assert_eq!(sql(&server, &found), 1);
        }
        let answer = post(&format!("/v1/sessions/{call}/parties"), json!({"kind": "human"}));
        assert_eq!((&answer["party"], &answer["second_copy"]), (&json!(1), &json!(true)));
        let line = format!("/v1/sessions/{call}/parties/1");
        let answer = post(&line, json!({"child": true}));
        assert_eq!((&answer["party"], &answer["second_copy"]), (&json!(1), &json!(true)));
        assert!(post("/v1/disputes", json!({"session": call, "party": 0}))["dispute"].is_string());
    }
}

#[test]
fn a_no_said_on_a_line_that_is_no_person_s_stays_when_it_has_left() {
    let server = server("unknown-kind");
    let call = agreed(&server, &json!([human(None)]));
    let path = format!("/v1/sessions/{call}/parties");
    let joined = server.post("switchboard", &path, &json!({"kind": "robot"}));
    assert_eq!(joined, refused("bad-request", 400));
    assert_eq!(server.why(&call, "record"), ["parties-not-known"]);
    answer(&server, &call, 1, &json!({"record": false}), "this").expect("filed");
    server.post("switchboard", &format!("{path}/1/left"), &json!({})).expect("it has left");
    assert_eq!(server.why(&call, "record"), ["refused"]);

    let call = agreed(&server, &json!([human(None), {"kind": "machine"}]));
    assert!(server.is_yes(&call, "record"));
    let path = format!("/v1/sessions/{call}/parties/1/left");
    let said = answer(&server, &call, 1, &json!({"record": false}), "this");
    assert_eq!(said.expect("filed")["second_copy"], true);
    // A dispute about the line does not end it, whatever staff find.
    let opened = dispute(&server, &call, 1);
    close(&server, &opened, &json!({"calls": [call]})).expect("closed");
    assert_eq!(server.why(&call, "record"), ["refused"]);
    server.post("switchboard", &path, &json!({})).expect("it has left");
    assert_eq!(server.why(&call, "record"), ["refused"]);
}

/// The last act with a text. Then the file of the stop log is the only good copy.
const LAST: &str = "number = (SELECT max(number) FROM stop WHERE act IS NOT NULL)";

fn damage(server: &Server) {
    assert_eq!(sql(server, &format!("UPDATE stop SET act = x'00' WHERE {LAST}")), 1);
}

fn delete(server: &Server, call: &str, reference: &Value) -> Value {
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let day = &server.time()[..10];
    let body = json!({"reference": reference, "call_date": day, "delete": true});
    let done = server.post("website", "/v1/withdrawals", &body).expect("done");
    assert_eq!(done["own_data"]["state"], "removed");
    done
}

#[test]
fn an_act_that_the_database_cannot_read_comes_from_the_stop_log() {
    for by_erasure in [false, true] {
        let mut server = server(if by_erasure { "mended-erase" } else { "mended-delete" });
        let call = server.call_of(&json!([human(Some(JOHN))]));
        let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
        let hers = agreed(&server, &json!([human(None)]));
        let older = copy(&mut server);
        assert!(server.is_yes(&hers, "record"));
        stop(&server, &hers, 0);
        damage(&server);
        let done = if by_erasure {
            erase(&server, JOHN).expect("erased")
        } else {
            delete(&server, &call, &reference)
        };
        assert_eq!((&done["second_copy"], &done["unread_acts"]), (&json!(true), &Value::Null));
        assert!(by_erasure || !server.is_yes(&call, "record"));
        restore(&mut server, &older);
        assert!(server.is_ready());
        assert_eq!(server.why(&hers, "record"), ["withdrawn"], "{by_erasure}");
    }
}

#[test]
fn an_act_that_no_copy_can_read_closes_the_server_and_stays() {
    for by_erasure in [false, true] {
        let mut server = server(if by_erasure { "lost-erase" } else { "lost-delete" });
        let is_ready = |server: &Server| server.is_ready();
        let call = server.call_of(&json!([human(Some(JOHN))]));
        let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
        let other = agreed(&server, &json!([human(None)]));
        server.put(JANE, &json!([]));
        stop_all(&server, JANE);
        let lost = number(&server, "SELECT max(number) FROM stop");
        damage(&server);
        let log = server.files.place.join("stop-log").join("stops.log");
        let text = std::fs::read_to_string(&log).expect("the stop log");
        let line = text.lines().last().expect("an act");
        let mut parts: Vec<_> = line.split(' ').collect();
        let changed = "A".repeat(parts[1].len());
        parts[1] = &changed;
        let damaged = parts.join(" ");
        std::fs::write(&log, text.replace(line, &damaged)).expect("written");
        // What can be read is done, and what cannot stays.
        let done = if by_erasure {
            erase(&server, JOHN).expect("erased")
        } else {
            delete(&server, &call, &reference)
        };
        assert_eq!((&done["second_copy"], &done["unread_acts"]), (&json!(false), &json!(1)));
        let is_there = format!("SELECT count(act) FROM stop WHERE number = {lost}");
        assert_eq!(number(&server, &is_there), 1);
        assert!(!is_ready(&server) && !server.is_yes(&other, "record"));
        server.restart(|_| ());
        assert!(!is_ready(&server));
        let mut release = json!({"by": "A. Clerk", "reason": "looked at it"});
        let refusal = refused("unread-acts", 409);
        assert_eq!(server.post("staff", "/v1/release", &release), refusal);
        assert!(!is_ready(&server));
        assert_eq!(number(&server, &is_there), 1);
        if by_erasure {
            // Somebody finds a better copy of the file.
            let text = std::fs::read_to_string(&log).expect("the stop log");
            std::fs::write(&log, text.replace(&damaged, line)).expect("written");
            let released = server.post("staff", "/v1/release", &release).expect("released");
            assert_eq!(released["gave_up"], Value::Null);
            assert_eq!(number(&server, &is_there), 1);
            assert!(is_ready(&server) && server.is_yes(&other, "record"));
            continue;
        }
        release["give_up"] = json!([lost]);
        assert_eq!(server.post("staff", "/v1/release", &release), refused("which-database", 409));
        release["database"] = "current".into();
        let released = server.post("staff", "/v1/release", &release).expect("released");
        assert_eq!(released["gave_up"], json!([lost]));
        assert_eq!(number(&server, &is_there), 0);
        server.restart(|_| ());
        assert!(is_ready(&server) && server.is_yes(&other, "record"));
        assert_that_staff_look_at(&server, &call);
    }
}

/// What was given up can have been a hold of a call that was deleted. Staff end it by its reason.
fn assert_that_staff_look_at(server: &Server, call: &str) {
    let holds = || server.send("staff", "GET", "/v1/holds", &Value::Null).expect("a list");
    let list = holds();
    assert_eq!(list["count"], 1, "{list}");
    let hold = &list["holds"][0];
    assert_eq!((&hold["reason"], &hold["session"]), (&json!("can-be-lost"), &json!(call)));
    let path = format!("/v1/sessions/{call}/hold/end");
    let mut end = json!({"by": "A. Clerk", "reason": "two-stories"});
    assert_eq!(server.post("staff", &path, &end), refused("not-held", 409));
    end["reason"] = "can-be-lost".into();
    assert_eq!(server.post("staff", &path, &end).expect("over")["held"], false);
    assert_eq!(holds()["count"], 0);
    assert_eq!(server.post("staff", &path, &end), refused("not-held", 409));
}

/// One release is enough, also if no line of the file can be read.
#[test]
fn an_act_that_was_given_up_does_not_close_the_server_again() {
    let mut server = server("given-up");
    let is_ready = |server: &Server| server.is_ready();
    server.put(JANE, &json!([]));
    stop_all(&server, JANE);
    let lost = number(&server, "SELECT max(number) FROM stop");
    damage(&server);
    let log = server.files.place.join("stop-log").join("stops.log");
    let text = std::fs::read_to_string(&log).expect("the stop log");
    let damaged = text.lines().map(|line| {
        let mut parts: Vec<_> = line.split(' ').map(str::to_owned).collect();
        parts[1] = "A".repeat(parts[1].len());
        parts.join(" ") + "\n"
    });
    std::fs::write(&log, damaged.collect::<String>()).expect("written");
    server.restart(|_| ());
    let give_up: Vec<u64> = (1..=lost).collect();
    let release = json!({"by": "x", "reason": "x", "database": "restored", "give_up": give_up});
    let released = server.post("staff", "/v1/release", &release).expect("released");
    assert!(released["gave_up"].as_array().is_some_and(|all| all.contains(&json!(lost))));
    assert!(is_ready(&server));
    server.restart(|_| ());
    assert!(is_ready(&server));
}

#[test]
fn an_erasure_finds_somebody_who_only_objected() {
    let mut server = server("only-objected");
    let backup = copy(&mut server);
    server.put(JANE, &json!([]));
    let hers = server.call(Some(JANE), JANES_NUMBER);
    let body = json!({"session": hers, "party": 0});
    let done = server.post("website", "/v1/objections", &body).expect("done");
    assert_eq!(done["reached"], "person");
    restore(&mut server, &backup);
    erase(&server, JANE).expect("erased");
    assert_eq!(erase(&server, JANE), refused("unknown-person", 404));
}

/// The older copy has not the call, and there an erasure cannot see whom it reaches in it.
#[test]
fn an_erasure_in_an_older_copy_holds_in_a_newer_one() {
    // When he says it for the first time, if that is before the newer copy, and when again.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum When {
        BeforeTheOlder,
        BetweenThem,
        AfterBoth,
    }
    use When::{AfterBoth, BeforeTheOlder, BetweenThem};
    for first in [AfterBoth, BetweenThem, BeforeTheOlder] {
        let mut server = server("two-erasures");
        if first == BeforeTheOlder {
            stop_all(&server, JOHN);
        }
        let older = copy(&mut server);
        if first == BetweenThem {
            stop_all(&server, JOHN);
        }
        let [named, had_name] =
            [None, Some(JOHN)].map(|name| agreed(&server, &json!([human(name)])));
        let theirs = agreed(&server, &json!([human(None)]));
        let newer = copy(&mut server);
        if first != BeforeTheOlder {
            stop_all(&server, JOHN);
        }
        take_for(&server, &named, 0, JOHN).expect("named");
        restore(&mut server, &older);
        if first == BeforeTheOlder {
            stop_all(&server, JOHN);
        }
        erase(&server, JOHN).expect("erased");
        restore(&mut server, &newer);
        for call in [&named, &had_name] {
            assert_eq!(server.why(call, "record"), ["withdrawn"], "{first:?}");
        }
        assert!(server.is_yes(&theirs, "record"));
        assert_eq!(erase(&server, JOHN), refused("unknown-person", 404));
    }
}

#[test]
fn a_stop_said_again_outlives_a_copy_that_does_not_know_it() {
    let mut server = server("again-elsewhere");
    let older = copy(&mut server);
    let first = stop_all(&server, JOHN);
    // He himself agrees to nothing since: that would make it a new no.
    let call = agreed(&server, &json!([human(None)]));
    let newer = copy(&mut server);
    stop(&server, &first, 0);
    take_for(&server, &call, 0, JOHN).expect("named");
    restore(&mut server, &older);
    // An erasure writes the file of what was said again anew. This copy has not the first call.
    server.put(JANE, &json!([]));
    erase(&server, JANE).expect("erased");
    restore(&mut server, &newer);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    // If it was not him in both, the line of the second one has what was said on the other one.
    let calls = json!({"calls": [first, call]});
    close(&server, &dispute(&server, &first, 0), &calls).expect("closed");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

#[test]
fn a_no_that_a_name_left_behind_keeps_no_call_longer() {
    let mut server =
        Server::with_rules("left-behind", &format!("{RULES}[keep]\nrecord_days = 20\n"));
    server.john_is_known();
    let days_later = |server: &mut Server, days: i64| {
        server.advance(days * DAY);
        // After more than a week somebody has to say that the clock is right.
        if days > 7 {
            server.confirm_time();
        }
        server.restart(|_| ());
    };
    server.confirm_time();
    let is_there = |server: &Server, call: &str| {
        sql(server, &format!("UPDATE session SET began = began WHERE id = '{call}'")) == 1
    };
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    days_later(&mut server, 15);
    stop_all(&server, JOHN);
    erase(&server, JOHN).expect("erased");
    days_later(&mut server, 4);
    assert!(is_there(&server, &call));
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    days_later(&mut server, 2);
    assert!(!is_there(&server, &call));
}

/// The question was asked after the copy, and nothing that is left tells for which line.
#[test]
fn a_no_after_a_restore_is_one_to_all_in_this_name() {
    let mut server = server("no-after-restore");
    let call = agreed(&server, &json!([human(Some(JOHN))]));
    let other = agreed(&server, &json!([human(None)]));
    let reply = |server: &Server, from: &str| {
        let body = json!({"channel": "text-message", "from": from, "text": "NO"});
        server.post("messages", "/v1/replies", &body).expect("an answer")
    };
    let nothing = json!({"result": "nothing-asked"});
    assert_eq!(reply(&server, JOHNS_NUMBER), nothing);
    let numbers = ["+12025550181", "+12025550182"];
    server.put(JANE, &json!(numbers.map(|one| json!({"kind": "personal-mobile", "value": one}))));
    server.put(JANE, &json!([{"kind": "personal-mobile", "value": numbers[1]}]));
    server.advance(DAY + MINUTE);
    let older = copy(&mut server);
    server.put(JANE, &json!([]));
    let code = server.confirm(&call, &json!({"party": 0, "link": true})).expect("a code");
    let good = format!("{} {code}", server.word());
    restore(&mut server, &older);
    assert_eq!(server.reply(JOHNS_NUMBER, &good), "not-confirmed");
    assert!(server.is_yes(&call, "record"));
    assert_eq!(reply(&server, JANES_NUMBER), nothing, "nobody has this number");
    // She has neither of these any more, and could have been asked at the second one.
    assert_eq!(reply(&server, numbers[0]), nothing);
    assert_eq!(reply(&server, numbers[1])["result"], "disputed");
    for _ in 0..2 {
        let answer = reply(&server, JOHNS_NUMBER);
        assert_eq!((&answer["result"], &answer["reached"]), (&json!("disputed"), &json!("person")));
        assert!(answer["detail"].as_str().is_some_and(|text| text.contains("staff")), "{answer}");
    }
    let later = agreed(&server, &json!([human(Some(JOHN))]));
    for call in [&call, &later] {
        assert_eq!(server.why(call, "record"), ["disputed"]);
    }
    assert!(server.is_yes(&other, "record"));
    let open = "SELECT count(*) FROM dispute WHERE closed IS NULL";
    assert_eq!(number(&server, open), 2, "the second one says nothing new");
    let name = reply(&server, JOHNS_NUMBER)["disputes"][0].as_str().expect("a name").to_owned();
    assert!(server.get("staff", &format!("/v1/disputes/{name}"))["closed"].is_null());

    server.advance(DAY + MINUTE);
    assert_eq!(reply(&server, JOHNS_NUMBER), nothing);
    // Without a good stop log nobody can tell whether the database is an older one.
    let log = server.files.place.join("stop-log").join("repeated.log");
    server.restart(|_| std::fs::remove_file(log).expect("removed"));
    server.release("current");
    assert_eq!(reply(&server, JOHNS_NUMBER)["result"], "disputed");
}

/// Not for the call in which the yes was asked for, and not for a later one.
#[test]
fn a_yes_for_less_ends_the_earlier_one_in_an_older_copy_too() {
    let link = json!({"party": 0, "link": true});
    let message = json!({
        "party": 0, "items": [{"purpose": "record", "scope": "all", "detail": "summary"}],
    });
    let say = |server: &Server, call: &str, scope: &str, more: &Value| {
        let mut body = json!({
            "party": 0, "answers": yes(), "by": "key-press", "at": server.time(), "scope": scope,
            "prompt": {"id": "record-en", "version": 3, "language": "en"},
        });
        body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
        let path = format!("/v1/sessions/{call}/evidence");
        server.post("switchboard", &path, &body).expect("filed");
    };
    let cases = [
        ("all", json!({"days": 1}), true),
        ("all", json!({"detail": "summary"}), true),
        ("all", json!({"days": 60}), false),
        ("all", Value::Null, true),
        ("this", json!({"days": 1}), true),
        ("this", json!({"detail": "summary"}), true),
        ("this", json!({"days": 60}), false),
    ];
    for (number, (scope, more, is_less)) in cases.into_iter().enumerate() {
        let mut server = server(&format!("cut-down-{number}"));
        let his = |server: &Server| {
            let call = server.call(Some(JOHN), JOHNS_NUMBER);
            server.john_confirms(&call, &link);
            call
        };
        let first = his(&server);
        let days = json!({"days": 30});
        if scope == "all" {
            say(&server, &first, "all", &days);
        }
        server.advance(MINUTE);
        let second = his(&server);
        if scope == "this" {
            say(&server, &second, "this", &days);
        }
        let older = copy(&mut server);
        if more.is_null() {
            server.john_confirms(&second, &message);
        } else {
            say(&server, &second, scope, &more);
        }
        restore(&mut server, &older);
        assert_eq!(server.is_yes(&second, "record"), !is_less, "{scope} {more}");
        // What he agreed to before that is not taken back for the calls from before it.
        assert_eq!(server.is_yes(&first, "record"), scope == "all", "{scope} {more}");
    }

    // The one for more is only in a copy that this database does not come from.
    for (scope, days) in [("all", 1), ("all", 365), ("this", 1)] {
        let mut server = server(&format!("cut-down-elsewhere-{scope}-{days}"));
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&call, &link);
        let older = copy(&mut server);
        say(&server, &call, scope, &json!({"days": 60}));
        let newer = copy(&mut server);
        restore(&mut server, &older);
        say(&server, &call, scope, &json!({"days": days}));
        restore(&mut server, &newer);
        assert_eq!(server.is_yes(&call, "record"), days > 60, "{scope} {days}");
    }
}

#[test]
fn the_time_with_a_line_of_an_unknown_kind_is_never_agreed() {
    let server = server("unknown-time");
    // To the second: the test itself takes some time.
    let second = |time: &Value| time.as_str().expect("a time")[..19].to_owned();
    for is_yes_first in [true, false] {
        let call = server.call_of(&json!([human(None)]));
        let agree = |server: &Server| server.press(&call, 0, &yes()).expect("filed");
        if is_yes_first {
            agree(&server);
        }
        server.advance(MINUTE);
        let path = format!("/v1/sessions/{call}/parties");
        let joined = server.post("switchboard", &path, &json!({"kind": "robot"}));
        assert_eq!(joined, refused("bad-request", 400));
        let joined = second(&server.time().into());
        server.advance(MINUTE);
        if !is_yes_first {
            agree(&server);
        }
        assert_eq!(server.why(&call, "record"), ["parties-not-known"]);
        let left = second(&server.time().into());
        server.post("switchboard", &format!("{path}/1/left"), &json!({})).expect("it has left");
        server.advance(MINUTE);
        let asked = json!({"purpose": "record", "session": call, "used_by": "x"});
        let answer = server.post("recorder", "/v1/decisions", &asked).expect("an answer");
        assert!(second(&answer["agreed_since"]) >= left, "{left} {answer}");
        let path = format!("/v1/sessions/{call}/agreed");
        let answer = server.post("recorder", &path, &json!({"purpose": "record"}));
        let answer = answer.expect("an answer");
        let intervals = answer["intervals"].as_array().expect("a list");
        assert_eq!(intervals.len(), if is_yes_first { 2 } else { 1 }, "{answer}");
        if is_yes_first {
            assert!(second(&intervals[0]["until"]) <= joined, "{joined} {answer}");
        }
        let last = intervals.last().expect("one");
        assert!(second(&last["from"]) >= left && last["until"].is_null(), "{left} {answer}");
    }
}

/// After the restore the line has the no that the erasure left it, and that is in no act. What is
/// said then is.
#[test]
fn a_no_said_again_after_a_restored_erasure_is_in_the_stop_log() {
    let mut server = server("restored-erasure");
    let call = server.call_of(&json!([human(Some(JOHN))]));
    let older = copy(&mut server);
    stop(&server, &call, 0);
    stop_all(&server, JOHN);
    erase(&server, JOHN).expect("erased");
    server.press(&call, 0, &yes()).expect("filed");
    let newer = copy(&mut server);
    restore(&mut server, &older);
    stop(&server, &call, 0);
    restore(&mut server, &newer);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

/// John and the others can agree to less than all, and a transcript is made from the recording.
fn server_for_less(name: &str) -> Server {
    let rules = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.transcribe]
about = 'participant'
[purpose.train]
about = 'person'
level = 0
allow_weak = true
";
    let server = Server::plain(name, rules);
    server.john_is_known();
    server
}

/// A call in which it is surely John.
fn johns(server: &Server) -> String {
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    call
}

/// Sends that a line agreed, with `more` in the answer. Returns the refusal, if it is one.
fn say(server: &Server, call: &str, purposes: &[&str], more: &Value) -> Option<String> {
    let answers: serde_json::Map<_, _> =
        purposes.iter().map(|purpose| ((*purpose).to_owned(), json!(true))).collect();
    let mut body = json!({
        "party": 0, "answers": answers, "by": "key-press", "at": server.time(),
        "prompt": {"id": "record-en", "version": 3, "language": "en"},
    });
    body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
    let filed = server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body);
    filed.err().map(|(_, code)| code)
}

fn allows(server: &Server, call: &str, purpose: &str, detail: &str) -> bool {
    let asked = json!({"session": call, "purpose": purpose, "detail": detail, "used_by": "a test"});
    server.post("recorder", "/v1/decisions", &asked).expect("told")["allow"] == true
}

/// He agreed for 30 days. That a yes for 60 came too late takes nothing of them away.
#[test]
fn a_refused_yes_for_more_days_leaves_the_one_for_fewer() {
    let server = server_for_less("refused-days");
    let call = johns(&server);
    assert_eq!(say(&server, &call, &["train"], &json!({"days": 30})), None);
    server.advance(MINUTE);
    let late = common::text(server.now() - 30_000);
    for (days, is_yes) in [(60, true), (31, true), (29, false)] {
        let refused = say(&server, &call, &["train"], &json!({"days": days, "at": late}));
        assert_eq!(refused.as_deref(), Some("late"));
        assert_eq!(allows(&server, &call, "train", "full"), is_yes, "{days}");
    }
}

/// He agreed to a summary for 30 days on his line. A report of one without an end comes too late after a
/// restore. It is for no less than he agreed to, also in a copy that does not have it.
#[test]
fn a_refused_yes_for_as_much_leaves_a_line_with_its_name_alone() {
    let mut server = server_for_less("refused-as-much");
    let call = johns(&server);
    let first = copy(&mut server);
    // What the copy lacks shows that it is one.
    let other = server.call(None, JANES_NUMBER);
    let no = json!({"session": other, "party": 0});
    server.post("website", "/v1/withdrawals", &no).expect("done");
    restore(&mut server, &first);
    let summary = json!({"detail": "summary", "days": 30});
    assert_eq!(say(&server, &call, &["record"], &summary), None);
    server.advance(MINUTE);
    let older = copy(&mut server);
    assert!(allows(&server, &call, "record", "summary"));
    let late = common::text(server.now() - 30_000);
    let refused = say(&server, &call, &["record"], &json!({"detail": "summary", "at": late}));
    assert_eq!(refused.as_deref(), Some("late"));
    assert!(allows(&server, &call, "record", "summary"), "at once");
    restore(&mut server, &older);
    assert!(allows(&server, &call, "record", "summary"), "in the copy");
}

/// The report of a summary comes again too late, and its yes is on file. So it takes nothing of what was
/// said after it away, and not the summary itself.
#[test]
fn a_report_on_file_that_comes_again_too_late_ends_nothing() {
    let server = server_for_less("again-too-late");
    let call = server.call(None, JANES_NUMBER);
    let summary = json!({"detail": "summary", "at": server.time()});
    assert_eq!(say(&server, &call, &["record"], &summary), None);
    server.advance(MINUTE);
    assert_eq!(say(&server, &call, &["transcribe"], &json!({})), None);
    for _ in 0..2 {
        assert!(allows(&server, &call, "record", "summary"));
        assert!(allows(&server, &call, "transcribe", "summary"));
        let again = say(&server, &call, &["record"], &summary);
        assert_eq!(again.as_deref(), Some("late"));
    }
}

/// A report with two purposes, one of which came before and was said anew since. Only the other one
/// takes away what was for more, also in a copy from before the report.
#[test]
fn a_report_of_which_half_is_known_takes_away_only_the_other_half() {
    let mut server = server_for_less("half-known");
    let before = johns(&server);
    let all = json!({"scope": "all"});
    assert_eq!(say(&server, &before, &["record", "train"], &all), None);
    server.advance(MINUTE);
    let call = johns(&server);
    server.advance(MINUTE);
    // A clock can be ten seconds ahead, which leaves the time for a copy.
    let at = |ms: u64| common::text(server.now() + ms);
    let (said, anew) = (at(4000), at(6000));
    let summary = json!({"scope": "all", "detail": "summary", "at": said});
    assert_eq!(say(&server, &call, &["train"], &summary), None);
    assert_eq!(say(&server, &call, &["train"], &json!({"scope": "all", "at": anew})), None);
    let older = copy(&mut server);
    assert_eq!(say(&server, &call, &["train", "record"], &summary), None);
    let looks = |server: &Server, when: &str| {
        assert!(allows(server, &call, "train", "full"), "{when}: said anew");
        assert!(!allows(server, &call, "record", "full"), "{when}: a summary");
        assert!(allows(server, &before, "record", "full"), "{when}: an earlier call");
    };
    looks(&server, "at once");
    restore(&mut server, &older);
    looks(&server, "in the copy");
}

/// The right code for a summary of this call, or of all of them, comes to a closed server.
#[test]
fn a_code_for_less_to_a_closed_server_reaches_as_far_as_was_asked() {
    for scope in ["this", "all"] {
        let mut server = server_for_less(&format!("closed-code-{scope}"));
        let first = johns(&server);
        assert_eq!(say(&server, &first, &["train"], &json!({"scope": "all"})), None);
        server.advance(MINUTE);
        let call = johns(&server);
        let other = johns(&server);
        server.advance(HOUR);
        let mut item = json!({"purpose": "train", "detail": "summary"});
        if scope == "all" {
            item["scope"] = "all".into();
        }
        let code = server.confirm(&call, &json!({"party": 0, "items": [item]})).expect("a code");
        let text = format!("{} {code}", server.word());
        let good = close_the_server(&mut server);
        let body = json!({"channel": "text-message", "from": JOHNS_NUMBER, "text": text});
        let answer = server.post("messages", "/v1/replies", &body);
        assert_eq!(answer, refused("not-ready", 503));
        open_the_server(&server, &good);
        assert!(!allows(&server, &call, "train", "full"), "{scope}");
        assert_eq!(allows(&server, &other, "train", "full"), scope == "this");
        assert!(allows(&server, &first, "train", "full"), "{scope}: it began before");
    }
}

/// Its stop log cannot be read. Returns what was in it.
fn close_the_server(server: &mut Server) -> Vec<u8> {
    let path = server.files.place.join("stop-log").join("stops.log");
    let good = std::fs::read(&path).expect("the stop log");
    server.restart(|_| std::fs::write(&path, "1 - x y\n").expect("written"));
    good
}

/// The good stop log is there again.
fn open_the_server(server: &Server, good: &[u8]) {
    let path = server.files.place.join("stop-log").join("stops.log");
    std::fs::write(path, good).expect("written");
    server.open(&json!({"by": "A. Clerk", "reason": "looked at it"})).expect("released");
}

/// A closed server cannot know whose numbers these are, so their messages wait. START from one of them
/// is about that one, and about its STOP only.
#[test]
fn a_start_lifts_the_stop_of_its_own_number_and_no_no() {
    let mut server = server_for_less("start-of-its-own");
    let [stopped, other, said_no] = ["+12025550140", "+12025550141", "+12025550142"];
    let good = close_the_server(&mut server);
    assert_eq!(server.reply(stopped, "STOP"), "stopped");
    assert_eq!(server.reply(said_no, "NO"), "disputed");
    open_the_server(&server, &good);
    for number in [other, said_no] {
        assert_eq!(server.reply(number, "START"), "not-stopped", "{number}");
    }
    assert_eq!(server.reply(stopped, "START"), "started");
    assert_eq!(server.reply(stopped, "START"), "not-stopped", "once");
}

/// A no in an answer is by the clock of the switchboard, and a message by ours. More than ten seconds
/// later the message is surely the last word.
#[test]
fn a_code_counts_from_ten_seconds_after_a_no_in_the_call() {
    for (seconds, result) in [(8, "not-confirmed"), (13, "confirmed")] {
        let server = Server::plain(&format!("code-after-a-no-{seconds}"), RULES);
        server.john_is_known();
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &json!({"share": false})).expect("filed");
        server.advance(seconds * SECOND);
        let code = server.confirm(&call, &common::share()).expect("a code");
        let text = format!("{} {code}", server.word());
        assert_eq!(server.reply(JOHNS_NUMBER, &text), result, "{seconds}");
        let answer = server.ask_for(&call, "share", Some("acme"));
        assert_eq!(answer["allow"], result == "confirmed", "{seconds}: {answer}");
    }
}

/// The program is here in the name of Jane. Nobody agreed to more in this database, and another copy has
/// such a yes of John, so the report can mean him too. That is about this call and not about all of his.
#[test]
fn a_report_of_a_program_for_all_calls_is_about_this_call_of_everybody_else() {
    let mut server = server_for_less("program-for-all");
    let mobile = json!({"contacts": [{"kind": "personal-mobile", "value": JANES_NUMBER}]});
    server.send("customers", "PUT", &format!("/v1/people/{JANE}"), &mobile).expect("on file");
    let older = copy(&mut server);
    let first = johns(&server);
    assert_eq!(say(&server, &first, &["train"], &json!({"scope": "all"})), None);
    // Something that the older copy lacks, so that it is found to be older.
    stop(&server, &server.call(None, JANES_NUMBER), 0);
    let newer = copy(&mut server);
    restore(&mut server, &older);
    server.advance(MINUTE);
    let parties = json!([human(Some(JOHN)), {"kind": "machine", "taken_for": JANE}]);
    let call = server.call_of(&parties);
    let report = json!({"party": 1, "scope": "all", "detail": "summary"});
    assert_eq!(say(&server, &call, &["train"], &report).as_deref(), Some("not-a-person"));
    server.advance(MINUTE);
    restore(&mut server, &newer);
    assert!(allows(&server, &first, "train", "full"));
    assert!(allows(&server, &johns(&server), "train", "full"));
}

/// A release of an earlier version put a backup back, and only the file of John says that an objection of
/// his can be lost. After his erasure that holds for a new file of his too.
#[test]
fn a_new_file_is_as_unsure_as_the_one_from_before_an_update() {
    let basis = "[basis.fraud]
lawful_basis = 'legitimate_interests'
fields = ['from']
days = 90
document = 'assessment 1'
responsible = 'role:security'
review = 2027-12-31
";
    let call_data = "[purpose.call-data]\nabout = 'participant'\n[purpose.record]";
    let rules = RULES.replace("[purpose.record]", call_data) + basis;
    let server = Server::plain("unsure-before-an-update", &rules);
    let put = |person: &str| {
        let path = format!("/v1/people/{person}");
        server.send("customers", "PUT", &path, &json!({"contacts": []})).expect("on file");
    };
    let has_basis = |person: &str| {
        let call = server.call(Some(person), JANES_NUMBER);
        server.ask(&call, "call-data")["other_basis"].to_string().contains("fraud")
    };
    put(JOHN);
    assert_eq!(sql(&server, "UPDATE person SET unsure = 1"), 1);
    put(JANE);
    assert!(!has_basis(JOHN) && has_basis(JANE));
    for person in [JOHN, JANE] {
        erase(&server, person).expect("erased");
        put(person);
    }
    assert!(!has_basis(JOHN) && has_basis(JANE), "new files");
}
