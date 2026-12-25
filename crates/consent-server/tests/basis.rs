// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What is made from a recording, and what may be kept of a call without a yes.

mod common;

use common::{DAY, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, Server, text, why};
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
    // In a later answer the text alone can be chosen, and no summary comes with it.
    server.press(&call, 0, &json!({"transcribe": true})).expect("filed");
    assert!(server.is_yes(&call, "transcribe"));
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    assert_eq!(server.why(&call, "analyze"), ["source-withdrawn"]);
}

#[test]
fn in_one_answer_the_no_to_the_recording_wins() {
    let server = start("one-answer");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &json!({"record": false, "transcribe": true})).expect("filed");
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
    assert_eq!(server.why(&call, "transcribe"), ["withdrawn"]);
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
    let renew = format!("/v1/decisions/{}/renew", answer["decision"].as_str().expect("a name"));
    withdraw(&server, &call, "call-data");
    let answer = server.post("recorder", &renew, &json!({})).expect("a no");
    assert_eq!((why(&answer), bases(&answer).len()), (vec!["withdrawn".to_owned()], 2));

    // A server that is not sure of itself offers nothing.
    server.advance(-HOUR);
    let answer = server.ask(&call, "call-data");
    assert_eq!((why(&answer), bases(&answer).len()), (vec!["not-ready".to_owned()], 0));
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
