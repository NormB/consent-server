// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What is made from a recording, and what may be kept of a call without a yes.

mod common;

use common::{DAY, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, MINUTE, Server, text, why};
use consent_client::{Client, Error, Field, MayKeep, Settings, boot_time};
use consent_server::verify;
use serde_json::{Value, json};

/// Two bases for call data, both until so many days from now. Everything needs the line alone.
fn rules(days: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let now = i64::try_from(now.expect("a time").as_millis()).expect("a time");
    let review = text(u64::try_from(now + days * DAY).expect("a time"));
    let review = &review[..10];
    format!(
        "version = 1
        operator = 'Example Bank'
        [purpose.record]
        about = 'participant'
        [purpose.transcribe]
        about = 'participant'
        [purpose.analyze]
        about = 'participant'
        from = 'transcribe'
        [purpose.call-data]
        about = 'participant'
        [basis.billing]
        lawful_basis = 'legal_obligation'
        fields = ['from', 'to', 'start', 'duration']
        days = 180
        document = 'invoices, section 2'
        responsible = 'role:billing'
        review = {review}
        [basis.fraud]
        lawful_basis = 'legitimate_interests'
        fields = ['ip', 'user_agent']
        days = 30
        document = 'assessment 7'
        responsible = 'role:security'
        review = {review}"
    )
}

fn start(name: &str) -> Server {
    Server::with_rules(name, &rules(300))
}

/// The names of the other bases in an answer.
fn bases(answer: &Value) -> Vec<&str> {
    let list = answer["other_basis"].as_array().map(Vec::as_slice).unwrap_or_default();
    list.iter().map(|basis| basis["name"].as_str().expect("a name")).collect()
}

fn withdraw(server: &Server, session: &str, purpose: &str) {
    let stop = json!({"session": session, "party": 0, "purpose": purpose});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
}

#[test]
fn a_no_to_the_recording_ends_its_transcript_and_what_is_made_from_that() {
    let server = start("sources");
    let call = server.call(None, JANES_NUMBER);
    let all = json!({"record": true, "transcribe": true, "analyze": true});
    let filed = server.press(&call, 0, &all).expect("filed");
    let records = filed["records"].as_array().expect("a list");
    let record = records.iter().find(|one| one["purpose"] == "record").expect("the record");
    let record = record["handle"].as_str().expect("a name");
    let answer = server.ask(&call, "analyze");
    assert_eq!(answer["allow"], true, "{answer}");
    let sources = answer["sources"].as_array().expect("a list");
    let named: Vec<_> = sources.iter().map(|one| &one["purpose"]).collect();
    assert_eq!(named, ["transcribe", "record"]);
    assert_eq!(sources[1]["record"], record);
    // Whoever looks for the use of the recording finds the summary too.
    let used = server.get("staff", &format!("/v1/records/{record}/decisions"));
    assert_eq!(used["decisions"][0]["decision"], answer["decision"]);

    withdraw(&server, &call, "record");
    for purpose in ["transcribe", "analyze"] {
        assert_eq!(server.why(&call, purpose), ["source-withdrawn"], "{purpose}");
    }
    let renew = format!("/v1/decisions/{}/renew", answer["decision"].as_str().expect("a name"));
    assert_eq!(server.post("recorder", &renew, &json!({})).expect("a no")["allow"], false);
    let agreed = format!("/v1/sessions/{call}/agreed");
    let agreed = server.post("recorder", &agreed, &json!({"purpose": "transcribe"}));
    let agreed = &agreed.expect("an answer")["intervals"];
    assert!(agreed[0]["until"].is_string() && agreed[1].is_null(), "{agreed}");
    // A yes to the recording alone brings no transcript back.
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    assert_eq!(server.why(&call, "transcribe"), ["source-withdrawn"]);
    // With both the transcript is there again, and no summary comes with it.
    server.press(&call, 0, &json!({"transcribe": true})).expect("filed");
    assert!(server.is_yes(&call, "transcribe"));
    assert_eq!(server.why(&call, "analyze"), ["source-withdrawn"]);
}

