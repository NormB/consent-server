// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What a recorder hears after a call: which files have to go, stay or be looked at.

mod common;

use common::{DAY, JOHN, JOHNS_NUMBER, MINUTE, Outcome, RULES, Server};
use serde_json::{Value, json};

fn start(name: &str) -> Server {
    named(Server::plain(name, RULES))
}

fn named(mut server: Server) -> Server {
    server.restart(|files| std::fs::write(files.place.join("server-name"), "main").expect("named"));
    server.john_is_known();
    if !server.is_ready() {
        server.confirm_time();
    }
    server
}

/// A call of John and somebody else, of this recorder, in which John agreed.
fn call(server: &Server, id: &str, recorder: Option<&str>) -> String {
    let call = call_that_goes_on(server, id, recorder);
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    call
}

fn call_that_goes_on(server: &Server, id: &str, recorder: Option<&str>) -> String {
    let body = json!({
        "call_ids": [id], "recorder": recorder,
        "parties": [{"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER}, {"kind": "human"}],
    });
    let begun = server.post("switchboard", "/v1/sessions", &body).expect("begun");
    let call = begun["session"].as_str().expect("a name").to_owned();
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    call
}

fn list(server: &Server, after: Option<&str>) -> Value {
    let after = after.map(|after| format!("&after={after}")).unwrap_or_default();
    server.get("files", &format!("/v1/recordings/changes?recorder=relay-1{after}"))
}

/// The words of a list, by the call.
fn words(list: &Value) -> Vec<(String, String)> {
    let text = |value: &Value| value.as_str().expect("a text").to_owned();
    let changes = list["changes"].as_array().expect("a list").iter();
    changes.map(|one| (text(&one["session"]), text(&one["state"]))).collect()
}

fn word(server: &Server, call: &str) -> Option<String> {
    let mut found = words(&list(server, None)).into_iter().filter(|(one, _)| one == call);
    found.next_back().map(|(_, word)| word)
}

fn place(server: &Server, call: &str) -> Value {
    let list = list(server, None);
    let changes = list["changes"].as_array().expect("a list");
    changes.iter().rfind(|one| one["session"] == call).expect("listed")["place"].clone()
}

fn delete(server: &Server, call: &str) {
    let body = json!({"by": "Ann", "reason": "asked"});
    server.post("staff", &format!("/v1/sessions/{call}/delete"), &body).expect("deleted");
}

fn erase(server: &Server) {
    let john = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &john, &Value::Null).expect("erased");
}

fn hold(server: &Server, call: &str, is_on: bool) {
    let (path, body) = if is_on {
        ("hold", json!({"by": "Ann", "reason": "billing"}))
    } else {
        ("hold/end", json!({"by": "Ann"}))
    };
    server.post("staff", &format!("/v1/sessions/{call}/{path}"), &body).expect("done");
}

fn done(server: &Server, call: &str, what: &str, place: &Value) -> Outcome {
    let body = json!({"what": what, "place": place});
    server.post("files", &format!("/v1/recordings/{call}/done"), &body)
}

fn agreed(server: &Server, call: &str) -> Value {
    let path = format!("/v1/sessions/{call}/agreed");
    server.post("files", &path, &json!({"purpose": "record"})).expect("told")
}

fn refused(status: u16, code: &str) -> Outcome {
    Err((status, code.to_owned()))
}

/// Whoever has read all of the list sees each change after it, whichever request makes it.
#[test]
fn each_change_after_the_last_look_is_in_the_list() {
    let server = start("changes-all");
    let one = call(&server, "a@pbx", Some("relay-1"));
    let other = call(&server, "b@pbx", Some("relay-1"));
    call(&server, "c@pbx", Some("relay-2"));
    call(&server, "d@pbx", None);
    let first = list(&server, None);
    let mut all = words(&first);
    all.sort();
    let mut expected = vec![(one.clone(), "check".to_owned()), (other.clone(), "check".to_owned())];
    expected.sort();
    assert_eq!(all, expected);
    assert_eq!((&first["server"], &first["more"]), (&json!("main"), &json!(false)));
    let next = std::cell::RefCell::new(first["next"].as_str().expect("a place").to_owned());
    let news = |what: &str, call: &str, word: &str| {
        let list = list(&server, Some(&next.borrow()));
        assert_eq!(words(&list), [(call.to_owned(), word.to_owned())], "{what}");
        *next.borrow_mut() = list["next"].as_str().expect("a place").to_owned();
        assert!(words(&self::list(&server, Some(&next.borrow()))).is_empty(), "{what}: once");
    };
    hold(&server, &one, true);
    news("a hold", &one, "held");
    hold(&server, &one, false);
    news("its end", &one, "check");
    let whose = json!({"session": one, "party": 1});
    server.post("website", "/v1/withdrawals", &whose).expect("filed");
    news("a no", &one, "check");
    let body = json!({"session": other, "party": 1});
    let objection = server.post("website", "/v1/objections", &body).expect("filed");
    news("an objection", &other, "check");
    let again = server.post("website", "/v1/objections", &body).expect("filed");
    assert_eq!(again["objection"], objection["objection"]);
    assert!(words(&list(&server, Some(&next.borrow()))).is_empty(), "the same objection again");
    let path = format!("/v1/objections/{}/overrule", objection["objection"].as_str().expect("one"));
    let body = json!({"by": "Ann", "reason": "legal-claims"});
    server.post("staff", &path, &body).expect("overruled");
    news("its end", &other, "check");
    let dispute = server.post("website", "/v1/disputes", &whose).expect("opened");
    news("a dispute", &one, "held");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let body = json!({"by": "Ann", "reason": "x", "outcome": "same-person"});
    server.post("staff", &path, &body).expect("closed");
    news("its end", &one, "check");
    delete(&server, &one);
    news("a deletion", &one, "deleted");
    delete(&server, &one);
    assert!(words(&list(&server, Some(&next.borrow()))).is_empty(), "the same deletion again");
}

/// The call is gone, and its recorder still hears of it. A confirmation takes it out of the list, and
/// out of that of the staff, also after a restore.
#[test]
fn a_deletion_stays_in_the_list_until_its_recorder_has_confirmed_it() {
    let mut server = start("changes-confirm");
    let gone = call(&server, "a@pbx", Some("relay-1"));
    let nobody = call(&server, "b@pbx", None);
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    delete(&server, &gone);
    delete(&server, &nobody);
    assert_eq!(word(&server, &gone).as_deref(), Some("deleted"));
    assert_eq!(
        (&agreed(&server, &gone)["state"], agreed(&server, &gone).get("held")),
        (&json!("deleted"), None)
    );
    let waits = |server: &Server| -> Vec<Value> {
        let holds = server.get("staff", "/v1/holds");
        let all = holds["unconfirmed"]["recordings"].as_array().expect("a list");
        assert_eq!(holds["unconfirmed"]["count"], all.len());
        all.iter().map(|one| one["session"].clone()).collect()
    };
    assert_eq!(waits(&server).len(), 2);
    let at = place(&server, &gone);
    for (role, status, code) in [("recorder", 403, "not-yours"), ("staff", 403, "no-right")] {
        let body = json!({"what": "deleted", "place": at});
        let said = server.post(role, &format!("/v1/recordings/{gone}/done"), &body);
        assert_eq!(said, refused(status, code), "{role}");
    }
    assert_eq!(done(&server, &gone, "erased", &at), refused(409, "changed"));
    assert_eq!(done(&server, &gone, "deleted", &json!("x")), refused(400, "bad-place"));
    assert_eq!(done(&server, &gone, "deleted", &at).expect("taken")["done"], true);
    assert_eq!(done(&server, &gone, "deleted", &at).expect("again")["already"], true);
    assert_eq!(word(&server, &gone), None);
    assert_eq!(agreed(&server, &gone)["recording_removed"], true);
    // Nobody knows who recorded the other one, so staff look for it.
    assert_eq!(waits(&server), [json!(nobody)]);
    let holds = server.get("staff", "/v1/holds");
    let body = json!({
        "what": "deleted", "place": holds["unconfirmed"]["recordings"][0]["place"], "by": "Ann",
    });
    let path = format!("/v1/recordings/{nobody}/looked-at");
    server.post("staff", &path, &body).expect("taken");
    assert_eq!(waits(&server), [] as [Value; 0]);
    server.restart(|files| files.restore(&backup));
    assert_eq!(word(&server, &gone), None, "the stop log has it");
    assert_eq!(waits(&server), [] as [Value; 0]);
}

/// In doubt a file stays: a hold goes before a deletion and an erasure.
#[test]
fn a_hold_goes_before_a_deletion_in_the_list() {
    let server = start("changes-held");
    let call = call(&server, "a@pbx", Some("relay-1"));
    hold(&server, &call, true);
    delete(&server, &call);
    assert_eq!(word(&server, &call).as_deref(), Some("held"));
    let answer = agreed(&server, &call);
    assert_eq!((&answer["state"], &answer["held"]), (&json!("deleted"), &json!(true)));
    let before = place(&server, &call);
    hold(&server, &call, false);
    assert_eq!(word(&server, &call).as_deref(), Some("deleted"));
    assert_eq!(done(&server, &call, "deleted", &before), refused(409, "changed"));
    let unconfirmed =
        |server: &Server| server.get("staff", "/v1/holds")["unconfirmed"]["count"].clone();
    assert_eq!(unconfirmed(&server), 1);
    hold(&server, &call, true);
    assert_eq!(unconfirmed(&server), 0, "nobody is asked to remove what is on hold");
    let held = place(&server, &call);
    assert_eq!(done(&server, &call, "deleted", &held), refused(409, "changed"));
    hold(&server, &call, false);
    let now = place(&server, &call);
    done(&server, &call, "deleted", &now).expect("taken");
}

/// The call began after the backup, so the copy has nothing of it but these acts. What keeps the file
/// is there again too, and only its end lets the file go.
#[test]
fn what_keeps_a_file_keeps_it_when_the_copy_lacks_the_call() {
    for way in ["hold", "dispute", "all-calls", "deleted-first"] {
        let mut server = start(&format!("changes-lacks-{way}"));
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        let begun = server.call(Some(JOHN), JOHNS_NUMBER);
        // The data of a call that goes on stays after its deletion, without a hold.
        let call = if way == "deleted-first" {
            call_that_goes_on(&server, "a@pbx", Some("relay-1"))
        } else {
            call(&server, "a@pbx", Some("relay-1"))
        };
        match way {
            "hold" => hold(&server, &call, true),
            "dispute" => {
                let whose = json!({"session": call, "party": 0});
                server.post("website", "/v1/disputes", &whose).expect("opened");
            }
            // On a line that is surely his John says that it was not him, of all of his calls.
            _ => {
                server.john_confirms(&begun, &json!({"party": 0, "link": true}));
                if way == "deleted-first" {
                    delete(&server, &call);
                }
                let whose = json!({"session": begun, "party": 0});
                server.post("website", "/v1/disputes", &whose).expect("opened");
            }
        }
        if way != "deleted-first" {
            delete(&server, &call);
        }
        assert_eq!(word(&server, &call).as_deref(), Some("held"), "{way}");
        server.restart(|files| files.restore(&backup));
        assert_eq!(word(&server, &call).as_deref(), Some("held"), "{way}: after the restore");
        let answer = agreed(&server, &call);
        assert_eq!((&answer["state"], &answer["held"]), (&json!("deleted"), &json!(true)), "{way}");
        let next = list(&server, None)["next"].as_str().expect("a place").to_owned();
        assert_eq!(server.get("staff", "/v1/holds")["unconfirmed"]["count"], 0, "{way}");
        if way == "hold" {
            // Staff find it, with its reason.
            let one = server.get("staff", "/v1/holds")["holds"][0].clone();
            assert_eq!((&one["session"], &one["reason"]), (&json!(call), &json!("billing")));
            hold(&server, &call, false);
        } else {
            let holds = server.get("staff", "/v1/holds");
            let name = holds["holds"][0]["dispute"].as_str().expect("a dispute");
            let body = json!({"by": "Ann", "reason": "x", "outcome": "same-person"});
            server.post("staff", &format!("/v1/disputes/{name}/close"), &body).expect("closed");
        }
        let news = words(&list(&server, Some(&next)));
        assert!(news.contains(&(call.clone(), "deleted".to_owned())), "{way}: {news:?}");
        assert_eq!(agreed(&server, &call).get("held"), None, "{way}");
    }
    nothing_keeps_a_file_that_is_gone();
}

/// The recorder said that it is gone, before anybody disputed anything.
fn nothing_keeps_a_file_that_is_gone() {
    let mut server = start("changes-lacks-gone");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let begun = server.call(Some(JOHN), JOHNS_NUMBER);
    let gone = call(&server, "a@pbx", Some("relay-1"));
    server.john_confirms(&begun, &json!({"party": 0, "link": true}));
    delete(&server, &gone);
    done(&server, &gone, "deleted", &place(&server, &gone)).expect("taken");
    let whose = json!({"session": begun, "party": 0});
    server.post("website", "/v1/disputes", &whose).expect("opened");
    server.restart(|files| files.restore(&backup));
    let answer = agreed(&server, &gone);
    assert_eq!((&answer["state"], answer.get("held")), (&json!("deleted"), None));
    assert_eq!(answer["recording_removed"], true);
    assert_eq!(word(&server, &gone), None);
}

/// John agreed in this call after the backup, and then says of all of his calls that it was not him. The
/// copy has the call without his yes. His name on the line is enough to keep the file and the data, and the
/// end of the dispute lets both go.
#[test]
fn a_dispute_about_all_keeps_a_call_whose_yes_a_copy_lacks() {
    for (is_asked_first, outcome) in
        [(true, "same-person"), (false, "same-person"), (false, "other-person")]
    {
        let way = format!("{is_asked_first}-{outcome}");
        let mut server = start(&format!("changes-lost-yes-{way}"));
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&his, &json!({"party": 0, "link": true}));
        let body = json!({
            "call_ids": ["a@pbx"], "recorder": "relay-1",
            "parties": [{"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER}],
        });
        let begun = server.post("switchboard", "/v1/sessions", &body).expect("begun");
        let call = begun["session"].as_str().expect("a name").to_owned();
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        server.press(&call, 0, &json!({"record": true})).expect("filed");
        if is_asked_first {
            delete(&server, &call);
        }
        let whose = json!({"session": his, "party": 0});
        let opened = server.post("website", "/v1/disputes", &whose).expect("opened");
        if !is_asked_first {
            delete(&server, &call);
        }
        assert_eq!(word(&server, &call).as_deref(), Some("held"), "{way}");
        server.restart(|files| files.restore(&backup));
        assert_eq!(word(&server, &call).as_deref(), Some("held"), "{way}: in the copy");
        assert_eq!(agreed(&server, &call)["held"], true, "{way}");
        let end = format!("/v1/sessions/{call}/end");
        server.post("switchboard", &end, &json!({})).expect("over");
        server.restart(|_| ());
        let body_of_deletion = json!({"by": "Ann", "reason": "asked"});
        let path = format!("/v1/sessions/{call}/delete");
        let told = server.post("staff", &path, &body_of_deletion).expect("told");
        assert_eq!(told["own_data"], json!({"state": "held", "why": "dispute"}), "{way}");
        let next = list(&server, None)["next"].as_str().expect("a place").to_owned();
        let calls = if outcome == "other-person" { json!([call]) } else { json!([]) };
        let body = json!({"by": "Ann", "reason": "x", "outcome": outcome, "calls": calls});
        let name = opened["dispute"].as_str().expect("a name");
        server.post("staff", &format!("/v1/disputes/{name}/close"), &body).expect("closed");
        let news = words(&list(&server, Some(&next)));
        assert!(news.contains(&(call.clone(), "deleted".to_owned())), "{way}: {news:?}");
        assert_eq!(agreed(&server, &call).get("held"), None, "{way}");
        server.restart(|_| ());
        let told = server.post("staff", &path, &body_of_deletion).expect("told");
        assert_eq!(told["own_data"]["state"], "removed", "{way}");
    }
}

/// Somebody else of the call was erased, and the copy lacks it. Whether the dispute of John or the
/// erasure comes first, the file stays until it is closed.
/// One about this call alone keeps it by itself, and the two about all calls by what the erasure or the
/// dispute looks for.
#[test]
fn a_dispute_keeps_a_file_from_an_erasure_when_the_copy_lacks_the_call() {
    for (way, about_all) in [("first", false), ("first", true), ("later", true)] {
        let mut server = start(&format!("changes-lacks-erased-{way}-{about_all}"));
        server.put("per_jane", &json!([]));
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&his, &json!({"party": 0, "link": true}));
        let body = json!({
            "call_ids": ["a@pbx"], "recorder": "relay-1",
            "parties": [{"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER},
                {"kind": "human", "taken_for": "per_jane"}],
        });
        let begun = server.post("switchboard", "/v1/sessions", &body).expect("begun");
        let call = begun["session"].as_str().expect("a name").to_owned();
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
        let dispute = |server: &Server| {
            let one = if about_all { &his } else { &call };
            let whose = json!({"session": one, "party": 0});
            server.post("website", "/v1/disputes", &whose).expect("opened")
        };
        let erase_jane = |server: &Server| {
            server.send("customers", "DELETE", "/v1/people/per_jane", &Value::Null).expect("erased")
        };
        let opened = if way == "first" {
            let opened = dispute(&server);
            erase_jane(&server);
            opened
        } else {
            erase_jane(&server);
            dispute(&server)
        };
        server.restart(|files| files.restore(&backup));
        assert_eq!(word(&server, &call).as_deref(), Some("held"), "{way} {about_all}");
        let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
        let body = json!({"by": "Ann", "reason": "x", "outcome": "same-person"});
        server.post("staff", &path, &body).expect("closed");
        assert_eq!(word(&server, &call).as_deref(), Some("erased"), "{way} {about_all}");
    }
}

/// A backup opens the server, and what came after it can have been a hold.
#[test]
fn an_erasure_waits_after_a_release_that_can_have_lost_a_hold() {
    let mut server = start("changes-erased-lost");
    let done_before = call(&server, "b@pbx", Some("relay-1"));
    let call = call(&server, "a@pbx", Some("relay-1"));
    erase(&server);
    assert_eq!(word(&server, &call).as_deref(), Some("erased"));
    done(&server, &done_before, "erased", &place(&server, &done_before)).expect("taken");
    let log = server.files.place.join("stop-log").join("stops.log");
    server.restart(|_| {
        let good = std::fs::read(&log).expect("the stop log");
        std::fs::write(&log, [&good[..], b"1 - x y\n"].concat()).expect("written");
    });
    let release = json!({"by": "Ann", "reason": "looked at it", "database": "restored"});
    server.open(&release).expect("released");
    assert_eq!(word(&server, &call).as_deref(), Some("held"));
    assert_ne!(word(&server, &done_before).as_deref(), Some("held"), "nothing waits there");
    let end = json!({"by": "Ann", "reason": "can-be-lost"});
    server.post("staff", &format!("/v1/sessions/{call}/hold/end"), &end).expect("ended");
    assert_eq!(word(&server, &call).as_deref(), Some("erased"));
}

/// The word is another one than for a deletion, and what the other party says later comes too.
#[test]
fn an_erasure_has_its_own_word_and_a_second_one_is_not_covered() {
    let server = start("changes-erased");
    let call = call(&server, "a@pbx", Some("relay-1"));
    erase(&server);
    assert_eq!(word(&server, &call).as_deref(), Some("erased"));
    let answer = agreed(&server, &call);
    assert_eq!((&answer["state"], &answer["erased"]), (&json!("ok"), &json!([0])));
    let before = place(&server, &call);
    let whose = json!({"session": call, "party": 1});
    server.post("website", "/v1/withdrawals", &whose).expect("filed");
    assert_eq!(word(&server, &call).as_deref(), Some("erased"));
    assert_eq!(done(&server, &call, "erased", &before), refused(409, "changed"));
    let now = place(&server, &call);
    done(&server, &call, "erased", &now).expect("taken");
    assert_eq!(word(&server, &call).as_deref(), Some("check"));
    assert_eq!(agreed(&server, &call)["erased"], json!([0]), "whoever asks later hears it too");
    delete(&server, &call);
    assert_eq!(word(&server, &call).as_deref(), Some("deleted"));
}

/// A copy of the data has the same calls, so it needs another name.
#[test]
fn a_server_without_a_name_has_no_list() {
    let server = Server::plain("changes-no-name", RULES);
    let path = "/v1/recordings/changes?recorder=relay-1";
    let answer = server.send("files", "GET", path, &Value::Null);
    assert_eq!(answer, refused(409, "no-name"));
    let server = start("changes-other-recorder");
    let path = "/v1/recordings/changes?recorder=relay-2";
    let answer = server.send("files", "GET", path, &Value::Null);
    assert_eq!(answer, refused(403, "not-yours"));
    // A token for no recorder could not say that a file is gone.
    let path = "/v1/recordings/changes?recorder=relay-1";
    assert_eq!(server.send("recorder", "GET", path, &Value::Null), refused(403, "not-yours"));
}

/// The numbers of before say nothing any more. A deletion of a call that the copy lacks is in the list.
#[test]
fn after_a_restore_the_list_begins_again() {
    let mut server = start("changes-restore");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let gone = call(&server, "a@pbx", Some("relay-1"));
    let next = list(&server, None)["next"].as_str().expect("a place").to_owned();
    delete(&server, &gone);
    let at = place(&server, &gone);
    server.restart(|files| files.restore(&backup));
    let after = list(&server, Some(&next));
    assert_eq!(after["again"], true);
    assert_eq!(words(&after), [(gone.clone(), "deleted".to_owned())]);
    assert_eq!(agreed(&server, &gone)["state"], "deleted");
    assert_eq!(done(&server, &gone, "deleted", &at), refused(409, "changed"));
    let next = after["next"].as_str().expect("a place");
    assert_eq!(list(&server, Some(next)).get("again"), None);
}

/// One number can be that of many calls, so a page can end between two of them.
#[test]
fn a_page_can_end_between_two_calls_with_one_number() {
    let mut server = start("changes-pages");
    let first = call(&server, "a@pbx", Some("relay-1"));
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2500)
            INSERT INTO session (id, began, ended, changed, recorder)
            SELECT printf('ses_%022d', i), began, ended, changed, recorder FROM n, session
            WHERE id = ?1";
        assert_eq!(database.execute(sql, [&first]).expect("written"), 2500);
    });
    let (mut found, mut next) = (Vec::new(), None);
    loop {
        let page = list(&server, next.as_deref());
        found.extend(words(&page).into_iter().map(|(call, _)| call));
        next = Some(page["next"].as_str().expect("a place").to_owned());
        if page["more"] == false {
            break;
        }
    }
    found.sort();
    found.dedup();
    assert_eq!(found.len(), 2501);
}

