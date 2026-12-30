// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Level 1: signed calling numbers. Every token here comes from an authority of our own
//! (`stir-test`), and none from a telephone company.

mod common;

use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{DAY, Files, JANES_NUMBER, JOHN, JOHNS_NUMBER, RULES, Server, share, why};
use consent::Attestation;
use consent_server::{
    Clock, Service, Stir, TestCase, TestToken, create_test_authority, describe_trust, identity,
    serve_certificates,
};
use serde_json::{Value, json};

/// The number of the bank.
const BANK: &str = "+12025550100";

/// `share` needs level 1 here.
fn rules() -> String {
    RULES.replace("text =", "level = 1\nallow_weak = true\ntext =")
}

/// The authority of all tests of this process, with its certificates on this machine.
fn authority() -> &'static Path {
    static PLACE: OnceLock<PathBuf> = OnceLock::new();
    PLACE.get_or_init(|| {
        let place = common::directory("stir").join("test-authority");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        create_test_authority(&place, &format!("https://localhost:{port}"), 30).expect("made");
        let directory = place.clone();
        std::thread::spawn(move || serve_certificates(&directory, &listener));
        place
    })
}

/// A server with the emulation that knows John.
fn server(name: &str) -> Server {
    // The contact has to be a week old, and tokens are of now. So the server begins a
    // month ago.
    let stir = Stir::emulated(authority().to_owned());
    let server = Server::with_stir(Files::new(name, &rules()), -30 * DAY, Some(stir));
    server.john_is_known();
    server
}

fn token(from: &str, attestation: Attestation, case: TestCase) -> String {
    identity(authority(), &TestToken { from, to: BANK, attestation, case }).expect("a token")
}

fn good(from: &str) -> String {
    token(from, Attestation::Full, TestCase::Good)
}

/// The switchboard passes on what came with a call from this number.
fn pass_on(server: &Server, call: &str, from: &str, identity: &[String]) -> Value {
    let body = json!({
        "party": 0, "identity": identity, "from": from, "to": BANK, "request": BANK,
        "at": server.time(),
    });
    server.post("switchboard", &format!("/v1/sessions/{call}/signed-number"), &body).expect("told")
}

/// A call in John's name from this number with this token, in which somebody agrees that
/// John's recording is shared. Returns what the check gave and the answer.
fn call(server: &Server, from: &str, identity: &[String]) -> (Value, Value) {
    let call = server.call(Some(JOHN), from);
    let checked = pass_on(server, &call, from, identity);
    server.press(&call, 0, &json!({"share": true})).expect("filed");
    (checked, server.ask(&call, "share"))
}

fn assert_refused(server: &Server, from: &str, identity: &[String], reason: &str) {
    let (checked, answer) = call(server, from, identity);
    assert_eq!(checked["passed"], false, "{checked}");
    assert_eq!((&checked["reason"], &checked["level"]), (&json!(reason), &json!(0)));
    assert_eq!(why(&answer), ["level-too-low"], "{reason}");
}

#[test]
fn a_correct_a_from_johns_number_reaches_level_1() {
    let server = server("stir-a");
    let (checked, answer) = call(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]);
    assert_eq!(
        checked,
        json!({
            "passed": true, "attestation": "A", "level": 1, "alg": "ES256", "test": true,
        })
    );
    assert_eq!(answer["allow"], true, "{answer}");
    assert_eq!(answer["basis"][0]["level"], 1);
    assert_eq!(answer["basis"][0]["method"], "signed-number");
}