/// What was said is one thing: who did not agree to the recording did not agree to its text.
#[test]
fn a_transcript_needs_a_yes_to_the_recording_that_holds() {
    let server = start("needs-source");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"transcribe": true, "analyze": true})).expect("filed");
    for purpose in ["transcribe", "analyze"] {
        assert_eq!(server.why(&call, purpose), ["source-missing"], "{purpose}");
    }
    server.advance(MINUTE);
    let from = server.time();
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    let answer = server.ask(&call, "transcribe");
    assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &Value::Null), "{answer}");
    assert!(server.is_yes(&call, "analyze"));
    // Only from then on.
    let agreed = format!("/v1/sessions/{call}/agreed");
    let agreed = server.post("recorder", &agreed, &json!({"purpose": "transcribe"}));
    let agreed = agreed.expect("told");
    // The texts of two times are in their order.
    let begins = agreed["intervals"][0]["from"].as_str().expect("a time");
    assert!(begins >= from.as_str() && agreed["intervals"][1].is_null(), "{agreed}");
}

/// Nothing that is there vanishes by the update: a yes from before it in a call from before it means what
/// it meant. A later one, and one in a later call, needs the one to the recording.
#[test]
fn a_call_of_before_the_update_keeps_the_rule_of_then() {
    let server = start("old-rule");
    let (call, later) = (server.call(None, JANES_NUMBER), server.call(None, JANES_NUMBER));
    server.press(&call, 0, &json!({"transcribe": true, "analyze": true})).expect("filed");
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql = "UPDATE session SET old = 1; UPDATE head SET old_until = seq;";
    database.execute_batch(sql).expect("written");
    for purpose in ["transcribe", "analyze"] {
        let answer = server.ask(&call, purpose);
        assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &json!(true)));
    }
    let new = server.call(None, JANES_NUMBER);
    for call in [&later, &new] {
        server.press(call, 0, &json!({"transcribe": true})).expect("filed");
        assert_eq!(server.why(call, "transcribe"), ["source-missing"]);
    }
    // A no to the recording stops it as before, and with a yes to both it has no old rule.
    withdraw(&server, &call, "record");
    assert_eq!(server.why(&call, "transcribe"), ["source-withdrawn"]);
    server.press(&call, 0, &json!({"record": true, "transcribe": true})).expect("filed");
    assert_eq!(server.ask(&call, "transcribe")["old_rule"], Value::Null);
}

#[test]
fn in_one_answer_the_no_to_the_recording_wins() {
    let server = start("one-answer");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": false, "transcribe": true})).expect("filed");
    assert_eq!(server.why(&call, "transcribe"), ["source-refused"]);
    server.press(&call, 0, &json!({"record": true})).expect("filed");
    assert_eq!(server.why(&call, "transcribe"), ["source-refused"]);
    server.press(&call, 0, &json!({"transcribe": true})).expect("filed");
    assert!(server.is_yes(&call, "transcribe"), "this is another answer");
}

/// "Stop the recordings", and then "delete me": that must not end in a transcript.
#[test]
fn an_erasure_brings_no_transcript_of_a_stopped_recording_back() {
    let server = start("erase-source");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&call, 0, &json!({"transcribe": true})).expect("filed");
    let other = server.call(Some(JOHN), JANES_NUMBER);
    withdraw(&server, &other, "record");
    assert_eq!(server.why(&call, "transcribe"), ["source-withdrawn"]);
    let path = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    assert_eq!(server.why(&call, "transcribe"), ["source-withdrawn"]);
}

#[test]
fn another_basis_stands_beside_a_no_to_call_data_and_nowhere_else() {
    let server = start("other-basis");
    let call = server.call(None, JANES_NUMBER);
    let answer = server.ask(&call, "call-data");
    assert_eq!(why(&answer), ["no-record"]);
    let expected = json!([
        {"name": "billing", "lawful_basis": "legal_obligation", "days": 180,
            "fields": ["from", "to", "start", "duration"]},
        {"name": "fraud", "lawful_basis": "legitimate_interests", "days": 30,
            "fields": ["ip", "user_agent"]},
    ]);
    assert_eq!(answer["other_basis"], expected);
    // Also if nobody knows who is there, but not beside a no to anything else.
    let unknown = server.call_of(&json!([{"kind": "unknown"}]));
    let answer = server.ask(&unknown, "call-data");
    assert_eq!((why(&answer), bases(&answer).len()), (vec!["parties-not-known".to_owned()], 2));
    assert!(server.ask(&call, "record").get("other_basis").is_none());

    server.press(&call, 0, &json!({"call-data": true})).expect("filed");
    let answer = server.ask(&call, "call-data");
    assert_eq!((&answer["allow"], answer.get("other_basis")), (&json!(true), None));
    assert_eq!(answer["fields"], json!(["start", "duration", "outcome", "call_id"]));
    let of_party = json!({
        "parties": [0], "fields": ["from", "to", "ip", "user_agent", "stir_result", "account"],
    });
    assert_eq!(answer["party_fields"], of_party);
    assert_eq!((&answer["places"], &answer["programs"]), (&json!(2), &json!([1])));
    let renew = format!("/v1/decisions/{}/renew", answer["decision"].as_str().expect("a name"));
    withdraw(&server, &call, "call-data");
    let answer = server.post("recorder", &renew, &json!({})).expect("a no");
    assert_eq!((why(&answer), bases(&answer).len()), (vec!["withdrawn".to_owned()], 2));
    assert_eq!((&answer["places"], &answer["programs"]), (&json!(2), &json!([1])));

    // A server that is not sure of itself offers nothing.
    server.advance(-HOUR);
    let answer = server.ask(&call, "call-data");
    assert_eq!((why(&answer), bases(&answer).len()), (vec!["not-ready".to_owned()], 0));
    assert_eq!((&answer["places"], &answer["programs"]), (&json!(2), &json!([1])));
    assert!(server.ask(&call, "record").get("places").is_none());
}