/// What nobody has confirmed stays when the call is too old. What was confirmed stays for 90 days at
/// least: a backup of the recordings can bring the file back.
#[test]
fn a_confirmed_deletion_goes_by_age_and_no_other_one() {
    let rules = format!("{RULES}[keep]\nrecord_days = 1\n");
    let mut server = named(Server::plain("changes-age", &rules));
    let (told, other) =
        (call(&server, "a@pbx", Some("relay-1")), call(&server, "b@pbx", Some("relay-1")));
    delete(&server, &told);
    delete(&server, &other);
    let at = place(&server, &told);
    done(&server, &told, "deleted", &at).expect("taken");
    let path = server.files.place.join("data").join("consent.sqlite");
    let has = |call: &str| -> bool {
        let database = rusqlite::Connection::open(&path).expect("the database");
        let sql = "SELECT EXISTS (SELECT 1 FROM recording WHERE session = ?1)";
        database.query_row(sql, [call], |row| row.get(0)).expect("yes or no")
    };
    server.advance_and_confirm(80 * DAY);
    server.restart(|_| ());
    assert!(has(&told) && has(&other));
    server.advance_and_confirm(20 * DAY + MINUTE);
    server.restart(|_| ());
    assert!(!has(&told), "it was confirmed 100 days ago");
    assert_eq!(word(&server, &other).as_deref(), Some("deleted"));
}