/// Its first use can be in the part that the copy lacks.
#[test]
fn a_token_from_before_a_release_shows_nothing() {
    let mut server = server("stir-closed");
    let log = server.files.place.join("stop-log").join("stops.log");
    let other = server.call(None, JANES_NUMBER);
    let closed = server.call(Some(JOHN), JOHNS_NUMBER);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    let stop = json!({"session": other, "party": 0});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    let good = std::fs::read(&log).expect("the stop log");
    let (seen, unseen) = (good_token(), good_token());
    server.restart(|files| {
        files.restore(&older);
        std::fs::write(&log, "1 - x y\n").expect("written");
    });
    let told = pass_on(&server, &closed, JOHNS_NUMBER, std::slice::from_ref(&seen));
    assert_eq!((&told["passed"], &told["level"]), (&json!(true), &json!(0)), "{told}");

    std::fs::write(&log, good).expect("written");
    let release = json!({"by": "A. Clerk", "reason": "looked at it"});
    server.post("staff", "/v1/release", &release).expect("released");
    let (told, _) = call(&server, JOHNS_NUMBER, &[seen]);
    assert_eq!(told["reason"], "replayed");
    let (told, answer) = call(&server, JOHNS_NUMBER, &[unseen]);
    assert_eq!((&told["passed"], &told["level"]), (&json!(true), &json!(0)), "{told}");
    assert_eq!(why(&answer), ["level-too-low"]);
    // A token has the time in seconds.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let (told, answer) = call(&server, JOHNS_NUMBER, &[good_token()]);
    assert_eq!((&told["level"], &answer["allow"]), (&json!(1), &json!(true)), "{told}");
}

fn good_token() -> String {
    good(JOHNS_NUMBER)
}

#[test]
fn a_correct_b_gives_level_0() {
    let server = server("stir-b");
    let token = token(JOHNS_NUMBER, Attestation::Partial, TestCase::Good);
    let (checked, answer) = call(&server, JOHNS_NUMBER, &[token]);
    assert_eq!((&checked["attestation"], &checked["level"]), (&json!("B"), &json!(0)));
    assert_eq!(why(&answer), ["level-too-low"]);
}

#[test]
fn a_correct_c_gives_level_0() {
    let server = server("stir-c");
    let token = token(JOHNS_NUMBER, Attestation::Gateway, TestCase::Good);
    let (checked, answer) = call(&server, JOHNS_NUMBER, &[token]);
    assert_eq!((&checked["attestation"], &checked["level"]), (&json!("C"), &json!(0)));
    assert_eq!(why(&answer), ["level-too-low"]);
}

#[test]
fn an_unsigned_call_gives_level_0() {
    let server = server("stir-unsigned");
    assert_refused(&server, JOHNS_NUMBER, &[], "no-token");
}

#[test]
fn a_token_for_another_number_gives_level_0() {
    let server = server("stir-other");
    // Jane has a good token for her own number, and calls with John's.
    assert_refused(&server, JOHNS_NUMBER, &[good(JANES_NUMBER)], "other-number");
    // Or for a call from John to somebody else.
    let elsewhere = TestToken {
        from: JOHNS_NUMBER,
        to: JANES_NUMBER,
        attestation: Attestation::Full,
        case: TestCase::Good,
    };
    let elsewhere = identity(authority(), &elsewhere).expect("a token");
    assert_refused(&server, JOHNS_NUMBER, &[elsewhere], "other-called-number");
    // A call that was forwarded says as much as one without a token.
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let body = json!({
        "party": 0, "identity": [good(JOHNS_NUMBER)], "from": JOHNS_NUMBER, "to": BANK,
        "request": JANES_NUMBER, "at": server.time(),
    });
    let path = format!("/v1/sessions/{call}/signed-number");
    let checked = server.post("switchboard", &path, &body).expect("told");
    assert_eq!(checked["reason"], "diverted");
    // The caller writes To. Without the number to which the call really went nobody can
    // tell, so it has to be there.
    let mut unsaid = body;
    unsaid.as_object_mut().expect("an object").remove("request");
    assert_eq!(server.post("switchboard", &path, &unsaid), Err((400, "bad-request".to_owned())));
}

#[test]
fn a_token_that_comes_in_two_calls_counts_in_neither() {
    let server = server("stir-replay");
    let token = [good(JOHNS_NUMBER)];
    let first = server.call(Some(JOHN), JOHNS_NUMBER);
    // The same call seen twice is no second call.
    for _ in 0..2 {
        assert_eq!(pass_on(&server, &first, JOHNS_NUMBER, &token)["passed"], true);
    }
    server.press(&first, 0, &json!({"share": true})).expect("filed");
    assert_eq!(server.ask(&first, "share")["allow"], true);
    assert_refused(&server, JOHNS_NUMBER, &token, "replayed");
    assert_eq!(server.why(&first, "share"), ["level-too-low"], "which one was John?");
    // A new token of the first call helps, and the old answer does not come back.
    let again = [good(JOHNS_NUMBER)];
    assert_eq!(pass_on(&server, &first, JOHNS_NUMBER, &again)["passed"], true);
    assert_eq!(server.why(&first, "share"), ["level-too-low"]);
    server.press(&first, 0, &json!({"share": true})).expect("filed");
    assert_eq!(server.ask(&first, "share")["allow"], true);
}