#[test]
fn a_basis_ends_with_its_review() {
    let server = Server::with_rules("review", &rules(2));
    let call = server.call(None, JANES_NUMBER);
    assert_eq!(bases(&server.ask(&call, "call-data")).len(), 2);
    server.advance(3 * DAY);
    let answer = server.ask(&call, "call-data");
    assert_eq!((why(&answer), bases(&answer).len()), (vec!["no-record".to_owned()], 0));
}

#[test]
fn the_journal_has_each_basis_with_a_signature() {
    let mut server = start("signed-basis");
    let journal = server.get("staff", "/v1/journal");
    let entry = &journal["entries"][0];
    let body = entry["text"].as_str().expect("a text");
    let body: Value = serde_json::from_str(body).expect("JSON");
    assert_eq!(body["event"], "rules");
    let billing = &body["record"]["basis"][0];
    assert_eq!(billing["name"], "billing");
    assert_eq!(billing["document"], "invoices, section 2");
    assert_eq!(billing["responsible"], "role:billing");
    assert!(billing["review"].is_string() && entry["signed"].is_string(), "{entry}");
    server.stop();
    let found = verify(&server.files.place.join("data"), None, None).expect("a good journal");
    assert_eq!((found.entries, found.signed), (1, 1), "{found}");
}

#[test]
fn an_objection_ends_a_legitimate_interest_and_nothing_else() {
    let server = start("objection");
    let call = server.call(None, JANES_NUMBER);
    let filed = server.press(&call, 0, &json!({"record": true})).expect("filed");
    let object = |server: &Server, body: &Value| {
        server.post("website", "/v1/objections", body).expect("done")
    };
    let body = json!({"reference": filed["reference"], "call_date": &server.time()[..10]});
    let answer = object(&server, &body);
    assert_eq!((&answer["done"], &answer["reached"]), (&json!(true), &json!("conversation")));
    assert_eq!((&answer["second_copy"], bases(&answer)), (&json!(true), vec!["billing"]));
    let offered = |server: &Server, call: &str| {
        let answer = server.ask(call, "call-data");
        bases(&answer).into_iter().map(ToOwned::to_owned).collect::<Vec<_>>()
    };
    assert_eq!(offered(&server, &call), ["billing"]);
    assert!(server.is_yes(&call, "record"), "it takes no yes back");
    let other = server.call(None, JANES_NUMBER);
    assert_eq!(offered(&server, &other), ["billing", "fraud"]);

    // The same again is the same objection. Staff can overrule it, with a fixed reason.
    let id = answer["objection"].as_str().expect("a name").to_owned();
    assert_eq!(object(&server, &body)["objection"], id.as_str());
    let path = format!("/v1/objections/{id}");
    assert_eq!(server.get("staff", &path)["overruled"], Value::Null);
    let overrule = |server: &Server, role: &str, reason: &str| {
        let body = json!({"by": "per_staff", "reason": reason, "note": "case 12"});
        server.post(role, &format!("{path}/overrule"), &body)
    };
    let refused = |status, code: &str| Err((status, code.to_owned()));
    assert_eq!(overrule(&server, "website", "legal-claims"), refused(403, "no-right"));
    assert_eq!(overrule(&server, "staff", "we want it"), refused(400, "bad-request"));
    overrule(&server, "staff", "legal-claims").expect("overruled");
    assert_eq!(overrule(&server, "staff", "legal-claims"), refused(409, "overruled"));
    assert_eq!(server.get("staff", &path)["overruled"], "legal-claims");
    assert_eq!(offered(&server, &call), ["billing", "fraud"]);

    for (body, status, code) in [
        (json!({"session": call}), 400, "bad-objection"),
        (json!({"session": call, "party": 7}), 404, "unknown-party"),
        (json!({"session": call, "party": 0, "note": "x"}), 400, "bad-request"),
    ] {
        assert_eq!(server.post("website", "/v1/objections", &body), refused(status, code));
    }
    let body = json!({"session": call, "party": 0});
    assert_eq!(server.post("recorder", "/v1/objections", &body), refused(403, "no-right"));

    // Whoever wants the call deleted wants this too.
    let body = json!({
        "reference": filed["reference"], "call_date": &server.time()[..10], "delete": true,
    });
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    server.post("website", "/v1/withdrawals", &body).expect("deleted");
    let answer = server.ask(&call, "call-data");
    assert_eq!((why(&answer), bases(&answer)), (vec!["deleted".to_owned()], vec!["billing"]));
    // Of a call that is gone there is nothing left to object to, and that is no error.
    let body = json!({"reference": filed["reference"], "call_date": &server.time()[..10]});
    let answer = object(&server, &body);
    assert_eq!((&answer["done"], answer.get("objection")), (&json!(true), None), "{answer}");
}

#[test]
fn an_objection_counts_while_the_server_is_not_sure_of_itself_and_names_no_basis() {
    let server = start("objection-clock");
    let call = server.call(None, JANES_NUMBER);
    server.advance(-HOUR);
    let body = json!({"session": call, "party": 0});
    let answer = server.post("website", "/v1/objections", &body).expect("done");
    assert!(answer["objection"].is_string() && answer.get("other_basis").is_none(), "{answer}");
    server.advance(HOUR + DAY);
    assert_eq!(bases(&server.ask(&call, "call-data")), ["billing"]);
}

#[test]
fn an_objection_reaches_all_calls_of_a_person_and_outlives_a_restore_and_them() {
    let mut server = start("objection-person");
    server.john_is_known();
    let first = server.call(Some(JOHN), JOHNS_NUMBER);
    let janes = server.call(None, JANES_NUMBER);
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let second = server.call(Some(JOHN), JANES_NUMBER);
    let body = json!({"session": second, "party": 0});
    let answer = server.post("website", "/v1/objections", &body).expect("done");
    assert_eq!(answer["reached"], "person");
    let check = |server: &Server| {
        for (call, expected) in [(&first, &["billing"][..]), (&janes, &["billing", "fraud"][..])] {
            assert_eq!(bases(&server.ask(call, "call-data")), expected);
        }
    };
    check(&server);
    server.restart(|files| files.restore(&backup));
    check(&server);
    let path = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    check(&server);
    server.restart(|files| files.restore(&backup));
    check(&server);
}

/// The older copy has not the second call, so the erasure there cannot name its line.
#[test]
fn an_objection_of_somebody_erased_in_an_older_copy_holds_in_a_newer_one() {
    let mut server = start("objection-copies");
    server.john_is_known();
    let copy = |server: &mut Server| {
        server.stop();
        let copy = server.files.back_up();
        server.restart(|_| ());
        copy
    };
    let first = server.call(Some(JOHN), JOHNS_NUMBER);
    let body = json!({"session": first, "party": 0});
    let answer = server.post("website", "/v1/objections", &body).expect("done");
    assert_eq!(answer["reached"], "person");
    let older = copy(&mut server);
    let second = server.call(Some(JOHN), JANES_NUMBER);
    let janes = server.call(None, JANES_NUMBER);
    let newer = copy(&mut server);
    server.restart(|files| files.restore(&older));
    let path = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    server.restart(|files| files.restore(&newer));
    for _ in 0..2 {
        for call in [&first, &second] {
            assert_eq!(bases(&server.ask(call, "call-data")), ["billing"]);
        }
        assert_eq!(bases(&server.ask(&janes, "call-data")), ["billing", "fraud"]);
        server.restart(|_| ());
    }
}