/// Another good signature of the same text: of an ECDSA signature (r, s) the pair
/// (r, n - s) is one too, and anybody can make it.
fn twin(token: &str) -> String {
    const N: [u8; 32] = [
        0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63,
        0x25, 0x51,
    ];
    let (token, parameters) = token.split_once(';').expect("parameters");
    let (signed, signature) = token.rsplit_once('.').expect("a signature");
    let mut bytes = URL_SAFE_NO_PAD.decode(signature).expect("a signature");
    let mut borrow = 0;
    for (place, n) in N.iter().enumerate().rev() {
        let difference = i16::from(*n) - i16::from(bytes[32 + place]) - borrow;
        borrow = i16::from(difference < 0);
        bytes[32 + place] = u8::try_from(difference.rem_euclid(256)).expect("a byte");
    }
    format!("{signed}.{};{parameters}", URL_SAFE_NO_PAD.encode(bytes))
}

#[test]
fn another_signature_of_the_same_token_is_no_other_token() {
    let server = server("stir-twin");
    let first = server.call(Some(JOHN), JOHNS_NUMBER);
    let token = good(JOHNS_NUMBER);
    assert_eq!(
        pass_on(&server, &first, JOHNS_NUMBER, std::slice::from_ref(&token))["passed"],
        true
    );
    server.press(&first, 0, &json!({"share": true})).expect("filed");
    let twin = twin(&token);
    assert_ne!(twin, token);
    assert_refused(&server, JOHNS_NUMBER, &[twin], "replayed");
    assert_eq!(server.why(&first, "share"), ["level-too-low"]);
}

#[test]
fn an_expired_token_gives_level_0() {
    let server = server("stir-expired");
    let old = token(JOHNS_NUMBER, Attestation::Full, TestCase::Expired);
    assert_refused(&server, JOHNS_NUMBER, &[old], "stale");
    // A minute counts, and not more. The time of the call has to be that of now.
    let token = [good(JOHNS_NUMBER)];
    server.advance(50 * common::SECOND);
    assert_eq!(call(&server, JOHNS_NUMBER, &token).0["passed"], true);
    server.advance(20 * common::SECOND);
    assert_refused(&server, JOHNS_NUMBER, &token, "stale");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let earlier = common::text(server.now() - 20_000);
    let body = json!({
        "party": 0, "identity": token, "from": JOHNS_NUMBER, "to": BANK, "request": BANK,
        "at": earlier,
    });
    let path = format!("/v1/sessions/{call}/signed-number");
    assert_eq!(server.post("switchboard", &path, &body), Err((409, "late".to_owned())));
}

#[test]
fn a_token_of_an_unknown_authority_gives_level_0() {
    let server = server("stir-unknown");
    let token = token(JOHNS_NUMBER, Attestation::Full, TestCase::UnknownAuthority);
    assert_refused(&server, JOHNS_NUMBER, &[token], "unknown-authority");
}

#[test]
fn a_token_with_a_broken_signature_gives_level_0() {
    let server = server("stir-broken");
    let broken = token(JOHNS_NUMBER, Attestation::Full, TestCase::BrokenSignature);
    assert_refused(&server, JOHNS_NUMBER, &[broken], "bad-signature");
    // One whose text was changed: B becomes A.
    let partial = token(JOHNS_NUMBER, Attestation::Partial, TestCase::Good);
    let full = good(JOHNS_NUMBER);
    let part = |token: &str, place: usize| {
        let text = token.split('.').nth(place).expect("three parts");
        text.to_owned()
    };
    let changed = partial.replace(&part(&partial, 1), &part(&full, 1));
    assert_ne!(changed, partial);
    assert_refused(&server, JOHNS_NUMBER, &[changed], "bad-signature");
}

#[test]
fn a_certificate_that_was_taken_back_gives_level_0() {
    let server = server("stir-revoked");
    let token = token(JOHNS_NUMBER, Attestation::Full, TestCase::Revoked);
    assert_refused(&server, JOHNS_NUMBER, &[token], "revoked");
}