/// Somebody in John's name objects. It was not John, and it is still an objection.
#[test]
fn an_objection_stays_with_its_line_when_the_name_goes() {
    let server = start("objection-line");
    server.john_is_known();
    let [(overruled, _), (kept, last)] = [true, false].map(|is_overruled| {
        let call = server.call(Some(JOHN), JANES_NUMBER);
        let body = json!({"session": call, "party": 0});
        let answer = server.post("website", "/v1/objections", &body).expect("done");
        assert_eq!(answer["reached"], "person");
        let id = answer["objection"].as_str().expect("a name").to_owned();
        let again = server.post("website", "/v1/objections", &body).expect("done");
        assert_eq!(again["objection"], id.as_str());
        if is_overruled {
            let path = format!("/v1/objections/{id}/overrule");
            let body = json!({"by": "A. Clerk", "reason": "legal-claims"});
            server.post("staff", &path, &body).expect("overruled");
        }
        let body = json!({"session": call, "party": 0, "about": call});
        let opened = server.post("website", "/v1/disputes", &body).expect("a dispute");
        let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
        let body = json!({"by": "A. Clerk", "reason": "asked", "outcome": "other-person"});
        server.post("staff", &path, &body).expect("closed");
        (call, id)
    });
    assert_eq!(bases(&server.ask(&kept, "call-data")), ["billing"]);
    // The one in his name was overruled, and that of the line with it.
    assert_eq!(bases(&server.ask(&overruled, "call-data")), ["billing", "fraud"]);
    // What is said about John later does not concern whoever used his name.
    let body = json!({"by": "A. Clerk", "reason": "legal-claims"});
    server.post("staff", &format!("/v1/objections/{last}/overrule"), &body).expect("overruled");
    assert_eq!(bases(&server.ask(&kept, "call-data")), ["billing"]);
}

#[test]
fn a_program_keeps_only_what_a_basis_or_a_yes_lists() {
    let server = start("may-keep");
    let call = server.call(None, JANES_NUMBER);
    let within = std::time::Duration::from_secs(10);
    let ask = || server.client("recorder").may_keep(&call, "my archive", within);
    let MayKeep::Fields(bases) = ask().expect("an answer") else { panic!("nobody agreed") };
    let named: Vec<_> = bases.iter().map(|one| (one.name.as_str(), one.days)).collect();
    assert_eq!(named, [("billing", 180), ("fraud", 30)]);
    assert_eq!(bases[0].fields, [Field::From, Field::To, Field::Start, Field::Duration]);
    assert_eq!(bases[1].fields, [Field::Ip, Field::UserAgent]);
    assert_eq!(bases[1].lawful_basis, "legitimate_interests");

    server.press(&call, 0, &json!({"call-data": true})).expect("filed");
    let MayKeep::Full(mut agreed) = ask().expect("an answer") else { panic!("she agreed") };
    assert!(agreed.fields.contains(&Field::Start) && !agreed.fields.contains(&Field::From));
    assert!(agreed.party_fields.contains(&Field::From));
    assert_eq!(agreed.parties, [0]);
    assert_eq!(agreed.places, 2, "the other one is a program");
    assert!(agreed.held.may_use(boot_time()));

    // A server that is not sure of itself allows nothing, and an error is no answer.
    server.advance(-HOUR);
    assert!(matches!(ask(), Ok(MayKeep::NotSure)));
    let unknown = server.client("recorder").may_keep("ses_unknown", "my archive", within);
    assert!(matches!(unknown, Ok(MayKeep::NotSure)), "it does not look at a call: {unknown:?}");
    server.advance(HOUR);
    let unknown = server.client("recorder").may_keep("ses_unknown", "my archive", within);
    assert!(matches!(unknown, Err(Error::Refused { status: 404, .. })), "{unknown:?}");
}

#[test]
fn a_server_that_is_not_ready_ends_no_hold() {
    let server = start("hold-not-ready");
    let call = server.call(None, JANES_NUMBER);
    let within = std::time::Duration::from_secs(10);
    let ask = || server.client("recorder").may_keep(&call, "my archive", within);
    let path = format!("/v1/sessions/{call}/hold");
    let hold = json!({"by": "A. Clerk", "reason": "legal-hold"});
    server.post("staff", &path, &hold).expect("on hold");
    assert!(matches!(ask(), Ok(MayKeep::Held(_))));
    // With a clock that went back it is not sure of itself.
    server.advance(-HOUR);
    let answer = ask();
    assert!(matches!(answer, Ok(MayKeep::NotSure)), "{answer:?}");
    server.advance(HOUR);
    assert!(matches!(ask(), Ok(MayKeep::Held(_))));
    server.post("staff", &format!("{path}/end"), &json!({"by": "A. Clerk"})).expect("over");
    assert!(matches!(ask(), Ok(MayKeep::Fields(_))), "now it is over");
}

#[test]
fn a_server_that_does_not_answer_is_not_waited_for() {
    // It takes the connection and says nothing.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("http://{}", silent.local_addr().expect("an address"));
    let settings = Settings { allow_http: true, ..Settings::default() };
    let client = Client::new(&url, "cst_test", &settings).expect("a client");
    let start = std::time::Instant::now();
    let answer = client.may_keep("ses_1", "my archive", std::time::Duration::from_millis(200));
    assert!(matches!(answer, Err(Error::NoAnswer(_))), "{answer:?}");
    // The usual limit is 10 seconds.
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
}

#[test]
fn the_answers_for_call_data_say_who_is_there() {
    let server = start("places");
    let parties = json!([{"kind": "machine"}, {"kind": "human"}, {"kind": "unknown"}]);
    let call = server.call_of(&parties);
    let there = |answer: &Value| (answer["places"].clone(), answer["programs"].clone());
    let expected = (json!(3), json!([0]));
    // Nobody can tell yet what the third one is, so it is no program.
    assert_eq!(there(&server.ask(&call, "call-data")), expected);
    // Somebody who joins gets the next place, and it is the same one in each list.
    let other = server.call_of(&json!([{"kind": "machine"}, {"kind": "human"}]));
    for (kind, party) in [("human", 2), ("machine", 3)] {
        let path = format!("/v1/sessions/{other}/parties");
        let joined = server.post("switchboard", &path, &json!({"kind": kind})).expect("joined");
        assert_eq!(joined["party"], party);
    }
    server.press(&other, 1, &json!({"call-data": true})).expect("filed");
    let answer = server.ask(&other, "call-data");
    assert_eq!(
        (&answer["reasons"][0]["party"], there(&answer)),
        (&json!(2), (json!(4), json!([0, 3])))
    );
    server.press(&other, 2, &json!({"call-data": true})).expect("filed");
    let answer = server.ask(&other, "call-data");
    assert_eq!(answer["party_fields"]["parties"], json!([1, 2]));
    assert_eq!(
        (&answer["basis"][0]["party"], &answer["basis"][1]["party"]),
        (&json!(1), &json!(2))
    );
    let known = json!({"kind": "machine"});
    let path = format!("/v1/sessions/{call}/parties/2");
    server.post("switchboard", &path, &known).expect("known");
    let expected = (json!(3), json!([0, 2]));
    server.press(&call, 1, &json!({"call-data": true})).expect("filed");
    let answer = server.ask(&call, "call-data");
    assert_eq!((&answer["allow"], there(&answer)), (&json!(true), expected.clone()));
    let decision = format!("/v1/decisions/{}", answer["decision"].as_str().expect("a name"));
    let renew = || server.post("recorder", &format!("{decision}/renew"), &json!({}));
    assert_eq!(there(&renew().expect("an answer")), expected);
    server.post("recorder", &format!("{decision}/end"), &json!({})).expect("ended");
    let answer = renew().expect("an answer");
    assert_eq!((why(&answer), there(&answer)), (vec!["ended".to_owned()], expected));
    assert_eq!(there(&server.ask(&call, "record")), (Value::Null, Value::Null));
}

#[test]
fn a_yes_of_one_is_none_of_somebody_who_did_not_answer() {
    let one = "[purpose.call-data]\n        parties = 'one'";
    let server = Server::with_rules("part", &rules(300).replace("[purpose.call-data]", one));
    let call = server.call(None, JANES_NUMBER);
    let within = std::time::Duration::from_secs(10);
    let ask = || server.client("recorder").may_keep(&call, "my archive", within);
    server.press(&call, 0, &json!({"call-data": true})).expect("filed");
    assert!(matches!(ask(), Ok(MayKeep::Full(_))));
    let joins = json!({"kind": "human"});
    server.post("switchboard", &format!("/v1/sessions/{call}/parties"), &joins).expect("joined");
    let MayKeep::Part(agreed) = ask().expect("an answer") else { panic!("not everybody did") };
    assert_eq!((agreed.parties, agreed.places), (vec![0], 3));
    server.press(&call, 2, &json!({"call-data": true})).expect("filed");
    assert!(matches!(ask(), Ok(MayKeep::Full(_))));
}