#[test]
fn level_1_jane_calls_from_her_own_telephone() {
    let server = server("stir-jane-own");
    // The number is hers, and it is not on John's file.
    let (checked, answer) = call(&server, JANES_NUMBER, &[good(JANES_NUMBER)]);
    assert_eq!((&checked["passed"], &checked["level"]), (&json!(true), &json!(0)));
    assert_eq!(why(&answer), ["level-too-low"]);
}

#[test]
fn level_1_jane_fakes_johns_number() {
    let server = server("stir-jane-fakes");
    assert_refused(&server, JOHNS_NUMBER, &[], "no-token");
    let gateway = token(JOHNS_NUMBER, Attestation::Gateway, TestCase::Good);
    assert_eq!(why(&call(&server, JOHNS_NUMBER, &[gateway]).1), ["level-too-low"]);
    // A careless company signs it with A. Then nothing here can tell, and Jane wins.
    assert_eq!(call(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]).1["allow"], true);
}

#[test]
fn level_1_jane_wins_with_johns_telephone_and_a_rule_for_level_2_stops_her() {
    let server = server("stir-jane-telephone");
    assert_eq!(call(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]).1["allow"], true);
    // `train` has the default, level 2.
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    pass_on(&server, &call, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]);
    server.press(&call, 0, &json!({"train": true})).expect("filed");
    let answer = server.ask(&call, "train");
    let reason = &answer["reasons"][0];
    assert_eq!((&reason["has"], &reason["needs"]), (&json!(1), &json!(2)), "{answer}");
}

#[test]
fn a_number_that_is_new_or_shared_gives_level_0() {
    let server = server("stir-contacts");
    server.put("new", &json!([{"kind": "personal-mobile", "value": "+12025550141"}]));
    server.put("one", &json!([{"kind": "landline", "value": "+12025550142"}]));
    let level = |person: &str, number: &str| {
        let call = server.call(Some(person), number);
        pass_on(&server, &call, number, &[good(number)])["level"].clone()
    };
    assert_eq!(level("new", "+12025550141"), 0);
    assert_eq!(level("one", "+12025550142"), 0);
    assert_eq!(level(JOHN, JOHNS_NUMBER), 1);
    // Jane has the same number on her file from now on.
    server.put("jane", &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
    assert_eq!(level(JOHN, JOHNS_NUMBER), 0);
}

/// The check can come before anybody says a name.
#[test]
fn the_name_can_come_after_the_number() {
    let server = server("stir-name-later");
    let call = server.call(None, JOHNS_NUMBER);
    let checked = pass_on(&server, &call, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]);
    assert_eq!((&checked["passed"], &checked["level"]), (&json!(true), &json!(0)));
    let named = json!({"taken_for": JOHN});
    let path = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &path, &named).expect("known");
    server.press(&call, 0, &json!({"share": true})).expect("filed");
    assert_eq!(server.ask(&call, "share")["basis"][0]["level"], 1);
}

#[test]
fn everything_of_an_emulation_is_marked_and_no_yes_of_it_counts_without_it() {
    let mut server = server("stir-marked");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let call_ = server.call(Some(JOHN), JOHNS_NUMBER);
    pass_on(&server, &call_, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]);
    let filed = server.press(&call_, 0, &json!({"share": true, "record": true})).expect("filed");
    let yes = server.ask(&call_, "share");
    assert_eq!((&yes["allow"], &yes["test"]), (&json!(true), &json!(true)));
    // Level 2 in a test is a test too.
    let second = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&second, &share());
    // "Treat this call as yours."
    server.john_confirms(&call_, &json!({"party": 0, "link": true}));
    // Every answer: also a no, a refusal, and what needs no token.
    let no = server.ask(&server.call(None, JANES_NUMBER), "record");
    let health = server.get("recorder", "/health");
    for answer in [&filed, &no, &health] {
        assert_eq!(answer["test"], true, "{answer}");
    }
    let refused = server.client("recorder").request("GET", "/v1/nothing", &Value::Null);
    assert!(refused.is_err());
    // Every record: in the signed text.
    let journal = server.get("staff", "/v1/journal");
    for entry in journal["entries"].as_array().expect("a list") {
        let text: Value =
            serde_json::from_str(entry["text"].as_str().expect("a text")).expect("JSON");
        assert_eq!(text["test"], true, "{text}");
        assert!(text["record"].is_null() || text["record"]["test"] == true, "{text}");
    }

    // The same database without the option.
    server.stir = None;
    server.restart(|_| ());
    for (call, purpose, recipient) in
        [(&call_, "share", None), (&call_, "record", None), (&second, "share", Some("acme"))]
    {
        let answer = server.ask_for(call, purpose, recipient);
        assert_eq!(why(&answer), ["no-record"], "{purpose}");
        assert!(answer["test"].is_null(), "{answer}");
    }
    // A real yes in the same call has no help from the emulated number.
    server.press(&call_, 0, &json!({"share": true, "record": true})).expect("filed");
    assert_eq!(server.why(&call_, "share"), ["level-too-low"]);
    assert!(server.is_yes(&call_, "record"));
    // John agrees for all calls that are surely his. The one that was linked to him in the
    // test is none, until he says so again.
    server.advance(2 * common::HOUR);
    let all = json!([{"purpose": "train", "scope": "all"}]);
    server.john_confirms(&his, &json!({"party": 0, "items": all}));
    assert_eq!(server.why(&call_, "train"), ["not-linked"]);
    server.john_confirms(&call_, &json!({"party": 0, "link": true}));
    assert!(server.is_yes(&call_, "train"));
    let path = format!("/v1/sessions/{call_}/signed-number");
    let body = json!({
        "party": 0, "identity": [good(JOHNS_NUMBER)], "from": JOHNS_NUMBER, "to": BANK,
        "request": BANK, "at": server.time(),
    });
    let refused = server.post("switchboard", &path, &body);
    assert_eq!(refused, Err((409, "no-trust-list".to_owned())));
}

#[test]
fn lists_of_an_emulation_and_real_ones_never_take_the_place_of_each_other() {
    let files = Files::new("stir-real", &rules());
    let open = |stir: Stir| {
        let opened = Service::open(&files.places(), None, Clock::default(), Some(stir));
        opened.expect_err("refused").to_string()
    };
    let hosts = vec!["localhost".to_owned()];
    let error = open(Stir::new(authority().to_owned(), hosts));
    assert!(error.contains("this is an emulation"), "{error}");
    assert!(describe_trust(authority(), false).is_err());
    assert!(describe_trust(authority(), true).expect("lists").contains("TEST ONLY"));
    // Lists of somebody else are no emulation: here the certificates of a server.
    let other = common::directory("stir-other-lists");
    common::copy_files(authority(), &other);
    let own = common::certificates().join("ca.pem");
    std::fs::copy(own, other.join("administrator.pem")).expect("copied");
    let error = open(Stir::emulated(other));
    assert!(error.contains("this is no emulation"), "{error}");
}

#[test]
fn a_changed_or_an_old_list_gives_level_0() {
    let place = common::directory("stir-lists").join("lists");
    common::copy_files(authority(), &place);
    let stir = Stir::emulated(place.clone());
    let server = Server::with_stir(Files::new("stir-list", &rules()), -30 * DAY, Some(stir));
    server.john_is_known();
    let (list, taken_back) = (place.join("ca-list.json"), place.join("revoked.crl"));
    let first = std::fs::read_to_string(&list).expect("a list");
    assert_eq!(call(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]).1["allow"], true);
    // Another list, while the server runs. The time of a file can be in whole
    // milliseconds, so the test waits a moment.
    let change = |path: &Path, text: &str| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::write(path, text).expect("written");
    };
    let place_of_claims = first.find('.').expect("a token") + 20;
    let mut changed = first.clone();
    let other = if &changed[place_of_claims..=place_of_claims] == "A" { "B" } else { "A" };
    changed.replace_range(place_of_claims..=place_of_claims, other);
    change(&list, &changed);
    assert_refused(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)], "no-trust-list");
    change(&list, &first);
    assert_eq!(call(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)]).1["allow"], true);
    let whole = std::fs::read_to_string(&taken_back).expect("a list");
    change(&taken_back, &whole.replacen("MII", "MIJ", 1));
    assert_refused(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)], "no-trust-list");
    std::fs::remove_file(&taken_back).expect("removed");
    assert_refused(&server, JOHNS_NUMBER, &[good(JOHNS_NUMBER)], "no-trust-list");
}
