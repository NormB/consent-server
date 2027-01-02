// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The rules for the server in docs/spec.md, which names these tests.

mod common;

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{
    DAY, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, MINUTE, RULES, SECOND, Server, ms, receipts,
    share, text, why,
};
use consent_client::{Client, Error};
use consent_server::{Clock, Options, Service, verify};
use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, ServerName};
use serde_json::{Value, json};

fn yes() -> Value {
    json!({"record": true})
}

fn port(server: &Server) -> u16 {
    server.url.rsplit_once(':').expect("a port").1.parse().expect("a port")
}

#[test]
fn only_https_is_spoken_on_this_machine_too() {
    let server = Server::start("https");
    let mut stream = TcpStream::connect(("127.0.0.1", port(&server))).expect("a connection");
    stream.write_all(b"GET /health HTTP/1.1\r\nhost: localhost\r\n\r\n").expect("sent");
    let mut answer = Vec::new();
    // It can end the connection in any way, but it says nothing in HTTP.
    let _ = stream.read_to_end(&mut answer);
    assert!(!answer.starts_with(b"HTTP"), "{}", String::from_utf8_lossy(&answer));

    // The option for plain HTTP is for this machine only.
    let files = common::Files::new("plain", RULES);
    let service = Service::open(&files.places(), None, Clock::default(), None).expect("a service");
    let everywhere = TcpListener::bind("0.0.0.0:0").expect("a port");
    let error = consent_server::serve(service, everywhere, Options::plain_http());
    assert!(error.expect_err("refused").to_string().contains("loopback"));
}

/// How a handshake with these key exchanges ends: with the one that was chosen, or not.
fn shake_hands(port: u16, groups: Vec<&'static dyn rustls::crypto::SupportedKxGroup>) -> bool {
    let mut roots = rustls::RootCertStore::empty();
    for one in CertificateDer::pem_file_iter(common::certificates().join("ca.pem")).expect("a file")
    {
        roots.add(one.expect("a certificate")).expect("an authority");
    }
    let provider = CryptoProvider { kx_groups: groups, ..default_provider() };
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from("localhost").expect("a name");
    let mut connection = rustls::ClientConnection::new(Arc::new(config), name).expect("a client");
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
    while connection.is_handshaking() {
        if connection.complete_io(&mut stream).is_err() {
            return false;
        }
    }
    true
}

#[test]
fn tls_needs_ml_kem_unless_an_option_allows_less() {
    let server = Server::start("ml-kem");
    assert!(shake_hands(port(&server), vec![kx_group::X25519MLKEM768]));
    assert!(!shake_hands(port(&server), vec![kx_group::X25519, kx_group::SECP256R1]));

    let files = common::Files::new("classical", RULES);
    let service = Service::open(&files.places(), None, Clock::default(), None).expect("a service");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let port = listener.local_addr().expect("a port").port();
    let (stop, stopped) = tokio::sync::watch::channel(());
    let options = Options::https(common::tls().allow_classical()).until(stopped);
    let running = std::thread::spawn(move || consent_server::serve(service, listener, options));
    assert!(shake_hands(port, vec![kx_group::X25519]));
    drop(stop);
    running.join().expect("no panic").expect("a good end");
}

#[test]
fn a_client_can_demand_a_certificate_with_ml_dsa() {
    let server = Server::start("ml-dsa");
    let mut settings = common::settings();
    settings.require_post_quantum_certificate = true;
    let client = Client::new(&server.url, "none", &settings).expect("a client");
    let health = client.request("GET", "/health", &Value::Null).expect("an answer");
    assert_eq!(health, json!({"ready": true}));

    // A server that has a classical one only.
    let place = common::directory("es256").join("made");
    let which = consent_server::MadeCertificates::Classical;
    let names = ["localhost".to_owned()];
    consent_server::make_certificate(&place, &names, 2, which).expect("a certificate");
    let files = common::Files::new("es256-server", RULES);
    let service = Service::open(&files.places(), None, Clock::default(), None).expect("a service");
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
    let url = format!("https://localhost:{}", listener.local_addr().expect("a port").port());
    let (stop, stopped) = tokio::sync::watch::channel(());
    let tls = consent_server::Tls::new(vec![(place.join("cert.pem"), place.join("key.pem"))]);
    let options = Options::https(tls).until(stopped);
    let running = std::thread::spawn(move || consent_server::serve(service, listener, options));
    settings.ca = Some(std::fs::read_to_string(place.join("ca.pem")).expect("the authority"));
    let strict = Client::new(&url, "none", &settings).expect("a client");
    let refused = strict.request("GET", "/health", &Value::Null).expect_err("refused");
    assert!(matches!(refused, Error::NoAnswer(_)), "{refused}");
    settings.require_post_quantum_certificate = false;
    let client = Client::new(&url, "none", &settings).expect("a client");
    assert!(client.request("GET", "/health", &Value::Null).is_ok());
    drop(stop);
    running.join().expect("no panic").expect("a good end");
}

#[test]
fn a_request_that_states_a_level_is_refused() {
    let server = Server::start("level");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    let evidence = json!({
        "party": 0, "answers": {"share": true}, "by": "key-press", "at": server.time(),
        "prompt": {"id": "x", "version": 1, "language": "en"},
    });
    let bad = Err((400, "bad-request".to_owned()));
    let evidence_path = format!("/v1/sessions/{call}/evidence");
    let confirm_path = format!("/v1/sessions/{call}/confirmations");
    let party = json!({"kind": "human", "level": 2});
    let with_level = |mut body: Value| {
        body["level"] = 2.into();
        body
    };
    for (path, body) in [
        (evidence_path.as_str(), with_level(evidence)),
        (&confirm_path, with_level(share())),
        ("/v1/sessions", json!({"parties": [party]})),
        ("/v1/sessions", with_level(json!({"parties": []}))),
    ] {
        assert_eq!(server.post("switchboard", path, &body), bad, "{path} {body}");
    }
    let ask = with_level(json!({"purpose": "share", "session": call, "used_by": "x"}));
    assert_eq!(server.post("recorder", "/v1/decisions", &ask), bad);
}

#[test]
fn late_evidence_starts_no_recording_and_a_late_no_counts() {
    let server = Server::start("late");
    let call = server.call(None, JANES_NUMBER);
    let press = |answers: Value, at: u64| {
        server.post(
            "switchboard",
            &format!("/v1/sessions/{call}/evidence"),
            &json!({
                "party": 0, "answers": answers, "by": "key-press", "at": text(at),
                "prompt": {"id": "x", "version": 1, "language": "en"},
            }),
        )
    };
    let late = Err((409, "late".to_owned()));
    assert_eq!(press(yes(), server.now() - 11_000), late);
    assert_eq!(press(yes(), server.now() + 11_500), late);
    assert_eq!(server.why(&call, "record"), ["no-record"]);
    press(yes(), server.now() - 5_000).expect("in time");
    assert!(server.is_yes(&call, "record"));
    press(json!({"record": false}), server.now() - 60_000).expect("a no is never late");
    assert_eq!(server.why(&call, "record"), ["refused"]);
}

#[test]
fn with_a_clock_before_the_last_entry_every_answer_is_no() {
    let server = Server::start("clock");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
    server.advance(-HOUR);
    assert_eq!(server.why(&call, "record"), ["not-ready"]);
    assert_eq!(server.not_ready().as_deref(), Some("clock-behind"));
    assert_eq!(server.press(&call, 0, &yes()), Err((503, "not-ready".to_owned())));
    // Somebody can still stop.
    let stop = json!({"session": call, "party": 0});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    server.advance(HOUR + SECOND);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

/// A load balancer that takes a server out would keep each stop from it.
#[test]
fn a_closed_server_is_healthy_and_not_ready_and_takes_a_stop() {
    let mut server = Server::start("closed");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    assert_eq!(server.get("recorder", "/health"), json!({"ready": true}));
    assert_eq!(server.not_ready(), None);
    server.restart(|files| {
        let log = files.place.join("stop-log");
        std::fs::rename(&log, files.place.join("lost")).expect("moved");
        std::fs::create_dir(&log).expect("an empty disk");
        std::fs::set_permissions(&log, std::os::unix::fs::PermissionsExt::from_mode(0o700))
            .expect("the mode");
    });
    assert_eq!(server.not_ready().as_deref(), Some("closed"));
    assert_eq!(server.get("recorder", "/health"), json!({"ready": false}));
    assert_eq!(server.ask_metrics("/alive"), "alive\n");
    let stop = json!({"session": call, "party": 0});
    let done = server.post("website", "/v1/withdrawals", &stop).expect("the stop counts");
    assert_eq!(done["done"], true);
    let release = json!({"by": "Ann", "reason": "a new disk", "database": "current"});
    server.post("staff", "/v1/release", &release).expect("open");
    assert_eq!(server.not_ready(), None);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

/// The value of a line of the metrics.
fn metric(text: &str, name: &str) -> u64 {
    let value = |line: &str| line.strip_prefix(name)?.strip_prefix(' ')?.parse().ok();
    text.lines().find_map(value).unwrap_or_else(|| panic!("no {name} in {text}"))
}

#[test]
fn the_metrics_say_what_waits_and_name_nobody() {
    let mut server = Server::start("metrics");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    server.ask(&call, "record");
    server.press(&call, 0, &yes()).expect("filed");
    let decision = server.ask(&call, "record")["decision"].clone();
    let renew = format!("/v1/decisions/{}/renew", decision.as_str().expect("a name"));
    server.post("recorder", &renew, &json!({})).expect("a yes");
    for _ in 0..3 {
        server.post("recorder", "/v1/nothing", &json!({})).expect_err("refused");
    }
    let text = server.metrics();
    let reasons = ["storage-failed", "closed", "clock-behind", "clock-ahead"];
    let not_ready = |text: &str| {
        reasons.map(|why| metric(text, &format!(r#"consent_not_ready{{reason="{why}"}}"#)))
    };
    assert_eq!(not_ready(&text), [0; 4]);
    assert_eq!(metric(&text, r#"consent_answers_total{answer="yes"}"#), 2);
    assert_eq!(metric(&text, r#"consent_answers_total{answer="no"}"#), 1);
    assert_eq!(metric(&text, r#"consent_no_reasons_total{reason="no-record"}"#), 1);
    assert_eq!(metric(&text, r#"consent_refusals_total{code="not-found"}"#), 3);
    for kind in ["ml-dsa", "classical"] {
        let name =
            format!(r#"consent_tls_certificate_end_timestamp_seconds{{certificate="{kind}"}}"#);
        // The clock of this test is a month ahead, and the certificates last two days.
        let end = i64::try_from(metric(&text, &name)).expect("a time") * SECOND;
        let now = i64::try_from(server.now()).expect("a time") - 30 * DAY;
        assert!(
            (now + DAY..=now + 2 * DAY + MINUTE).contains(&end),
            "{kind}: {end}, and it is {now}"
        );
    }
    let empty = ["open_disputes", "holds", "oldest_hold_timestamp_seconds", "deletions_waiting"];
    for name in empty.into_iter().chain(["stops_not_copied", "metrics_read_errors_total"]) {
        assert_eq!(metric(&text, &format!("consent_{name}")), 0, "{name}");
    }

    let since = server.now() / 1000;
    let hold = json!({"by": "A. Clerk", "reason": "billing"});
    server.post("staff", &format!("/v1/sessions/{call}/hold"), &hold).expect("on hold");
    server.advance(MINUTE);
    let dispute = json!({"session": call, "party": 0});
    server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    // The numbers are there while each answer is no: then somebody needs them.
    server.advance(-HOUR);
    let text = server.metrics();
    assert_eq!(not_ready(&text), [0, 0, 1, 0]);
    assert_eq!(metric(&text, "consent_open_disputes"), 1);
    assert_eq!(metric(&text, "consent_holds"), 1);
    let oldest = metric(&text, "consent_oldest_hold_timestamp_seconds");
    assert!((since..since + 60).contains(&oldest), "{oldest}, and not {since}");
    for name in [JOHN, JANES_NUMBER, &call, "recorder", "A. Clerk"] {
        assert!(!text.contains(name), "{name}: {text}");
    }
    server.stop();
    // The next start says the same.
    let service = Service::open(&server.files.places(), None, Clock::default(), None);
    let waiting = service.expect("a service").count_holds().expect("a count");
    let (disputes, holds, said) = waiting.expect("some wait");
    assert_eq!((disputes, holds, ms(&said.into()) / 1000), (1, 1, oldest));
}

#[test]
fn metrics_are_served_on_this_machine_only() {
    let files = common::Files::new("metrics-everywhere", RULES);
    let service = Service::open(&files.places(), None, Clock::default(), None).expect("a service");
    let listen = |address: &str| TcpListener::bind(address).expect("a port");
    let options = Options::https(common::tls()).metrics(listen("0.0.0.0:0"));
    let error = consent_server::serve(service, listen("127.0.0.1:0"), options);
    assert!(error.expect_err("refused").to_string().contains("loopback"));
}

#[test]
fn staff_see_who_set_a_hold_and_who_closed_a_dispute() {
    let mut server = Server::start("who-did-it");
    let call = server.call(None, JANES_NUMBER);
    let hold = format!("/v1/sessions/{call}/hold");
    let first = json!({"by": "Ann", "reason": "billing", "note": "invoice 12"});
    server.post("staff", &hold, &first).expect("on hold");
    let shown = |server: &Server| {
        let one = server.get("staff", "/v1/holds")["holds"][0].clone();
        (one["by"].clone(), one["note"].clone())
    };
    assert_eq!(shown(&server), (json!("Ann"), json!("invoice 12")));
    server.advance(MINUTE);
    server.post("staff", &format!("{hold}/end"), &json!({"by": "Ann"})).expect("ended");

    let dispute = json!({"session": call, "party": 0});
    let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let path = format!("/v1/disputes/{}", opened["dispute"].as_str().expect("a name"));
    let details = |server: &Server| {
        let found = server.get("staff", &path);
        json!([found["outcome"], found["by"], found["reason"]])
    };
    assert_eq!(details(&server), json!([null, null, null]));
    let open = server.get("staff", "/v1/holds")["holds"][0].clone();
    assert_eq!((&open["kind"], open.get("by")), (&json!("dispute"), None));
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());

    let close = json!({"by": "Bob", "reason": "called back", "outcome": "same-person"});
    server.post("staff", &format!("{path}/close"), &close).expect("closed");
    assert_eq!(details(&server), json!(["same-person", "Bob", "called back"]));
    server.advance(MINUTE);
    let second = json!({"by": "Carl", "reason": "billing"});
    server.post("staff", &hold, &second).expect("on hold");
    assert_eq!(shown(&server), (json!("Carl"), Value::Null));

    // A restore does both again, and nobody knows any more who did it. It must not be Ann, who set the
    // hold before.
    server.restart(|files| files.restore(&backup));
    assert_eq!(server.get("staff", "/v1/holds")["count"], 1);
    assert_eq!(shown(&server), (Value::Null, Value::Null));
    assert_eq!(details(&server), json!(["same-person", null, null]));
    server.stop();
}

#[test]
fn an_error_names_the_member_and_never_repeats_what_was_sent() {
    let server = Server::start("which-member");
    let call = server.call(None, JANES_NUMBER);
    let say = |path: &str, body: Value| match server
        .client("switchboard")
        .request("POST", path, &body)
    {
        Err(Error::Refused { status: 400, code, detail, .. }) if code == "bad-request" => detail,
        other => panic!("{path} {body}: {other:?}"),
    };
    let evidence = format!("/v1/sessions/{call}/evidence");
    let said = say("/v1/sessions", json!({"partys": []}));
    assert!(
        said.contains(": `partys`, expected one of `call_ids`, `recorder`, `key`, `parties`"),
        "{said}"
    );
    let said = say("/v1/sessions", json!({"parties": [{"kind": "human", "name": "John"}]}));
    assert!(said.contains(": `name`, expected one of `kind`, `since`, `leg`"), "{said}");
    let said = say(&evidence, json!({"party": 0, "by": "key-press", "answers": {}, "At": 1}));
    assert!(said.contains("`party`, ") && !said.contains("`At`"), "{said}");
    let said = say("/v1/sessions", json!({"parties": [], "recorder": 12_025_550_123_u64}));
    assert!(said.starts_with("recorder: ") && !said.contains("2025550123"), "{said}");
    // A request that can have a stop in it is read member by member.
    let said = say("/v1/withdrawals", json!({"session": call, "party": JANES_NUMBER}));
    assert!(said.starts_with("party: a value has the wrong type or form"), "{said}");
    assert!(!said.contains(JANES_NUMBER), "{said}");
}

#[test]
fn each_token_does_what_it_is_for_and_nothing_else() {
    let server = Server::start("rights");
    let call = server.call(None, JANES_NUMBER);
    let ask = json!({"purpose": "record", "session": call, "used_by": "x"});
    let stop = json!({"session": call, "party": 0});
    for (role, method, path, body) in [
        ("recorder", "POST", "/v1/sessions", json!({"parties": []})),
        ("switchboard", "POST", "/v1/replies", json!({})),
        ("messages", "POST", "/v1/decisions", ask.clone()),
        ("recorder", "POST", "/v1/withdrawals", stop),
        ("switchboard", "PUT", "/v1/people/x", json!({"contacts": []})),
        ("customers", "POST", "/v1/release", json!({})),
        ("customers", "GET", "/v1/journal", json!({})),
    ] {
        let refused = Err((403, "no-right".to_owned()));
        assert_eq!(server.send(role, method, path, &body), refused, "{role} {path}");
    }
    let nobody = Client::new(&server.url, "cst_none", &common::settings()).expect("a client");
    let refused = nobody.request("POST", "/v1/decisions", &ask).expect_err("refused");
    assert!(matches!(refused, Error::Refused { status: 401, .. }), "{refused}");
}

#[test]
fn whoever_asks_for_a_confirmation_gets_the_code_and_nothing_else() {
    let server = Server::start("nothing-else");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    let path = format!("/v1/sessions/{call}/confirmations");
    let answer = server.post("switchboard", &path, &share()).expect("a code");
    let names: Vec<_> = answer.as_object().expect("an object").keys().collect();
    assert_eq!(names, ["code", "confirmation", "ends"]);
    let (all, message) = (answer.to_string(), server.last_message());
    let code = answer["code"].as_str().expect("a code");
    assert!(!all.contains(JOHNS_NUMBER) && !all.contains(&server.word()), "{all}");
    assert!(!message.text.contains(code), "the code is spoken, and never written");
    // It cannot choose the contact either.
    let mut chosen = share();
    chosen["contact"] = JANES_NUMBER.into();
    assert_eq!(server.confirm(&call, &chosen), Err((400, "bad-request".to_owned())));
    // It hears whether the contact confirmed, and not what it answered.
    let one = answer["confirmation"].as_str().expect("a name");
    let path = format!("{path}/{one}");
    assert_eq!(server.get("switchboard", &path), json!({"confirmed": false}));
    server.reply(JOHNS_NUMBER, "NO");
    assert_eq!(server.get("switchboard", &path), json!({"confirmed": false}));
}

#[test]
fn a_code_is_good_once_for_10_minutes_and_five_tries() {
    let server = Server::start("code");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    let allowed = || server.ask_for(&call, "share", Some("acme"))["allow"] == true;
    let send = |text: &str| server.reply(JOHNS_NUMBER, text);

    let code = server.confirm(&call, &share()).expect("a code");
    let word = server.word();
    assert!(code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit()), "{code}");
    assert!(word.bytes().all(|b| b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789".contains(&b)), "{word}");
    server.advance(10 * MINUTE + SECOND);
    assert_eq!(send(&format!("{word} {code}")), "not-confirmed", "too late");

    let code = server.confirm(&call, &share()).expect("a code");
    let word = server.word();
    let wrong = if code == "000000" { "000001" } else { "000000" };
    for _ in 0..5 {
        assert_eq!(send(&format!("{word} {wrong}")), "not-confirmed");
    }
    assert_eq!(send(&format!("{word} {code}")), "not-confirmed", "a sixth try");
    assert!(!allowed());

    server.advance(HOUR);
    let code = server.confirm(&call, &share()).expect("a code");
    let text = format!("{} {code}", server.word());
    // From another number, on another way, and then in the order that John likes.
    assert_eq!(server.reply(JANES_NUMBER, &text), "not-confirmed");
    let app = json!({"channel": "app", "from": JOHNS_NUMBER, "text": text});
    let app = server.post("messages", "/v1/replies", &app).expect("an answer");
    assert_eq!(app["result"], "not-confirmed");
    assert!(!allowed());
    let turned = format!("{} {}", code, server.word().to_lowercase());
    assert_eq!(send(&turned), "confirmed");
    assert!(allowed());
    assert_eq!(send(&turned), "not-confirmed", "it is good once");
}

#[test]
fn a_call_to_the_contact_needs_the_code_alone() {
    let server = Server::start("new-call");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    let mut body = share();
    body["channel"] = "new-call".into();
    let code = server.confirm(&call, &body).expect("a code");
    let message = server.last_message();
    assert_eq!((message.channel, message.contact.as_str()), ("new-call", JOHNS_NUMBER));
    let keys = json!({"channel": "new-call", "from": JOHNS_NUMBER, "text": code});
    let answer = server.post("messages", "/v1/replies", &keys).expect("an answer");
    assert_eq!(answer["result"], "confirmed");
    let yes = server.ask_for(&call, "share", Some("acme"));
    assert_eq!(yes["basis"][0]["method"], "new-call");
}

#[test]
fn a_contact_that_is_new_gives_no_level() {
    let server = Server::start("new-contact");
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
    for (days, known) in [(0, false), (6, false), (2, true)] {
        server.advance(days * DAY);
        let call = server.call(Some(JOHN), JANES_NUMBER);
        assert_eq!(server.confirm(&call, &share()).is_ok(), known, "{days}");
    }
    // The one who had the old contact hears of a new one, and can say "not me".
    let phones = server.phones.0.lock().expect("the messages").len();
    server.advance(2 * HOUR);
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": "+12025550178"}]));
    let message = server.last_message();
    assert_eq!(server.phones.0.lock().expect("the messages").len(), phones + 1);
    assert_eq!(message.contact, JANES_NUMBER);
    assert_eq!(server.reply(JANES_NUMBER, "no"), "disputed");
}

#[test]
fn no_opens_a_dispute_and_stop_ends_the_messages_only() {
    let server = Server::start("stop-words");
    server.john_is_known();
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&his, &share());
    let words = ["STOP", "quit", "End", "REVOKE", "opt out", "CANCEL", "Unsubscribe."];
    for (place, word) in words.into_iter().enumerate() {
        let person = format!("person-{place}");
        let number =
            format!("+1202555{:04}", 1000 + word.len() * 7 + usize::from(word.as_bytes()[0]));
        server.put(&person, &json!([{"kind": "personal-mobile", "value": number}]));
        server.advance(8 * DAY);
        let call = server.call(Some(&person), JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        let code = server.confirm(&call, &share()).expect("a code");
        let shown = server.word();
        assert_eq!(server.reply(&number, word), "stopped", "{word}");
        let text = format!("{shown} {code}");
        assert_eq!(server.reply(&number, &text), "not-confirmed", "{word}");
        assert!(server.is_yes(&call, "record"), "{word}: this is no withdrawal");
        let refused = server.confirm(&call, &share());
        assert_eq!(refused, Err((409, "no-contact".to_owned())), "{word}: no more messages");
    }
    assert_eq!(server.ask_for(&his, "share", Some("acme"))["allow"], true);
    // Nobody asked this number anything.
    assert_eq!(server.reply("+12025550179", "NO"), "nothing-asked");
    let call = server.call(Some(JOHN), JANES_NUMBER);
    server.confirm(&call, &share()).expect("a code");
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
    // A yes after that does not count before somebody has looked.
    server.john_confirms(&call, &share());
    assert_eq!(why(&server.ask_for(&call, "share", Some("acme"))), ["disputed"]);
}

#[test]
fn a_person_gets_3_messages_an_hour() {
    let server = Server::start("flood");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    for _ in 0..3 {
        server.confirm(&call, &share()).expect("a code");
    }
    let too_many = Err((429, "too-many-messages".to_owned()));
    assert_eq!(server.confirm(&call, &share()), too_many);
    let other = server.call(Some(JOHN), JANES_NUMBER);
    assert_eq!(server.confirm(&other, &share()), too_many, "another call changes nothing");
    assert_eq!(server.phones.0.lock().expect("the messages").len(), 3);
    server.advance(HOUR);
    server.confirm(&call, &share()).expect("a code");
}

#[test]
fn a_reference_stops_its_conversation_and_no_other() {
    let server = Server::start("reference");
    let (one, other) = (server.call(None, JANES_NUMBER), server.call(None, JANES_NUMBER));
    let reference = |call: &str| {
        let answer = server.press(call, 0, &yes()).expect("filed");
        answer["reference"].as_str().expect("a reference").to_owned()
    };
    let (mine, _) = (reference(&one), reference(&other));
    assert!(mine.len() == 10 && mine.bytes().all(|byte| byte.is_ascii_digit()), "{mine}");
    let withdraw = |reference: &str, day: &str| {
        let body = json!({"reference": reference, "call_date": day, "delete": true});
        server.post("website", "/v1/withdrawals", &body)
    };
    // Whoever is on a line can stop, and deletes nothing.
    let line = json!({"session": one, "party": 0, "delete": true});
    let refused = server.post("website", "/v1/withdrawals", &line);
    assert_eq!(refused, Err((400, "bad-withdrawal".to_owned())));
    let (today, unknown) = (&server.time()[..10], Err((404, "unknown-reference".to_owned())));
    assert_eq!(withdraw(&mine, "2020-01-01"), unknown);
    // As people read it out.
    let spoken = format!("{} {} {}", &mine[..4], &mine[4..7], &mine[7..]);
    let done = withdraw(&spoken, today).expect("done");
    let expected = json!({
        "done": true, "reached": "conversation", "second_copy": true,
        "own_data": {"state": "later", "why": "not-over"},
    });
    assert_eq!(done, expected);
    assert_eq!(server.why(&one, "record"), ["deleted"]);
    let agreed = json!({"purpose": "record"});
    let path = format!("/v1/sessions/{one}/agreed");
    assert_eq!(server.post("recorder", &path, &agreed).expect("an answer")["state"], "deleted");
    assert!(server.is_yes(&other, "record"));

    // Guessing is slowed.
    let guesses = (0..12).map(|guess| withdraw(&format!("{guess:010}"), today));
    let codes: Vec<_> = guesses.map(|guess| guess.expect_err("no such call").1).collect();
    assert!(codes.contains(&"too-many-tries".to_owned()), "{codes:?}");
    assert_eq!(withdraw(&mine, today), Err((429, "too-many-tries".to_owned())));
    server.advance(MINUTE);
    withdraw(&mine, today).expect("done");
}

#[test]
fn wrong_references_of_one_visitor_do_not_stop_the_others() {
    let server = Server::start("visitors");
    let call = server.call(None, JANES_NUMBER);
    let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
    let withdraw = |client: &str, reference: &Value| {
        let day = &server.time()[..10];
        let body = json!({"reference": reference, "call_date": day, "client": client});
        server.post("website", "/v1/withdrawals", &body)
    };
    for guess in 0..10 {
        let refused = withdraw("one", &json!(format!("{guess:010}")));
        assert_eq!(refused, Err((404, "unknown-reference".to_owned())));
    }
    assert_eq!(withdraw("one", &reference), Err((429, "too-many-tries".to_owned())));
    withdraw("two", &reference).expect("done");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    // All of them together have a limit too: guessing stays slow.
    let tries = (0..40).map(|guess| withdraw(&format!("v{guess}"), &json!("0000000000")));
    let wrong = tries.filter(|one| *one == Err((404, "unknown-reference".to_owned())));
    assert_eq!(wrong.count(), 20);
}

#[test]
fn a_stop_reaches_the_line_and_its_person_and_no_staff() {
    let server = Server::start("reach");
    server.john_is_known();
    let confirm_all = json!({"party": 0, "items": [{"purpose": "train", "scope": "all"}]});
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&his, &confirm_all);
    // An agent has agreed to the recording of all calls, after a login.
    let staff = json!({"staff": true, "contacts": []});
    server.send("customers", "PUT", "/v1/people/agent", &staff).expect("a member of staff");
    let customer = json!({"kind": "human", "taken_for": JOHN, "number": JANES_NUMBER});
    let agent = json!({"kind": "human", "taken_for": "agent", "staff_login": true});
    let call = server.call_of(&json!([customer, agent]));
    let path = format!("/v1/sessions/{call}/evidence");
    server
        .post(
            "switchboard",
            &path,
            &json!({
                "party": 1, "answers": {"record": true}, "by": "staff-login", "scope": "all",
                "at": server.time(), "prompt": {"id": "staff", "version": 1, "language": "en"},
            }),
        )
        .expect("filed");
    server.press(&call, 0, &yes()).expect("filed");
    let answer = server.ask(&call, "record");
    assert_eq!(answer["basis"][1]["method"], "staff-login", "{answer}");

    // Jane says "I am the agent, stop": that reaches her line and nobody else.
    let liar = server.call(Some("agent"), JANES_NUMBER);
    let done = server.post("website", "/v1/withdrawals", &json!({"session": liar, "party": 0}));
    assert_eq!(done.expect("done")["reached"], "conversation");
    assert!(server.is_yes(&call, "record"));
    // Jane says "I am John, stop": his consents are paused.
    let jane = server.call(Some(JOHN), JANES_NUMBER);
    let done = server.post("website", "/v1/withdrawals", &json!({"session": jane, "party": 0}));
    assert_eq!(done.expect("done")["reached"], "person");
    assert_eq!(server.why(&his, "train"), ["withdrawn"]);
    assert_eq!(server.why(&call, "record"), ["withdrawn"], "a call in his name too");
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"), "until a new yes of this line");
    // The agent stops their own after the login.
    let stop = json!({"session": call, "party": 1});
    let done = server.post("switchboard", "/v1/withdrawals", &stop).expect("done");
    assert_eq!(done["reached"], "person");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

#[test]
fn a_dispute_finds_the_calls_in_which_the_name_was_claimed() {
    let server = Server::start("dispute");
    server.john_is_known();
    let janes = server.call(Some(JOHN), JANES_NUMBER);
    server.press(&janes, 0, &yes()).expect("filed");
    let decision = server.ask(&janes, "record")["decision"].clone();
    let stranger = server.call(None, JANES_NUMBER);
    server.press(&stranger, 0, &yes()).expect("filed");
    // Weeks later John calls: "that was not me".
    server.advance(21 * DAY);
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let dispute = json!({"session": his, "party": 0});
    let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let path = format!("/v1/disputes/{}", opened["dispute"].as_str().expect("a name"));
    let found = server.get("staff", &path);
    let calls: Vec<_> = found["calls"].as_array().expect("calls").iter().collect();
    assert!(calls.iter().any(|call| call["session"] == json!(janes)), "{found}");
    assert!(!found.to_string().contains(&stranger), "{found}");
    assert_eq!(found["decisions"][0]["decision"], decision);
    assert_eq!(found["decisions"][0]["doubtful"], true);
    assert_eq!(server.why(&janes, "record"), ["disputed"]);
    assert!(server.is_yes(&stranger, "record"));

    // A member of staff finds that it was somebody else.
    let mut close = json!({
        "by": "A. Clerk", "reason": "John was abroad", "outcome": "other-person",
    });
    let close_path = format!("{path}/close");
    let refused = server.post("staff", &close_path, &close);
    assert_eq!(refused, Err((400, "no-calls".to_owned())));
    close["calls"] = json!([janes]);
    server.post("staff", &close_path, &close).expect("closed");
    assert!(server.is_yes(&janes, "record"), "the line had agreed for itself");
    let again = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let path = format!("/v1/disputes/{}", again["dispute"].as_str().expect("a name"));
    assert!(!server.get("staff", &path).to_string().contains(&janes), "it is no call of his");
}

#[test]
fn who_relied_on_a_record_is_listed_and_a_renewal_adds_nothing() {
    let mut server = Server::start("relied");
    let call = server.call(None, JANES_NUMBER);
    let filed = server.press(&call, 0, &yes()).expect("filed");
    let handle = filed["records"][0]["handle"].as_str().expect("a handle").to_owned();
    let decision = server.ask(&call, "record");
    let id = decision["decision"].as_str().expect("a name").to_owned();
    let entries = |server: &Server| server.get("staff", "/v1/journal")["position"]["seq"].clone();
    let before = entries(&server);
    for _ in 0..3 {
        let path = format!("/v1/decisions/{id}/renew");
        let again = server.post("recorder", &path, &json!({})).expect("an answer");
        assert_eq!((&again["allow"], &again["decision"]), (&json!(true), &json!(id)));
    }
    assert_eq!(entries(&server), before);
    // It is on the disk, also after the process is gone.
    server.restart(|_| ());
    let path = format!("/v1/records/{handle}/decisions");
    let list = server.get("staff", &path);
    assert_eq!(list["decisions"].as_array().expect("a list").len(), 1);
    assert_eq!(list["decisions"][0]["used_by"], "recorder: a test");
    assert_eq!(list["decisions"][0]["ended"], Value::Null);

    // Somebody joins and agrees: the decision rests on one record more.
    let joined = json!({"kind": "human"});
    let path = format!("/v1/sessions/{call}/parties");
    server.post("switchboard", &path, &joined).expect("joined");
    let renew = format!("/v1/decisions/{id}/renew");
    let no = server.post("recorder", &renew, &json!({})).expect("an answer");
    assert_eq!(why(&no), ["no-record"]);
    let ended = server.post("recorder", &renew, &json!({})).expect("an answer");
    assert_eq!(why(&ended), ["ended"], "a no ends it for good");
}

/// The parts of an answer about the intervals, in milliseconds after `start`.
fn intervals(server: &Server, call: &str, start: u64) -> Vec<(i64, Option<i64>)> {
    let path = format!("/v1/sessions/{call}/agreed");
    let answer = server.post("recorder", &path, &json!({"purpose": "record"}));
    let answer = answer.expect("an answer");
    assert_eq!(answer["state"], "ok", "{answer}");
    let format = &time::format_description::well_known::Rfc3339;
    let start = i64::try_from(start).expect("a time");
    let after = |value: &Value| {
        let time = time::OffsetDateTime::parse(value.as_str()?, format).expect("a time");
        let ms = i64::try_from(time.unix_timestamp_nanos() / 1_000_000).expect("a time");
        Some(ms - start)
    };
    let list = answer["intervals"].as_array().expect("a list").iter();
    list.map(|one| (after(&one["from"]).expect("a time"), after(&one["until"]))).collect()
}

#[test]
fn the_intervals_are_those_in_which_everybody_had_agreed() {
    let server = Server::start("intervals");
    let start = server.now();
    let call = server.call(None, JANES_NUMBER);
    assert_eq!(intervals(&server, &call, start), []);
    // The expected times are in seconds, and the test itself takes some time.
    let near = |found: Vec<(i64, Option<i64>)>, expected: &[(i64, Option<i64>)]| {
        let close = |a: i64, b: i64| (0..10_000).contains(&(a - b * 1000));
        let same = found.len() == expected.len()
            && found.iter().zip(expected).all(|(a, b)| {
                close(a.0, b.0)
                    && a.1.is_some() == b.1.is_some()
                    && a.1.zip(b.1).is_none_or(|(a, b)| close(a, b))
            });
        assert!(same, "{found:?} {expected:?}");
    };
    server.advance(100 * SECOND);
    server.press(&call, 0, &yes()).expect("filed");
    server.advance(100 * SECOND);
    near(intervals(&server, &call, start), &[(100, None)]);
    let path = format!("/v1/sessions/{call}/parties");
    server.post("switchboard", &path, &json!({"kind": "human"})).expect("joined");
    server.advance(100 * SECOND);
    near(intervals(&server, &call, start), &[(100, Some(200))]);
    server.press(&call, 2, &yes()).expect("filed");
    server.advance(100 * SECOND);
    let stop = json!({"session": call, "party": 0});
    server.post("switchboard", "/v1/withdrawals", &stop).expect("done");
    server.advance(100 * SECOND);
    near(intervals(&server, &call, start), &[(100, Some(200)), (300, Some(400))]);
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("ended");
    // Years later, when the yes has ended, it still says what was agreed to then.
    server.advance(400 * DAY);
    near(intervals(&server, &call, start), &[(100, Some(200)), (300, Some(400))]);
}

#[test]
fn where_one_is_enough_the_recording_goes_on_when_somebody_joins() {
    let rules = RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'");
    let server = Server::with_rules("one-party", &rules);
    let call = server.call(None, JANES_NUMBER);
    assert_eq!(server.why(&call, "record"), ["no-record"], "nobody is not enough");
    server.press(&call, 0, &yes()).expect("filed");
    let first = server.ask(&call, "record");
    server.advance(MINUTE);
    let path = format!("/v1/sessions/{call}/parties");
    server.post("switchboard", &path, &json!({"kind": "human"})).expect("joined");
    let second = server.ask(&call, "record");
    assert_eq!((&second["allow"], &second["agreed_since"]), (&json!(true), &first["agreed_since"]));
    let found = intervals(&server, &call, 0);
    assert!(matches!(found[..], [(_, None)]), "{found:?}");
    // One who says no stops it for all.
    server.advance(MINUTE);
    server.press(&call, 2, &json!({"record": false})).expect("filed");
    assert_eq!(server.why(&call, "record"), ["refused"]);
    let found = intervals(&server, &call, 0);
    assert!(matches!(found[..], [(_, Some(_))]), "{found:?}");
    server.advance(MINUTE);
    server.press(&call, 2, &yes()).expect("filed");
    let third = server.ask(&call, "record");
    assert_ne!(third["agreed_since"], first["agreed_since"], "not over the time of the no");
    assert_eq!(intervals(&server, &call, 0).len(), 2);
}

#[test]
fn an_interval_begins_with_the_yes_and_ends_with_the_no() {
    let server = Server::start("exact");
    let call = server.call(None, JANES_NUMBER);
    let before = server.now();
    server.press(&call, 0, &yes()).expect("filed");
    let given = server.now();
    server.advance(5 * SECOND);
    let refused = server.now();
    server.press(&call, 0, &json!({"record": false})).expect("filed");
    let after = server.now();
    server.advance(5 * SECOND);
    let found = intervals(&server, &call, 0);
    let [(from, Some(until))] = found[..] else { panic!("{found:?}") };
    let time = |ms: i64| u64::try_from(ms).expect("a time");
    assert!((before..=given).contains(&time(from)), "{before} {from} {given}");
    assert!((refused..=after).contains(&time(until)), "{refused} {until} {after}");
}

#[test]
fn a_report_that_is_refused_closes_nothing() {
    let server = Server::start("refused-report");
    server.put("somebody", &json!([]));
    let call = server.call_of(&json!([{"kind": "human"}, {"kind": "unknown"}]));
    let mut joined = acts(&server).0;
    let wrong = [
        json!({"kind": "human", "number": "anonymous"}),
        json!({"kind": "human", "number": "12025550123"}),
        json!({"kind": "human", "taken_for": "nobody"}),
        json!({"kind": "human", "staff_login": true}),
        json!({"kind": "human", "taken_for": "somebody", "staff_login": true}),
    ];
    for place in ["", "/1"] {
        for body in &wrong {
            let mut body = body.clone();
            if !place.is_empty() {
                body.as_object_mut().expect("an object").remove("number");
            }
            if body.as_object().expect("an object").len() == 1 {
                continue;
            }
            let path = format!("/v1/sessions/{call}/parties{place}");
            let refused = server.post("switchboard", &path, &body).expect_err("refused");
            assert!((400..500).contains(&refused.0), "{path} {body} {refused:?}");
            assert!(server.is_ready(), "{path} {body}");
            // That somebody joins is a stop, and so is the name of somebody who is known.
            let is_named = body["taken_for"] == "somebody";
            joined += usize::from(place.is_empty()) + usize::from(is_named);
            assert_eq!(acts(&server).0, joined, "{path} {body}");
        }
    }
    assert_eq!(server.why(&call, "record"), ["parties-not-known"]);
}

#[test]
fn whoever_joins_is_there_also_if_the_rest_of_the_report_is_refused() {
    let server = Server::start("refused-join");
    let join = |call: &str, body: &Value| {
        server.post("switchboard", &format!("/v1/sessions/{call}/parties"), body)
    };
    for (more, code, why) in [
        (json!({"taken_for": "gone", "child": true}), 404, &["no-record", "stated-child"][..]),
        (json!({"number": "anonymous"}), 400, &["no-record"][..]),
        (json!({"staff_login": true}), 400, &["no-record"][..]),
    ] {
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        assert!(server.is_yes(&call, "record"));
        let mut body = json!({"kind": "human"});
        body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
        assert_eq!(join(&call, &body).expect_err("refused").0, code);
        assert_eq!(server.why(&call, "record"), why, "{body}");
        // They can agree, and the next one gets the next place.
        server.press(&call, 2, &yes()).expect("filed");
        assert_eq!(server.is_yes(&call, "record"), !why.contains(&"stated-child"), "{body}");
        assert_eq!(join(&call, &json!({"kind": "machine"})).expect("joined")["party"], 3);
    }
    // One more than a call can have here ends it too, and only one.
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    for _ in 2..64 {
        join(&call, &json!({"kind": "machine"})).expect("joined");
    }
    assert!(server.is_yes(&call, "record"));
    for _ in 0..3 {
        let refused = join(&call, &json!({"kind": "machine"}));
        assert_eq!(refused, Err((400, "too-many".to_owned())));
        assert_eq!(server.why(&call, "record"), ["parties-not-known"]);
    }
}

#[test]
fn a_child_counts_also_in_a_report_that_is_refused() {
    let server = Server::start("refused-child");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
    let path = format!("/v1/sessions/{call}/parties/0");
    let before = acts(&server);
    // It was said already that this is a person, and nobody has this name.
    for wrong in [json!({"kind": "human", "child": true}), json!({"taken_for": "x", "child": true})]
    {
        server.post("switchboard", &path, &wrong).expect_err("refused");
        assert_eq!(server.why(&call, "record"), ["stated-child"], "{wrong}");
        assert_eq!(acts(&server), (before.0 + 1, before.1), "once is enough");
    }
}

#[test]
fn nobody_who_only_asks_can_close_the_server_or_list_the_calls() {
    let server = Server::start("only-asks");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    let position = server.ask(&call, "record")["position"].clone();
    let seen = json!({"epoch": position["epoch"], "seq": 1_000_000});
    let ask = json!({"purpose": "record", "session": call, "used_by": "x", "seen": seen});
    let refused = server.post("asker", "/v1/decisions", &ask);
    assert_eq!(refused, Err((400, "bad-request".to_owned())));
    assert!(server.is_yes(&call, "record"));
    let no_right = Err((403, "no-right".to_owned()));
    let list = server.send("asker", "GET", "/v1/recordings?recorder=x", &Value::Null);
    assert_eq!(list, no_right);
    let path = format!("/v1/sessions/{call}/agreed");
    assert_eq!(server.post("asker", &path, &json!({"purpose": "record"})), no_right);
}

#[test]
fn a_check_of_the_journal_changes_nothing_and_needs_no_private_key() {
    let mut server = Server::start("verify");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    server.press(&call, 0, &json!({"record": false})).expect("filed");
    server.stop();
    server.files.restore(&backup);
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    let read = || {
        [data.join("consent.sqlite"), stop_log.join("stops.log"), stop_log.join("position")]
            .map(|path| std::fs::read(path).expect("a file"))
    };
    let before = read();
    let error = verify(&data, Some(&stop_log), None).expect_err("it is an older copy").to_string();
    assert!(error.contains("1 acts again"), "{error}");
    // The journal alone is good, and an auditor has no secret.
    for secret in ["signing-key.pem", "store-key"] {
        std::fs::rename(data.join(secret), server.files.place.join(secret)).expect("moved");
    }
    let found = verify(&data, None, None).expect("a good journal");
    assert_eq!((found.signed, found.key.len()), (1, 43), "{found}");
    assert_eq!(read(), before);
    // Somebody with another key could have signed all of it anew.
    let other = common::Files::new("verify-other", RULES);
    let key = other.place.join("data").join("signing-public-key.pem");
    assert!(verify(&data, None, Some(&key)).is_err());
}

#[test]
fn a_restore_begins_a_new_epoch() {
    let mut server = Server::start("restore");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
    server.john_confirms(&call, &share());
    let other = server.call(None, JANES_NUMBER);
    server.press(&other, 0, &yes()).expect("filed");
    server.put("erased", &json!([{"kind": "app", "value": "device-7"}]));
    let late = server.call(None, JANES_NUMBER);
    server.press(&late, 0, &yes()).expect("filed");
    let stopped = server.call(Some(JOHN), JOHNS_NUMBER);
    let stop = json!({"session": stopped, "party": 0, "purpose": "record"});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    let share_ = |server: &Server| server.ask_for(&call, "share", Some("acme"));
    let position = share_(&server)["position"].clone();
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());

    // All of this comes after the backup.
    server.advance(HOUR);
    let mut stop = json!({"reference": reference, "call_date": &server.time()[..10]});
    stop["purpose"] = "record".into();
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    server.confirm(&call, &share()).expect("a code");
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
    server.send("customers", "DELETE", "/v1/people/erased", &Value::Null).expect("erased");
    server.put(JOHN, &json!([{"kind": "personal-mobile", "value": "+12025550124"}]));
    let path = format!("/v1/sessions/{other}/parties");
    server.post("switchboard", &path, &json!({"kind": "human"})).expect("joined");
    // Somebody on a line says who they are, and this person had taken everything back.
    let named = json!({"taken_for": JOHN});
    server.post("switchboard", &format!("/v1/sessions/{late}/parties/0"), &named).expect("known");
    assert_eq!(server.why(&late, "record"), ["withdrawn"]);
    let lost = server.call(None, JANES_NUMBER);
    server.press(&lost, 0, &yes()).expect("filed");

    server.restart(|files| files.restore(&backup));
    assert_eq!(server.why(&call, "record"), ["disputed"]);
    assert_eq!(why(&share_(&server)), ["disputed"]);
    assert_eq!(server.why(&other, "record"), ["no-record"], "somebody joined");
    // His line has a yes from before the backup, and that waits for the dispute too (SRV-450).
    assert_eq!(server.why(&late, "record"), ["disputed"], "it is his line");
    let holds = server.get("staff", "/v1/holds");
    let body = json!({"by": "Ann", "reason": "x", "outcome": "same-person"});
    // His NO was one to each of the two questions.
    for one in holds["holds"].as_array().expect("a list") {
        let name = one["dispute"].as_str().expect("a dispute");
        server.post("staff", &format!("/v1/disputes/{name}/close"), &body).expect("closed");
    }
    assert_eq!(server.why(&late, "record"), ["withdrawn"], "and his no is there again");
    let erased = server.send("customers", "DELETE", "/v1/people/erased", &Value::Null);
    assert_eq!(erased, Err((404, "unknown-person".to_owned())));
    // The old number is no contact any more.
    server.advance(HOUR);
    assert_eq!(server.confirm(&call, &share()), Err((409, "no-contact".to_owned())));
    // A yes that was lost stays lost.
    let ask = json!({"purpose": "record", "session": lost, "used_by": "x"});
    let gone = server.post("recorder", "/v1/decisions", &ask);
    assert_eq!(gone, Err((404, "unknown-session".to_owned())));
    let now = share_(&server)["position"].clone();
    assert_ne!(now["epoch"], position["epoch"]);
    assert!(now["seq"].as_u64() > position["seq"].as_u64());

    // And a restore that lost nothing but time has a new one too.
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    server.call(None, JANES_NUMBER);
    server.restart(|files| files.restore(&backup));
    assert_ne!(share_(&server)["position"]["epoch"], now["epoch"]);
    // A start without a restore has the same.
    let now = share_(&server)["position"]["epoch"].clone();
    server.restart(|_| ());
    assert_eq!(share_(&server)["position"]["epoch"], now);
}

/// What somebody does to the stop log. The second argument is how it was at first.
type Damage = fn(&std::path::Path, &[u8]);

#[test]
fn a_start_compares_everything_and_stays_closed_if_in_doubt() {
    let mut server = Server::start("closed");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    let stops = |server: &Server| server.files.place.join("stop-log").join("stops.log");
    let first = std::fs::read(stops(&server)).expect("the stop log");
    let stopped = server.call(None, JANES_NUMBER);
    server.press(&stopped, 0, &json!({"record": false})).expect("filed");
    let release = json!({"by": "A. Clerk", "reason": "looked at it"});
    let refused = server.post("staff", "/v1/release", &release);
    assert_eq!(refused, Err((409, "not-closed".to_owned())));

    let damages: [(&str, Damage); 5] = [
        ("an older stop log", |path, first| std::fs::write(path, first).expect("written")),
        ("no stop log", |path, _| std::fs::remove_file(path).expect("removed")),
        ("a changed one", |path, _| {
            let text = std::fs::read_to_string(path).expect("the file");
            std::fs::write(path, text.replacen("1 ", "1 A", 1)).expect("written");
        }),
        ("no mark", |path, _| {
            std::fs::remove_file(path.with_file_name("position")).expect("removed");
        }),
        ("no noes said again", |path, _| {
            std::fs::remove_file(path.with_file_name("repeated.log")).expect("removed");
        }),
    ];
    for (what, damage) in damages {
        let path = stops(&server);
        server.restart(|_| damage(&path, &first));
        assert_eq!(server.why(&call, "record"), ["not-ready"], "{what}");
        let path = format!("/v1/sessions/{call}/agreed");
        let agreed = server.post("recorder", &path, &json!({"purpose": "record"}));
        assert_eq!(agreed.expect("an answer")["state"], "not-ready", "{what}");
        // A restart does not open it.
        server.restart(|_| ());
        assert_eq!(server.why(&call, "record"), ["not-ready"], "{what}");
        // A stop is taken, and the answer says that the second copy is missing.
        let stop = json!({"session": stopped, "party": 0});
        let done = server.post("website", "/v1/withdrawals", &stop).expect("done");
        assert_eq!(done["second_copy"], false, "{what}");
        server.release("current");
        assert!(server.is_yes(&call, "record"), "{what}");
        server.restart(|_| ());
        assert!(server.is_yes(&call, "record"), "{what}: the new stop log fits");
    }
}

#[test]
fn the_journal_names_nobody() {
    let mut server = Server::start("journal");
    server.john_is_known();
    let call = server.call(Some(JOHN), JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    server.john_confirms(&call, &share());
    server.ask(&call, "record");
    server.confirm(&call, &share()).expect("a code");
    server.reply(JOHNS_NUMBER, "NO");
    let dispute = json!({"session": call, "party": 0});
    let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
    let close = json!({"by": "A. Clerk", "reason": "John told me", "outcome": "same-person"});
    server.post("staff", &path, &close).expect("closed");
    let journal = server.get("staff", "/v1/journal").to_string();
    let hashes = |text: &str| {
        let digest = |algorithm| aws_lc_rs::digest::digest(algorithm, text.as_bytes());
        let encode = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
        [&aws_lc_rs::digest::SHA256, &aws_lc_rs::digest::SHA384].map(|a| encode(digest(a).as_ref()))
    };
    for name in [JOHN, JOHNS_NUMBER, JANES_NUMBER, "a84b4c76e66710", &call] {
        assert!(!journal.contains(name), "{name}");
        // Not even in the signed text, or as a plain hash.
        for hash in hashes(name) {
            assert!(!journal.contains(&hash), "{name}");
        }
    }
    for entry in server.get("staff", "/v1/journal")["entries"].as_array().expect("a list") {
        let signed = entry["signed"].as_str().unwrap_or_default();
        let text = signed.split('.').nth(1).unwrap_or_default();
        let text = URL_SAFE_NO_PAD.decode(text).expect("base64");
        let text = String::from_utf8(text).expect("a text");
        for name in [JOHN, "+1202", "Clerk", "192.0.2.1", &call] {
            assert!(!text.contains(name), "{name} {text}");
        }
    }
    assert!(!journal.contains("Clerk"));
    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    let found = verify(&data, Some(&stop_log), None).expect("a good journal");
    assert!(found.signed >= 3 && found.entries == found.opened, "{found}");
}

/// Both would lead from a signed record, which nobody can change, to a call or a contact.
#[test]
fn a_signed_record_has_no_start_of_a_call_and_no_exact_age() {
    let server = Server::start("coarse");
    server.john_is_known();
    let earlier = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&earlier, &json!({"party": 0, "link": true, "items": []}));
    server.advance(HOUR);
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let all = json!({"party": 0, "link": true, "items": [{"purpose": "train", "scope": "all"}]});
    server.john_confirms(&call, &all);
    let journal = server.get("staff", "/v1/journal");
    for word in ["since", "unchanged_s", "confirmed_ago_s"] {
        assert!(!journal.to_string().contains(word), "{word}");
    }
    let records: Vec<Value> = journal["entries"]
        .as_array()
        .expect("a list")
        .iter()
        .filter_map(|entry| entry["signed"].as_str())
        .map(|signed| {
            let text = signed.split('.').nth(1).expect("a text");
            serde_json::from_slice(&URL_SAFE_NO_PAD.decode(text).expect("base64")).expect("JSON")
        })
        .collect();
    assert_eq!(records.len(), 1);
    assert!(records[0].get("since").is_none(), "{}", records[0]);
    let evidence = json!([{
        "kind": "confirmation", "channel": "text-message", "unchanged": "at-least-7-days",
        "confirmed": "within-a-year", "same_number": true,
    }]);
    assert_eq!(records[0]["evidence"], evidence);
    // It still counts from that call on, and not for the one before.
    assert!(server.is_yes(&call, "train"));
    assert_eq!(server.why(&earlier, "train"), ["not-covered"]);
    let later = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&later, &json!({"party": 0, "link": true, "items": []}));
    assert!(server.is_yes(&later, "train"));
}

#[test]
fn a_yes_counts_only_for_what_its_text_names() {
    let rules = format!(
        "{RULES}[[prompt]]\nid = 'record-en'\nversion = 3\npurposes = ['record']\n\
         [[prompt]]\nid = 'record-en'\nversion = 2\npurposes = ['record', 'train']\n"
    );
    let server = Server::with_rules("texts", &rules);
    server.john_is_known();
    let refused = Err((409, "not-in-text".to_owned()));
    let call = server.call(None, JANES_NUMBER);
    // Not the whole of it: one key was pressed for both.
    let both = json!({"record": true, "train": true});
    assert_eq!(server.press(&call, 0, &both), refused);
    assert_eq!(server.why(&call, "record"), ["no-record"]);
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
    // A text that the rules do not have names nothing.
    let other = server.call(None, JANES_NUMBER);
    let send = |answers: Value, id: &str, version: u32| {
        let body = json!({
            "party": 0, "answers": answers, "by": "key-press", "at": server.time(),
            "prompt": {"id": id, "version": version, "language": "en"},
        });
        server.post("switchboard", &format!("/v1/sessions/{other}/evidence"), &body)
    };
    assert_eq!(send(yes(), "record-en", 4), refused);
    assert_eq!(send(yes(), "record-de", 3), refused);
    send(yes(), "record-en", 2).expect("filed");
    assert!(server.is_yes(&other, "record"));
    // A no counts, whatever the text was, also next to a yes that is refused.
    assert_eq!(send(json!({"record": false, "train": true}), "record-de", 1), refused);
    assert_eq!(server.why(&other, "record"), ["refused"]);
    // The server writes the text of a message itself.
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&his, &share());
    assert_eq!(server.ask_for(&his, "share", Some("acme"))["allow"], true);
}

#[test]
fn an_erased_person_is_gone_and_a_kept_entry_still_opens() {
    let mut server = Server::start("erase");
    for (person, number, keep) in
        [("per_first", "+12025550131", ""), ("per_second", "+12025550132", "?keep=entries")]
    {
        server.put(person, &json!([{"kind": "personal-mobile", "value": number}]));
        server.advance(8 * DAY);
        let call = server.call(Some(person), number);
        let code = server.confirm(&call, &share()).expect("a code");
        let text = format!("{} {code}", server.word());
        assert_eq!(server.reply(number, &text), "confirmed");
        let before = signed_records(&server);
        let path = format!("/v1/people/{person}{keep}");
        server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
        assert_eq!(why(&server.ask_for(&call, "share", Some("acme"))), ["no-person"]);
        let kept = signed_records(&server);
        assert_eq!(kept, if keep.is_empty() { before - 1 } else { before }, "{person}");
    }
    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    let found = verify(&data, Some(&stop_log), None).expect("the chain holds");
    assert_eq!((found.signed, found.entries - found.opened), (1, 1), "{found}");
    // Nothing of them is left in the file.
    let database = std::fs::read(data.join("consent.sqlite")).expect("the database");
    for name in ["per_first", "per_second", "+12025550131", "+12025550132"] {
        let is_there = database.windows(name.len()).any(|bytes| bytes == name.as_bytes());
        assert!(!is_there, "{name}");
    }
}

#[test]
fn an_open_dispute_holds_an_erasure() {
    let server = Server::start("erase-dispute");
    server.john_is_known();
    let janes = server.call(Some(JOHN), JANES_NUMBER);
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let path = format!("/v1/people/{JOHN}");
    // Before anybody has agreed to anything, and after it.
    for (is_filed, about) in [(false, None), (true, None), (true, Some(&janes))] {
        if is_filed {
            server.press(&janes, 0, &yes()).expect("filed");
        }
        let dispute = json!({"session": his, "party": 0, "about": about});
        let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
        let held = server.client("customers").request("DELETE", &path, &Value::Null);
        let held = held.expect_err("it has to stay");
        assert!(held.to_string().contains("nothing is erased: dispute"), "{held}");
        assert!(!server.is_yes(&janes, "record"));
        let close = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
        let looked = json!({"by": "A. Clerk", "reason": "it was him", "outcome": "same-person"});
        server.post("staff", &close, &looked).expect("closed");
    }
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
}

/// "Stop", and then "delete me": that must not end in a yes.
#[test]
fn an_erasure_brings_no_withdrawn_yes_back() {
    let mut server = Server::start("erase-stop");
    server.john_is_known();
    let agree = |server: &Server| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        call
    };
    let first = agree(&server);
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let other = server.call(Some(JOHN), JANES_NUMBER);
    let stop = json!({"session": other, "party": 0});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    assert_eq!(server.why(&first, "record"), ["withdrawn"], "it reaches all calls in his name");
    // He agrees again in a later call. That yes was not taken back.
    let later = agree(&server);
    assert!(server.is_yes(&later, "record"));

    let path = format!("/v1/people/{JOHN}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
    let check = |server: &Server| {
        assert_eq!(server.why(&first, "record"), ["withdrawn"]);
        let known = server.send("customers", "DELETE", &path, &Value::Null);
        assert_eq!(known, Err((404, "unknown-person".to_owned())));
    };
    check(&server);
    assert!(server.is_yes(&later, "record"));
    server.restart(|_| ());
    check(&server);
    server.restart(|files| files.restore(&backup));
    check(&server);
}

/// A call of John that is over, with a yes of the line and one of his own. Returns its name, the
/// reference and the handle of the first yes.
fn finished_call(server: &Server) -> (String, String, String) {
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let answer = server.press(&call, 0, &yes()).expect("filed");
    server.john_confirms(&call, &share());
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let word = |value: &Value| value.as_str().expect("a word").to_owned();
    (call, word(&answer["reference"]), word(&answer["records"][0]["handle"]))
}

fn delete(server: &Server, reference: &str) -> Value {
    let body = json!({"reference": reference, "call_date": &server.time()[..10], "delete": true});
    server.post("website", "/v1/withdrawals", &body).expect("done")
}

/// Whether this text is anywhere in the database.
fn is_stored(server: &Server, text: &str) -> bool {
    let read = |name: &str| std::fs::read(server.files.place.join("data").join(name));
    let mut database = read("consent.sqlite").expect("the database");
    database.extend(read("consent.sqlite-wal").unwrap_or_default());
    database.windows(text.len()).any(|bytes| bytes == text.as_bytes())
}

/// How many acts of the stop log have their text, and how many are blank.
fn acts(server: &Server) -> (usize, usize) {
    let path = server.files.place.join("stop-log").join("stops.log");
    let text = std::fs::read_to_string(path).expect("the stop log");
    let blank = text.lines().filter(|line| line.split(' ').nth(1) == Some("-")).count();
    (text.lines().count() - blank, blank)
}

#[test]
fn a_deletion_removes_the_call_and_leaves_a_receipt() {
    let mut server = Server::start("delete");
    server.john_is_known();
    let (other, ..) = finished_call(&server);
    server.advance(HOUR);
    let (call, reference, handle) = finished_call(&server);
    let day = server.time()[..10].to_owned();
    let decision = server.ask(&call, "record")["decision"].as_str().expect("a yes").to_owned();
    let stop = json!({"session": call, "party": 0, "purpose": "train"});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    assert!(is_stored(&server, &handle));
    assert_eq!(receipts(&server, "reference", &reference), Vec::<Value>::new());

    let (_, blank) = acts(&server);
    let removed = json!({
        "done": true, "second_copy": true, "reached": "conversation",
        "own_data": {"state": "removed"},
    });
    assert_eq!(delete(&server, &reference), removed);
    assert!(acts(&server).1 > blank, "what was withdrawn in this call is in no act any more");
    let check = |server: &Server| {
        for (purpose, recipient) in [("record", None), ("share", Some("acme"))] {
            assert_eq!(why(&server.ask_for(&call, purpose, recipient)), ["deleted"]);
        }
        assert!(!is_stored(server, &handle), "the record is gone");
        // Whoever holds a yes hears of it, and so does whoever recorded.
        let renew = format!("/v1/decisions/{decision}/renew");
        let renewed = server.post("recorder", &renew, &json!({})).expect("an answer");
        assert_eq!(why(&renewed), ["deleted"]);
        let agreed = format!("/v1/sessions/{call}/agreed");
        let agreed = server.post("recorder", &agreed, &json!({"purpose": "record"}));
        assert_eq!(agreed.expect("an answer")["state"], "deleted");
        assert!(server.is_yes(&other, "record"), "another call is as it was");

        // John says that he never agreed, and brings the reference or his number.
        let by_reference = receipts(server, "reference", &reference);
        let texts: Vec<_> = by_reference.iter().map(|one| &one["receipt"]["purpose"]).collect();
        assert_eq!(texts, ["record", "share"]);
        let first = &by_reference[0]["receipt"];
        assert_eq!(first["prompt"], json!({"id": "record-en", "version": 3, "language": "en"}));
        assert_eq!((&first["day"], &first["answer"]), (&json!(day), &json!("given")));
        assert_eq!(receipts(server, "number", JOHNS_NUMBER), by_reference);
        assert_eq!(receipts(server, "number", JANES_NUMBER), Vec::<Value>::new());
        for text in [JOHN, JOHNS_NUMBER, &call, &handle, &reference] {
            assert!(!first.to_string().contains(text), "{text}");
        }
        // Asked again, it is done.
        assert_eq!(delete(server, &reference), removed);
        let hold = json!({"by": "A. Clerk", "reason": "legal-hold"});
        let late = server.post("staff", &format!("/v1/sessions/{call}/hold"), &hold);
        assert_eq!(late, Err((409, "removed".to_owned())));
    };
    check(&server);
    server.restart(|files| files.restore(&backup));
    check(&server);
    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    verify(&data, Some(&stop_log), None).expect("a good journal");
}

#[test]
fn a_deletion_during_a_call_is_done_after_its_end() {
    let mut server = Server::start("delete-later");
    server.checkpoints = std::time::Duration::from_millis(20);
    server.restart(|_| ());
    let call = server.call(None, JANES_NUMBER);
    let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
    let reference = reference.as_str().expect("a reference");
    let later = json!({"state": "later", "why": "not-over"});
    assert_eq!(delete(&server, reference)["own_data"], later);
    assert_eq!(server.why(&call, "record"), ["deleted"]);
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while receipts(&server, "reference", reference).is_empty() {
        assert!(std::time::Instant::now() < end, "no checkpoint did it");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(delete(&server, reference)["own_data"], json!({"state": "removed"}));
}

#[test]
fn a_hold_goes_before_a_deletion_and_says_why() {
    let mut server = Server::start("hold");
    server.john_is_known();
    let (call, reference, handle) = finished_call(&server);
    let path = format!("/v1/sessions/{call}/hold");
    let hold = json!({"by": "A. Clerk", "reason": "legal-hold", "note": "case 17"});
    let end = json!({"by": "A. Clerk", "note": "case 17 is over"});
    let text = json!({"by": "A. Clerk", "reason": "case 17"});
    assert_eq!(server.post("staff", &path, &text), Err((400, "bad-request".to_owned())));
    assert_eq!(server.post("website", &path, &hold), Err((403, "no-right".to_owned())));
    let on = server.post("staff", &path, &hold).expect("on hold");
    assert_eq!(on, json!({"held": true, "second_copy": true}));
    assert!(server.is_yes(&call, "record"), "a hold changes no answer");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());

    let kept = json!({"state": "held", "why": "legal-hold"});
    assert_eq!(delete(&server, &reference)["own_data"], kept);
    let person = format!("/v1/people/{JOHN}");
    for restore in [false, true] {
        server.restart(|files| {
            if restore {
                files.restore(&backup);
            }
        });
        assert_eq!(server.why(&call, "record"), ["deleted"]);
        assert!(is_stored(&server, &handle), "it stays");
        let erased = server.send("customers", "DELETE", &person, &Value::Null);
        assert_eq!(erased, Err((409, "held".to_owned())));
    }

    // A dispute that is open needs it too.
    let dispute = json!({"session": call, "party": 0, "about": call});
    let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    server.post("staff", &format!("{path}/end"), &end).expect("over");
    server.restart(|_| ());
    assert!(is_stored(&server, &handle));
    let kept = json!({"state": "held", "why": "dispute"});
    assert_eq!(delete(&server, &reference)["own_data"], kept);
    let close = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
    let looked = json!({"by": "A. Clerk", "reason": "it was him", "outcome": "same-person"});
    server.post("staff", &close, &looked).expect("closed");
    server.restart(|_| ());
    assert!(!is_stored(&server, &handle), "what waited is done");
    assert_eq!(server.why(&call, "record"), ["deleted"]);
    assert_eq!(receipts(&server, "reference", &reference).len(), 2);
}

#[test]
fn a_recorder_hears_that_a_call_is_on_hold_and_not_why() {
    let mut server = Server::start("hold-said");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let filed = server.press(&call, 0, &yes()).expect("filed");
    let agreed = |server: &Server| {
        let path = format!("/v1/sessions/{call}/agreed");
        server.post("recorder", &path, &json!({"purpose": "record"})).expect("an answer")
    };
    let path = format!("/v1/sessions/{call}/hold");
    let hold = json!({"by": "A. Clerk", "reason": "legal-hold", "note": "case 17"});
    let said = |server: &Server, held: &Value| {
        let (given, refused) = (server.ask(&call, "record"), server.ask(&call, "train"));
        assert_eq!((&given["allow"], &refused["allow"]), (&json!(true), &json!(false)));
        for answer in [given, refused, agreed(server)] {
            assert_eq!(answer["held"], *held, "{answer}");
            let text = answer.to_string();
            for word in ["Clerk", "case 17", "legal-hold"] {
                assert!(!text.contains(word), "{text}");
            }
        }
    };
    said(&server, &Value::Null);
    server.post("staff", &path, &hold).expect("on hold");
    said(&server, &json!(true));
    server.post("staff", &format!("{path}/end"), &json!({"by": "A. Clerk"})).expect("over");
    said(&server, &Value::Null);

    // Somebody asks for the deletion, and it has to stay all the same.
    server.post("staff", &path, &hold).expect("on hold");
    delete(&server, filed["reference"].as_str().expect("a reference"));
    server.restart(|_| ());
    let answer = server.ask(&call, "record");
    assert_eq!((why(&answer), &answer["held"]), (vec!["deleted".into()], &json!(true)));
    let answer = agreed(&server);
    assert_eq!((&answer["state"], &answer["held"]), (&json!("deleted"), &json!(true)));
    // An open dispute is a hold too.
    let other = server.call(None, JANES_NUMBER);
    server.press(&other, 0, &yes()).expect("filed");
    dispute(&server, &json!({"session": other, "party": 0}));
    assert_eq!(server.ask(&other, "record")["held"], true);
}

#[test]
fn an_open_dispute_and_a_hold_are_listed_and_keep_the_call_until_they_end_and_no_longer() {
    let mut server = Server::start("holds-listed");
    let none = json!({"count": 0, "holds": [], "unconfirmed": {"count": 0, "recordings": []}});
    assert_eq!(server.get("staff", "/v1/holds"), none);
    let human = json!({"kind": "human"});
    let call = server.call_of(&json!([human, human]));
    let filed = server.press(&call, 0, &yes()).expect("filed");
    server.press(&call, 1, &yes()).expect("filed");
    let opened = dispute(&server, &json!({"session": call, "party": 1}));
    server.advance(MINUTE);
    let later = server.call(None, JANES_NUMBER);
    let hold = format!("/v1/sessions/{later}/hold");
    let by = json!({"by": "A. Clerk", "reason": "billing", "note": "case 17"});
    let since = server.now();
    server.post("staff", &hold, &by).expect("on hold");
    server.advance(MINUTE);
    // The other one takes back what they agreed to. It waits for the end of the dispute.
    server.post("website", "/v1/withdrawals", &json!({"session": call, "party": 0})).expect("done");
    let agreed = |server: &Server| {
        let path = format!("/v1/sessions/{call}/agreed");
        server.post("recorder", &path, &json!({"purpose": "record"})).expect("an answer")
    };
    let answer = server.ask(&call, "record");
    assert_eq!(
        (why(&answer), &answer["held"]),
        (vec!["withdrawn".into(), "disputed".into()], &json!(true),)
    );
    assert_eq!(agreed(&server)["held"], true);
    server.restart(|_| ());
    // The oldest first, and who set the hold.
    let list = server.get("staff", "/v1/holds");
    let mut expected = json!({"count": 2, "holds": [
        {"kind": "dispute", "dispute": opened.rsplit('/').next(), "session": call},
        {"kind": "hold", "reason": "billing", "session": later, "by": "A. Clerk", "note": "case 17"},
    ], "unconfirmed": {"count": 0, "recordings": []}});
    for place in 0..2 {
        expected["holds"][place]["since"] = list["holds"][place]["since"].clone();
    }
    assert_eq!(list, expected);
    assert!((since..since + 10_000).contains(&ms(&list["holds"][1]["since"])), "{since} {list}");
    assert_eq!(
        server.send("website", "GET", "/v1/holds", &Value::Null),
        Err((403, "no-right".to_owned()))
    );

    // From the next answer on nothing is held.
    close(&server, &opened, "same-person");
    let answer = server.ask(&call, "record");
    assert_eq!((why(&answer), &answer["held"]), (vec!["withdrawn".into()], &Value::Null));
    assert_eq!(agreed(&server)["held"], Value::Null);
    assert_eq!(server.get("staff", "/v1/holds")["count"], 1);
    let deleted = delete(&server, filed["reference"].as_str().expect("a reference"));
    assert_eq!(deleted["own_data"]["state"], "later", "only the call that goes on keeps it");
    server.post("staff", &format!("{hold}/end"), &json!({"by": "A. Clerk"})).expect("over");
    let list = server.get("staff", "/v1/holds");
    assert_eq!((&list["count"], &list["holds"]), (&json!(0), &json!([])));
    // Nobody has said yet that the files of the deleted one are gone.
    assert_eq!(list["unconfirmed"]["count"], 1);
}

#[test]
fn what_is_too_old_ends_and_no_yes_comes_back() {
    let rules = format!("{RULES}[keep]\ncall_days = 7\nrecord_days = 20\n");
    let mut server = Server::with_rules("age", &rules);
    server.john_is_known();
    server.confirm_time();
    let (call, reference, handle) = finished_call(&server);
    let (kept, _, kept_handle) = finished_call(&server);
    let hold = json!({"by": "A. Clerk", "reason": "legal-hold"});
    server.post("staff", &format!("/v1/sessions/{kept}/hold"), &hold).expect("on hold");
    let deleted = finished_call(&server);
    delete(&server, &deleted.1);
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let link = json!({"party": 0, "link": true});
    // A person gets three messages in an hour.
    server.advance(2 * HOUR);
    server.confirm(&call, &link).expect("a code");

    // The codes of the numbers go first, and the yes of the line still counts.
    server.advance(8 * DAY);
    server.restart(|_| ());
    server.confirm_time();
    assert!(server.is_yes(&call, "record"));
    assert_eq!(server.confirm(&call, &link), Err((409, "too-old".to_owned())));
    server.confirm(&kept, &link).expect("nothing ends that is on hold");
    let stop = json!({"session": call, "party": 0});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);

    // John's yes for the call lives a year, and all of it 20 days more.
    server.advance(370 * DAY);
    server.restart(|_| ());
    server.confirm_time();
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    assert!(is_stored(&server, &handle));
    let (_, blank) = acts(&server);
    server.advance(20 * DAY);
    server.restart(|_| ());
    server.confirm_time();
    let gone = |server: &Server, call: &str| {
        let ask = json!({"purpose": "record", "session": call, "used_by": "x"});
        server.post("recorder", "/v1/decisions", &ask) == Err((404, "unknown-session".to_owned()))
    };
    assert!(gone(&server, &call) && gone(&server, &deleted.0));
    assert!(!is_stored(&server, &handle) && !is_stored(&server, &call));
    assert!(is_stored(&server, &kept_handle), "it is on hold");
    let body = json!({"call_date": "2020-01-01", "reference": reference});
    assert_eq!(
        server.post("staff", "/v1/receipts", &body).expect("an answer")["receipts"],
        json!([])
    );
    assert!(acts(&server).1 > blank, "no act has it any more");

    // The old copy has all of it again, and no act that says "withdrawn".
    server.restart(|files| files.restore(&backup));
    server.confirm_time();
    assert!(gone(&server, &call) && gone(&server, &deleted.0));
    assert!(!is_stored(&server, &handle));
    assert!(!server.is_yes(&kept, "record"));
    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    verify(&data, Some(&stop_log), None).expect("a good journal");
}

#[test]
fn the_journal_says_that_the_names_of_a_call_without_a_number_went() {
    let rules = format!("{RULES}[keep]\ncall_days = 7\nrecord_days = 20\n");
    let mut server = Server::with_rules("age-no-number", &rules);
    let begins = json!({"call_ids": ["a@pbx"], "parties": [{"kind": "human"}]});
    let call = server.post("switchboard", "/v1/sessions", &begins).expect("begun");
    end(&server, call["session"].as_str().expect("a name"));
    server.advance(8 * DAY);
    server.restart(|_| ());
    server.confirm_time();
    server.stop();
    let database = rusqlite::Connection::open(server.files.place.join("data/consent.sqlite"));
    let sql = "SELECT (SELECT count(*) FROM event WHERE body ->> '$.event' = 'aged'),
        (SELECT count(*) FROM session WHERE calls IS NULL)";
    let counts = database
        .expect("the database")
        .query_row(sql, [], |row| Ok((row.get::<_, u64>(0)?, row.get::<_, u64>(1)?)));
    assert_eq!(counts.expect("two numbers"), (1, 1));
}

/// A yes of John for all calls from this one on, on a line that he confirmed. Returns the call.
fn standing_yes(server: &Server, days: u64) -> String {
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    let body = json!({
        "party": 0, "answers": {"record": true}, "by": "key-press", "at": server.time(),
        "prompt": {"id": "record-en", "version": 3, "language": "en"}, "scope": "all", "days": days,
    });
    server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body).expect("filed");
    call
}

fn end(server: &Server, call: &str) {
    server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})).expect("over");
}

#[test]
fn a_hold_keeps_the_yes_for_all_calls_that_its_call_rests_on() {
    let rules = format!("{RULES}[keep]\ncall_days = 7\nrecord_days = 60\n");
    let mut server = Server::with_rules("hold-standing", &rules);
    server.john_is_known();
    server.confirm_time();
    let first = standing_yes(&server, 1);
    // Somebody looked at that yes, and it was him.
    let dispute = json!({"session": first, "party": 0, "about": first});
    let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let dispute = format!("/v1/disputes/{}", opened["dispute"].as_str().expect("a name"));
    let looked = json!({"by": "A. Clerk", "reason": "it was him", "outcome": "same-person"});
    server.post("staff", &format!("{dispute}/close"), &looked).expect("closed");
    end(&server, &first);

    server.advance(2 * HOUR);
    let start = server.now();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    let yes = server.ask(&call, "record");
    let handle = yes["basis"][0]["record"].as_str().expect("a yes").to_owned();
    end(&server, &call);
    let hold = format!("/v1/sessions/{call}/hold");
    let body = json!({"by": "A. Clerk", "reason": "legal-hold"});
    server.post("staff", &hold, &body).expect("on hold");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    // He takes it back in a later call. That ends what was agreed to in the one on hold.
    server.advance(HOUR);
    let other = server.call(Some(JOHN), JOHNS_NUMBER);
    let stop = json!({"session": other, "party": 0, "purpose": "record"});
    server.post("website", "/v1/withdrawals", &stop).expect("done");
    end(&server, &other);
    let agreed = intervals(&server, &call, start);
    assert!(agreed.len() == 1 && agreed[0].1.is_some_and(|end| end < 2 * HOUR), "{agreed:?}");

    let used = format!("/v1/records/{handle}/decisions");
    let check = |server: &Server| {
        let ask = json!({"purpose": "record", "session": first, "used_by": "x"});
        let gone = server.post("recorder", "/v1/decisions", &ask);
        assert_eq!(gone, Err((404, "unknown-session".to_owned())), "it is on no hold");
        let used = server.get("staff", &used);
        assert_eq!(used["decisions"][0]["decision"], yes["decision"], "{used}");
        assert_eq!(intervals(server, &call, start), agreed);
    };
    server.advance_and_confirm(70 * DAY);
    server.restart(|_| ());
    check(&server);
    let looked = server.get("staff", &dispute);
    assert!(looked["closed"].is_string() && looked["records"][0] == handle.as_str(), "{looked}");
    // Also when the acts are old, and in a copy from before he took it back.
    server.advance_and_confirm(400 * DAY);
    server.restart(|_| ());
    check(&server);
    server.restart(|files| files.restore(&backup));
    server.confirm_time();
    check(&server);

    server.post("staff", &format!("{hold}/end"), &json!({"by": "A. Clerk"})).expect("over");
    server.advance(DAY);
    server.restart(|_| ());
    // His no for all calls has no end, and the yes stays beside it.
    assert!(is_stored(&server, &handle));
    server
        .send("customers", "DELETE", &format!("/v1/people/{JOHN}"), &Value::Null)
        .expect("erased");
    assert!(!is_stored(&server, &handle), "nothing keeps it any more");
}

/// A dispute found that it was not him, and then the call was deleted, with the dispute.
#[test]
fn a_restore_brings_no_yes_of_somebody_else_back_whose_call_was_deleted() {
    let mut server = Server::start("void");
    server.john_is_known();
    let call = standing_yes(&server, 300);
    let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
    end(&server, &call);
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let dispute = json!({"session": call, "party": 0, "about": call});
    let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let close = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
    let looked = json!({"by": "A. Clerk", "reason": "it was Jane", "outcome": "other-person"});
    server.post("staff", &close, &looked).expect("closed");
    let deleted = delete(&server, reference.as_str().expect("a reference"));
    assert_eq!(deleted["own_data"]["state"], "removed");
    for restore in [false, true] {
        server.restart(|files| {
            if restore {
                files.restore(&backup);
            }
        });
        server.advance(2 * HOUR);
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&his, &json!({"party": 0, "link": true}));
        assert_eq!(server.why(&his, "record"), ["no-record"], "{restore}");
    }
}

/// The copy is from while the call was on hold, or its dispute open.
#[test]
fn a_deletion_after_a_hold_and_a_dispute_is_done_in_an_older_copy_too() {
    let mut server = Server::start("ended-hold");
    server.john_is_known();
    let calls: Vec<_> = (0..2)
        .map(|_| {
            server.advance(2 * HOUR);
            finished_call(&server)
        })
        .collect();
    let hold = format!("/v1/sessions/{}/hold", calls[0].0);
    let by = json!({"by": "A. Clerk", "reason": "billing"});
    server.post("staff", &hold, &by).expect("on hold");
    let dispute = json!({"session": calls[1].0, "party": 0, "about": calls[1].0});
    let opened = server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    server.post("staff", &format!("{hold}/end"), &json!({"by": "A. Clerk"})).expect("over");
    let close = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
    let looked = json!({"by": "A. Clerk", "reason": "it was him", "outcome": "same-person"});
    server.post("staff", &close, &looked).expect("closed");
    for (_, reference, _) in &calls {
        assert_eq!(delete(&server, reference)["own_data"]["state"], "removed");
    }
    server.restart(|files| files.restore(&backup));
    for (call, _, handle) in &calls {
        assert_eq!(server.why(call, "record"), ["deleted"]);
        assert!(!is_stored(&server, handle), "nothing keeps it");
    }
}

/// In the copy the call still runs, so its records are there when the dispute comes.
#[test]
fn a_dispute_after_a_deletion_keeps_nothing_of_it_in_an_older_copy() {
    for was_asked_before in [false, true] {
        let mut server = Server::start("dispute-after-deletion");
        server.john_is_known();
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let filed = server.press(&call, 0, &yes()).expect("filed");
        let word = |value: &Value| value.as_str().expect("a word").to_owned();
        let (reference, handle) = (word(&filed["reference"]), word(&filed["records"][0]["handle"]));
        if was_asked_before {
            assert_eq!(delete(&server, &reference)["own_data"]["state"], "later");
        }
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        end(&server, &call);
        assert_eq!(delete(&server, &reference)["own_data"]["state"], "removed");
        // Then he says that nothing in his name was he, and nobody has looked at it yet.
        let other = server.call(Some(JOHN), JOHNS_NUMBER);
        dispute(&server, &json!({"session": other, "party": 0}));
        assert!(!is_stored(&server, &handle));
        server.restart(|files| files.restore(&backup));
        assert_eq!(server.why(&call, "record"), ["deleted"]);
        assert!(!is_stored(&server, &handle), "{was_asked_before}: it was gone");
    }
}

#[test]
fn a_dispute_keeps_no_call_in_an_older_copy_that_was_gone_when_it_was_opened() {
    let rules = format!("{RULES}[keep]\nrecord_days = 20\n");
    let mut server = Server::with_rules("dispute-after-age", &rules);
    server.john_is_known();
    server.confirm_time();
    let says_no = |server: &Server| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &json!({"record": false})).expect("filed");
        end(server, &call);
        call
    };
    let weeks_later = |server: &mut Server| {
        server.advance(21 * DAY);
        server.restart(|_| ());
        server.confirm_time();
    };
    let is_there = |server: &Server, call: &str| {
        let ask = json!({"purpose": "record", "session": call, "used_by": "x"});
        server.post("recorder", "/v1/decisions", &ask).is_ok()
    };
    let (old, held) = (says_no(&server), says_no(&server));
    let path = format!("/v1/sessions/{held}/hold");
    let by = json!({"by": "A. Clerk", "reason": "billing"});
    server.post("staff", &path, &by).expect("on hold");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    weeks_later(&mut server);
    assert!(!is_there(&server, &old) && is_there(&server, &held));
    let later = says_no(&server);
    let opened = dispute(&server, &json!({"session": later, "party": 0}));
    server.post("staff", &format!("{path}/end"), &json!({"by": "A. Clerk"})).expect("over");
    // What was there when he said that it was not he stays until somebody has looked, also if only
    // a hold had kept it until then.
    weeks_later(&mut server);
    assert!(is_there(&server, &later) && is_there(&server, &held));
    close(&server, &opened, "same-person");
    weeks_later(&mut server);
    assert!(!is_there(&server, &later) && !is_there(&server, &held));
    // In the copy the old one is there again, and so is a dispute that nobody has closed.
    let last = says_no(&server);
    dispute(&server, &json!({"session": last, "party": 0}));
    server.restart(|files| files.restore(&backup));
    server.confirm_time();
    for call in [&old, &held] {
        assert!(!is_there(&server, call), "it was gone before the dispute");
    }
}

/// The time of an act says when no copy can need it any more.
#[test]
fn an_act_of_a_clock_that_was_set_back_is_not_too_old() {
    let rules = format!("{RULES}[keep]\ncall_days = 1\nrecord_days = 1\n");
    let mut server = Server::with_rules("clock-acts", &rules);
    let call = |server: &Server| {
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        call
    };
    let (refused, disputed, joined) = (call(&server), call(&server), call(&server));
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    server.advance(-400 * DAY);
    server.press(&refused, 0, &json!({"record": false})).expect("a no counts");
    let dispute = json!({"session": disputed, "party": 0});
    server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let path = format!("/v1/sessions/{joined}/parties");
    server.post("switchboard", &path, &json!({"kind": "human"})).expect("joined");
    server.advance(400 * DAY + HOUR);
    server.restart(|_| ());
    server.restart(|files| files.restore(&backup));
    assert_eq!(server.why(&refused, "record"), ["refused"]);
    assert_eq!(server.why(&disputed, "record"), ["disputed"]);
    assert_eq!(server.why(&joined, "record"), ["no-record"]);
}

/// After a gap nothing is removed until staff say that the clock is right.
#[test]
fn a_clock_that_is_far_too_late_ends_nothing_until_somebody_confirms_it() {
    let rules = format!("{RULES}[keep]\ncall_days = 7\nrecord_days = 20\n");
    let mut server = Server::with_rules("late-clock", &rules);
    let (one, other) = (server.call(None, JANES_NUMBER), server.call(None, JANES_NUMBER));
    let handle = server.press(&one, 0, &yes()).expect("filed")["records"][0]["handle"].clone();
    let handle = handle.as_str().expect("a name").to_owned();
    server.press(&other, 0, &yes()).expect("filed");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let stop = |call: &str| json!({"session": call, "party": 0});
    server.post("website", "/v1/withdrawals", &stop(&one)).expect("done");
    let new = json!({"parties": [{"kind": "machine"}]});
    let day = server.time()[..10].to_owned();
    server.checkpoints = std::time::Duration::from_millis(50);
    server.advance(730 * DAY);
    // A start with other rules or an older copy writes an entry, and the gap stays what it is.
    for start in ["as it was", "other rules", "an older copy"] {
        server.restart(|files| match start {
            "other rules" => {
                let other = rules.replace("version = 1", "version = 2");
                std::fs::write(files.place.join("rules.toml"), other).expect("the rules");
            }
            "an older copy" => files.restore(&backup),
            _ => {}
        });
        std::thread::sleep(std::time::Duration::from_millis(200));
        // A stop counts, and it does not make the clock a good one.
        server.post("website", "/v1/withdrawals", &stop(&other)).expect("done");
        let ask = json!({"purpose": "record", "session": one, "used_by": "x"});
        let answer = server.post("recorder", "/v1/decisions", &ask).expect("an answer");
        assert_eq!(why(&answer), ["not-ready"], "{start}");
        let refused = server.client("switchboard").request("POST", "/v1/sessions", &new);
        let refused = refused.expect_err("no call can begin").to_string();
        let late = format!("far later than the last entry, which is of {day}");
        assert!(refused.contains(&late), "{refused}");
    }
    server.advance(-730 * DAY);
    server.restart(|_| ());
    for restore in [false, true] {
        if restore {
            server.restart(|files| files.restore(&backup));
        }
        assert!(is_stored(&server, &handle));
        assert_eq!(server.why(&one, "record"), ["withdrawn"], "{restore}");
        assert_eq!(server.why(&other, "record"), ["withdrawn"], "{restore}");
    }

    // It was off for 8 days: one word of the staff, and it goes on.
    let late = server.call(None, JANES_NUMBER);
    server.press(&late, 0, &yes()).expect("filed");
    server.advance(8 * DAY);
    assert_eq!(server.why(&late, "record"), ["not-ready"]);
    server.confirm_time();
    assert!(server.is_yes(&late, "record"));
    // Without an end for what is stored nobody is asked.
    let server = Server::start("late-clock-no-end");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    server.advance(8 * DAY);
    assert!(server.is_yes(&call, "record"));
}

#[test]
fn a_receipt_is_found_with_each_reference_of_its_line() {
    let server = Server::start("references");
    let call = server.call(None, JANES_NUMBER);
    let reference = |answers: &Value| {
        let answer = server.press(&call, 0, answers).expect("filed");
        answer["reference"].as_str().expect("a reference").to_owned()
    };
    let (first, second) = (reference(&yes()), reference(&yes()));
    assert_ne!(first, second);
    end(&server, &call);
    delete(&server, &second);
    let found = receipts(&server, "reference", &second);
    assert_eq!(found.len(), 2);
    assert_eq!(receipts(&server, "reference", &first), found);
}

fn signed_records(server: &Server) -> usize {
    let journal = server.get("staff", "/v1/journal");
    let entries = journal["entries"].as_array().expect("a list").iter();
    entries.filter(|entry| entry["signed"].is_string()).count()
}

#[test]
fn a_changed_database_gives_no_yes_and_verify_names_the_entry() {
    let mut server = Server::start("changed");
    let (one, other) = (server.call(None, JANES_NUMBER), server.call(None, JANES_NUMBER));
    server.press(&one, 0, &yes()).expect("filed");
    assert!(!server.is_yes(&other, "record"));
    // Somebody with the database gives the yes of one call to another one.
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        database.execute("UPDATE record SET session = ?1", [&other]).expect("changed");
    });
    let ask = json!({"purpose": "record", "session": other, "used_by": "x"});
    let answer = server.post("recorder", "/v1/decisions", &ask);
    assert_eq!(answer, Err((500, "storage-failed".to_owned())));

    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE event SET body = replace(body, 'record', 'share') WHERE seq = 4";
        database.execute(sql, []).expect("changed");
    });
    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    let error = verify(&data, Some(&stop_log), None).expect_err("it was changed").to_string();
    assert!(error.contains("entry 4"), "{error}");
}

#[test]
fn the_yes_of_a_line_lasts_90_days_and_a_year_at_most() {
    let server = Server::start("days");
    let press = |call: &str, days: Option<u64>| {
        let mut body = json!({
            "party": 0, "answers": yes(), "by": "key-press", "at": server.time(),
            "prompt": {"id": "x", "version": 1, "language": "en"},
        });
        if let Some(days) = days {
            body["days"] = days.into();
        }
        server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body)
    };
    let (usual, longest) = (server.call(None, JANES_NUMBER), server.call(None, JANES_NUMBER));
    press(&usual, None).expect("filed");
    assert_eq!(press(&longest, Some(366)), Err((400, "bad-days".to_owned())));
    press(&longest, Some(365)).expect("filed");
    server.advance(90 * DAY - MINUTE);
    assert!(server.is_yes(&usual, "record"));
    server.advance(2 * MINUTE);
    assert_eq!(server.why(&usual, "record"), ["expired"]);
    server.advance(275 * DAY - 10 * MINUTE);
    assert!(server.is_yes(&longest, "record"));
    server.advance(20 * MINUTE);
    assert_eq!(server.why(&longest, "record"), ["expired"]);
}

#[test]
fn there_is_no_setting_for_a_yes_in_doubt() {
    let files = common::Files::new("doubt", RULES);
    for setting in ["fail_open = true", "default = 'yes'", "allow_unknown = true"] {
        for place in ["", "[purpose.other]\nabout = 'participant'\n"] {
            let rules = format!("version = 2\n{place}{setting}\n");
            std::fs::write(files.place.join("rules.toml"), &rules).expect("the rules");
            let error = Service::open(&files.places(), None, Clock::default(), None);
            let name = setting.split(' ').next().expect("a name");
            let error = error.expect_err(&rules).to_string();
            assert!(error.contains(name), "{rules}\n{error}");
        }
    }
}

#[test]
fn a_stated_child_and_an_unknown_party_are_a_no() {
    let server = Server::start("child");
    let call = server.call_of(&json!([{"kind": "human"}, {"kind": "unknown"}]));
    server.press(&call, 0, &yes()).expect("filed");
    assert_eq!(server.why(&call, "record"), ["parties-not-known"]);
    let known = json!({"kind": "machine"});
    let path = format!("/v1/sessions/{call}/parties");
    server.post("switchboard", &format!("{path}/1"), &known).expect("known");
    assert!(server.is_yes(&call, "record"));
    let press = server.press(&call, 1, &yes());
    assert_eq!(press, Err((409, "not-a-person".to_owned())));
    server.post("switchboard", &format!("{path}/0"), &json!({"child": true})).expect("known");
    assert_eq!(server.why(&call, "record"), ["stated-child"]);
}

#[test]
fn changed_rules_need_a_higher_version() {
    let mut server = Server::start("rules");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    server.stop();
    let path = server.files.place.join("rules.toml");
    let changed = RULES.replace("about = 'participant'", "about = 'participant'\nlevel = 2");
    std::fs::write(&path, &changed).expect("the rules");
    let error = Service::open(&server.files.places(), None, Clock::default(), None);
    assert!(error.expect_err("refused").to_string().contains("version"));
    let changed = changed.replace("version = 1", "version = 2");
    server.restart(|_| std::fs::write(&path, &changed).expect("the rules"));
    let answer = server.ask(&call, "record");
    assert_eq!((why(&answer), &answer["rules"]), (vec!["level-too-low".to_owned()], &json!(2)));
}

/// Somebody on a line answers for all of their calls.
fn answer_for_all(server: &Server, call: &str, answers: &Value) -> Result<Value, (u16, String)> {
    server.wait_before(answers);
    let body = json!({
        "party": 0, "answers": answers, "by": "key-press", "at": server.time(),
        "prompt": {"id": "record-en", "version": 3, "language": "en"}, "scope": "all",
    });
    server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body)
}

#[test]
fn a_yes_of_a_person_counts_for_one_line_only() {
    let mut server = Server::start("one-line");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &share());
    let allowed = |server: &Server| server.ask_for(&call, "share", Some("acme"));
    assert_eq!(allowed(&server)["allow"], true);
    // Somebody else joins and says that he is John. The line on which John was asked keeps his yes.
    let joins = json!({"kind": "human", "taken_for": JOHN});
    let path = format!("/v1/sessions/{call}/parties");
    server.post("switchboard", &path, &joins).expect("joined");
    let answer = allowed(&server);
    assert_eq!(why(&answer), ["not-linked"]);
    assert_eq!(answer["reasons"][0]["party"], 2);
    // It was John, and he says so for that line.
    server.john_confirms(&call, &json!({"party": 2, "link": true}));
    assert_eq!(allowed(&server)["allow"], true);
    // Somebody with the database gives his yes to another line.
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let changed = database.execute("UPDATE record SET line = 2 WHERE line = 0", []);
        assert_eq!(changed, Ok(1));
    });
    let ask = json!({"purpose": "share", "session": call, "recipient": "acme", "used_by": "x"});
    let answer = server.post("recorder", "/v1/decisions", &ask);
    assert_eq!(answer, Err((500, "storage-failed".to_owned())));
}

/// Somebody else is in the call from now on.
fn join(server: &Server, call: &str, taken_for: Option<&str>) {
    let body = json!({"kind": "human", "taken_for": taken_for});
    server.post("switchboard", &format!("/v1/sessions/{call}/parties"), &body).expect("joined");
}

/// Somebody leaves the call, and it goes on.
fn leave(server: &Server, call: &str, place: usize) -> Result<Value, (u16, String)> {
    let path = format!("/v1/sessions/{call}/parties/{place}/left");
    server.post("switchboard", &path, &json!({}))
}

#[test]
fn what_is_recorded_after_somebody_left_needs_no_yes_of_theirs() {
    let rules = format!("{RULES}[purpose.transcribe]\nabout = 'participant'\n");
    let mut server = Server::with_rules("left", &rules);
    let start = server.now();
    let call = server.call(None, JANES_NUMBER);
    let both = json!({"record": true, "transcribe": true});
    server.press(&call, 0, &both).expect("filed");
    server.advance(100 * SECOND);
    join(&server, &call, None);
    assert_eq!(server.why(&call, "record"), ["no-record"]);
    server.advance(100 * SECOND);
    leave(&server, &call, 2).expect("known");
    for _ in 0..2 {
        assert!(server.is_yes(&call, "record"));
        // They can be heard in what is there already.
        assert_eq!(server.why(&call, "transcribe"), ["no-record"]);
        server.restart(|_| ());
    }
    server.advance(100 * SECOND);
    // Said once more, it changes nothing.
    leave(&server, &call, 2).expect("known");
    let found = intervals(&server, &call, start);
    let [(_, Some(ended)), (again, None)] = found[..] else { panic!("{found:?}") };
    let seconds = (ended / SECOND, again / SECOND);
    assert!((100..150).contains(&seconds.0) && (200..250).contains(&seconds.1), "{found:?}");

    // Whoever has left can agree to nothing, and can still say no.
    assert_eq!(server.press(&call, 2, &both), Err((409, "left".to_owned())));
    assert!(server.is_yes(&call, "record"));
    server.press(&call, 2, &json!({"record": false})).expect("filed");
    assert_eq!(server.why(&call, "record"), ["refused"]);
    assert_eq!(leave(&server, &call, 3), Err((404, "unknown-party".to_owned())));
}

/// The server was away, and what was said comes 30 seconds late.
#[test]
fn an_interval_ends_when_a_no_was_said_and_not_when_it_came() {
    let mut server = Server::start("late-no");
    for how in ["late", "after-a-stop", "before-the-yes", "no-time", "to-come"] {
        let call = server.call(None, JANES_NUMBER);
        let early = server.now();
        server.advance(MINUTE);
        server.press(&call, 0, &yes()).expect("filed");
        server.advance(MINUTE);
        let said = if how == "before-the-yes" { early } else { server.now() };
        server.restart(|_| ());
        server.advance(30 * SECOND);
        let filed = server.now();
        if how == "after-a-stop" {
            let line = json!({"session": call, "party": 0});
            server.post("website", "/v1/withdrawals", &line).expect("done");
        }
        let mut no = json!({"party": 0, "answers": {"record": false}, "by": "key-press"});
        match how {
            "no-time" => {}
            "to-come" => no["at"] = common::text(filed + 60_000).into(),
            _ => no["at"] = common::text(said).into(),
        }
        server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &no).expect("filed");
        for _ in 0..2 {
            let found = intervals(&server, &call, 0);
            let until = found.first().and_then(|one| one.1).map(i64::cast_unsigned);
            match how {
                "before-the-yes" => assert_eq!(found, [], "{how}"),
                "no-time" | "to-come" => assert!(until >= Some(filed), "{how} {found:?}"),
                _ => assert_eq!((found.len(), until), (1, Some(said)), "{how} {found:?}"),
            }
            server.restart(|_| ());
        }
    }
}

/// With one yes that is enough, nobody else has agreed when that one is gone.
#[test]
fn a_leaving_that_is_told_late_makes_no_interval_longer() {
    for parties in ["one", "all"] {
        let of = format!("about = 'participant'\nparties = '{parties}'");
        let rules = RULES.replace("about = 'participant'", &of);
        let mut server = Server::plain(&format!("late-left-{parties}"), &rules);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        server.advance(MINUTE);
        let joined = server.now();
        join(&server, &call, None);
        server.advance(MINUTE);
        let said = server.now();
        server.advance(30 * SECOND);
        let filed = server.now();
        // The one who agreed, or the one who did not.
        let place = if parties == "one" { 0 } else { 2 };
        let path = format!("/v1/sessions/{call}/parties/{place}/left");
        server.post("switchboard", &path, &json!({"at": common::text(said)})).expect("left");
        for _ in 0..2 {
            let found = intervals(&server, &call, 0);
            if parties == "one" {
                assert!(matches!(found[..], [(_, Some(until))] if until.cast_unsigned() == said));
            } else {
                let [(_, Some(until)), (again, None)] = found[..] else { panic!("{found:?}") };
                assert!((joined..said).contains(&until.cast_unsigned()), "{found:?}");
                assert!(again.cast_unsigned() >= filed, "{found:?}");
            }
            server.restart(|_| ());
        }
        // They have left also if the time cannot be read.
        join(&server, &call, None);
        let path = format!("/v1/sessions/{call}/parties/3/left");
        assert_eq!(server.post_text("switchboard", &path, "{").0, 400);
        let answer = server.post("switchboard", &path, &json!({"at": "x"}));
        assert_eq!(answer, Err((400, "bad-request".to_owned())));
        assert_eq!(leave(&server, &call, 3).expect("left")["already"], true);
    }
}

#[test]
fn a_no_of_somebody_who_left_ends_only_with_their_own_yes_on_another_line() {
    let mut server = Server::start("left-no");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&call, 0, &json!({"record": false})).expect("filed");
    leave(&server, &call, 0).expect("known");
    join(&server, &call, Some(JOHN));
    server.press(&call, 2, &yes()).expect("filed");
    // Nobody knows yet that it is the same person on both lines.
    assert_eq!(server.why(&call, "record"), ["refused"]);
    server.john_confirms(&call, &json!({"party": 2, "link": true}));
    assert_eq!(server.why(&call, "record"), ["refused"]);
    // On the line that he left he can only say that it was he.
    assert_eq!(server.confirm(&call, &share()), Err((409, "left".to_owned())));
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    assert!(server.is_yes(&call, "record"));
    server.restart(|_| ());
    assert!(server.is_yes(&call, "record"));
}

#[test]
fn a_restore_does_not_forget_who_left() {
    let rules = RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'");
    let mut server = Server::with_rules("left-restore", &rules);
    let call = server.call(None, JANES_NUMBER);
    join(&server, &call, None);
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
    let mut backup = None;
    server.restart(|files| backup = Some(files.back_up()));
    // The one whose yes was enough is not there any more.
    leave(&server, &call, 0).expect("known");
    assert_eq!(server.why(&call, "record"), ["no-record"]);
    server.restart(|files| files.restore(&backup.expect("a backup")));
    assert_eq!(server.why(&call, "record"), ["no-record"]);
}

#[test]
fn a_dispute_about_a_line_leaves_what_was_asked_on_another_one() {
    let person = "[purpose.train]\nabout = 'person'";
    let weak = format!("{person}\nparties = 'one'\nlevel = 0\nallow_weak = true");
    let server = Server::with_rules("other-line", &RULES.replace(person, &weak));
    let staff = json!({"contacts": [], "staff": true});
    server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("a person");
    let login = json!({"kind": "human", "taken_for": "clerk", "staff_login": true});
    let call = server.call_of(&json!([login, {"kind": "human", "taken_for": "clerk"}]));
    server.press(&call, 0, &json!({"train": true})).expect("filed");
    assert!(server.is_yes(&call, "train"));
    let opened = dispute(&server, &json!({"session": call, "party": 1}));
    assert_eq!(server.get("staff", &opened)["records"], json!([]));
    assert_eq!(server.why(&call, "train"), ["disputed"]);
    close(&server, &opened, "other-person");
    assert!(server.is_yes(&call, "train"));

    // Nor does it give the other line a no again that a later yes has ended there.
    server.john_is_known();
    let earlier = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&earlier, &json!({"party": 0, "link": true}));
    server.advance(2 * HOUR);
    let his = json!({"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER});
    let call = server.call_of(&json!([his, human(None)]));
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    let opened = dispute(&server, &json!({"session": call, "party": 1}));
    let named = format!("/v1/sessions/{call}/parties/1");
    server.post("switchboard", &named, &json!({"taken_for": JOHN})).expect("known");
    // With the reference of the second line it is taken back for him in this call.
    let reference = server.press(&call, 1, &yes()).expect("filed")["reference"].clone();
    let body = json!({"reference": reference, "call_date": &server.time()[..10]});
    server.post("website", "/v1/withdrawals", &body).expect("done");
    answer_for_all(&server, &earlier, &yes()).expect("filed");
    close(&server, &opened, "other-person");
    assert_eq!(server.why(&call, "record"), ["withdrawn"], "the line itself said no");
    server.press(&call, 1, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
}

#[test]
fn a_no_for_all_calls_is_filed_without_a_link_and_ends_a_standing_yes() {
    let server = Server::start("no-for-all");
    server.john_is_known();
    let first = standing_yes(&server, 300);
    assert!(server.is_yes(&first, "record"));
    // Nothing shows that this is John. His no counts all the same, as his withdrawal does.
    let call = server.call(Some(JOHN), JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
    let answer = answer_for_all(&server, &call, &json!({"record": false})).expect("filed");
    assert_eq!(answer["reached"], "person");
    for call in [&call, &first] {
        assert_eq!(server.why(call, "record"), ["refused"]);
    }
    // It was not John, as a member of staff finds. Whoever it was said no all the same.
    let body = json!({"session": call, "party": 0, "about": call});
    let opened = server.post("website", "/v1/disputes", &body).expect("a dispute");
    let close = json!({
        "by": "A. Clerk", "reason": "John was abroad", "outcome": "other-person", "calls": [call],
    });
    let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
    server.post("staff", &path, &close).expect("closed");
    assert_eq!(server.why(&call, "record"), ["refused"]);
}

#[test]
fn a_no_for_all_calls_on_a_line_that_is_surely_theirs_is_not_for_this_call_alone() {
    let server = Server::start("no-for-all-linked");
    server.john_is_known();
    let second = standing_yes(&server, 300);
    let linked = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&linked, &json!({"party": 0, "link": true}));
    assert!(server.is_yes(&second, "record") && server.is_yes(&linked, "record"));
    answer_for_all(&server, &linked, &json!({"record": false})).expect("filed");
    assert!(!server.is_yes(&second, "record") && !server.is_yes(&linked, "record"));
}

#[test]
fn a_no_counts_beside_a_yes_that_is_refused() {
    let server = Server::start("no-beside-yes");
    let staff = json!({"contacts": [], "staff": true});
    server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("a person");
    for (answers, code) in [
        (json!({"record": false, "share": true}), "not-linked"),
        (json!({"record": false, "sing": true}), "not-linked"),
        (json!({"record": false, "sing": false}), "purpose-not-configured"),
        (json!({"record": false, "Not a name": false}), "bad-purpose"),
    ] {
        // Nobody is known on the first line. The other one says the name of a member of staff.
        for name in [None, Some("clerk")] {
            let call = server.call(name, JANES_NUMBER);
            server.press(&call, 0, &yes()).expect("filed");
            assert!(server.is_yes(&call, "record"));
            let refused = answer_for_all(&server, &call, &answers).expect_err("refused");
            assert_eq!(refused.1, code, "{answers}");
            assert_eq!(server.why(&call, "record"), ["refused"], "{answers}");
        }
    }
    // A name that was only said stops nothing of a member of staff.
    let other = server.call(Some("clerk"), JANES_NUMBER);
    server.press(&other, 0, &yes()).expect("filed");
    let call = server.call(Some("clerk"), JANES_NUMBER);
    let answer = answer_for_all(&server, &call, &json!({"record": false})).expect("filed");
    assert_eq!(answer["reached"], "conversation");
    assert!(server.is_yes(&other, "record"));
}

#[test]
fn a_second_withdrawal_of_the_same_thing_adds_no_entry() {
    let server = Server::start("again");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
    let by_reference = json!({"reference": reference, "call_date": &server.time()[..10]});
    let by_line = json!({"session": call, "party": 0});
    let withdraw = |body: &Value| {
        let answer = server.post("website", "/v1/withdrawals", body).expect("done");
        assert_eq!((&answer["done"], &answer["second_copy"]), (&json!(true), &json!(true)));
        assert!(!server.is_yes(&call, "record"));
        (acts(&server), signed_records(&server))
    };
    for body in [&by_reference, &by_line] {
        let once = withdraw(body);
        for _ in 0..5 {
            assert_eq!(withdraw(body), once, "{body}");
        }
    }
    // For one use, and for one recipient, all of it was said already.
    let before = withdraw(&by_line);
    let mut one = by_line.clone();
    (one["purpose"], one["recipient"]) = (json!("share"), json!("acme"));
    assert_eq!(withdraw(&one), before);
    // What somebody else agrees to for all of their calls is not his.
    let staff = json!({"contacts": [], "staff": true});
    server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("a person");
    let clerk = json!({"kind": "human", "taken_for": "clerk", "staff_login": true});
    answer_for_all(&server, &server.call_of(&json!([clerk])), &yes()).expect("filed");
    let before = (acts(&server), signed_records(&server));
    for body in [&by_reference, &by_line] {
        assert_eq!(withdraw(body), before, "{body}");
    }
    // After a yes it is a new one, whatever the yes is for.
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
    assert_ne!(withdraw(&by_reference), before);
    server.john_confirms(&call, &share());
    let shared = || server.ask_for(&call, "share", Some("acme"))["allow"].clone();
    assert_eq!(shared(), true);
    withdraw(&one);
    assert_eq!(shared(), false);
}

#[test]
fn a_withdrawal_for_all_calls_ends_a_yes_that_a_line_gave_since_the_last_one() {
    let server = Server::start("again-elsewhere");
    server.john_is_known();
    let withdraw = |call: &str| {
        let body = json!({"session": call, "party": 0});
        let answer = server.post("website", "/v1/withdrawals", &body).expect("done");
        assert_eq!(answer["reached"], "person");
        acts(&server)
    };
    withdraw(&server.call(Some(JOHN), JANES_NUMBER));
    // In a later call the line agrees for itself. In another one there is no yes at all.
    let agreed = server.call(Some(JOHN), JANES_NUMBER);
    server.press(&agreed, 0, &yes()).expect("filed");
    assert!(server.is_yes(&agreed, "record"));
    let other = server.call(Some(JOHN), JANES_NUMBER);
    let once = withdraw(&other);
    assert_eq!(server.why(&agreed, "record"), ["withdrawn"]);
    assert_eq!(withdraw(&other), once);
    // The same if it is said only later that the line is his.
    let named = server.call(None, JANES_NUMBER);
    server.press(&named, 0, &yes()).expect("filed");
    let path = format!("/v1/sessions/{named}/parties/0");
    server.post("switchboard", &path, &json!({"taken_for": JOHN})).expect("known");
    assert!(server.is_yes(&named, "record"));
    let once = withdraw(&other);
    assert_eq!(server.why(&named, "record"), ["withdrawn"]);
    assert_eq!(withdraw(&other), once);
}

#[test]
fn what_was_said_once_is_not_filed_again() {
    let server = Server::start("said-once");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let dispute = json!({"session": call, "party": 0});
    let open = || server.post("website", "/v1/disputes", &dispute).expect("a dispute");
    let first = open();
    let before = acts(&server);
    assert_eq!(open()["dispute"], first["dispute"]);
    assert_eq!(acts(&server), before);
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    let before = acts(&server);
    assert_eq!(server.reply(JOHNS_NUMBER, "STOP"), "stopped");
    assert_eq!(acts(&server), before);
}

#[test]
fn a_yes_after_a_dispute_without_records_does_not_count() {
    let mut server = Server::start("early-dispute");
    server.john_is_known();
    // Nobody is known on the one line, and the other one is taken for John.
    let lines = [server.call(None, JANES_NUMBER), server.call(Some(JOHN), JOHNS_NUMBER)];
    let disputes = lines.clone().map(|call| {
        let body = json!({"session": call, "party": 0});
        let opened = server.post("website", "/v1/disputes", &body).expect("a dispute");
        opened["dispute"].as_str().expect("a name").to_owned()
    });
    for call in &lines {
        server.press(call, 0, &yes()).expect("filed");
        assert_eq!(server.why(call, "record"), ["disputed"]);
    }
    server.john_confirms(&lines[1], &share());
    assert_eq!(why(&server.ask_for(&lines[1], "share", Some("acme"))), ["disputed"]);
    // John is disputed in his later calls too, and other people are not.
    let later = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&later, 0, &yes()).expect("filed");
    assert_eq!(server.why(&later, "record"), ["disputed"]);
    let other = server.call(None, JANES_NUMBER);
    server.press(&other, 0, &yes()).expect("filed");
    assert!(server.is_yes(&other, "record"));
    // Somebody agreed, and only then it is said that this is John.
    let named = server.call(None, JANES_NUMBER);
    server.press(&named, 0, &yes()).expect("filed");
    assert!(server.is_yes(&named, "record"));
    let path = format!("/v1/sessions/{named}/parties/0");
    server.post("switchboard", &path, &json!({"taken_for": JOHN})).expect("known");
    assert_eq!(server.why(&named, "record"), ["disputed"]);
    server.restart(|_| ());
    // Whoever looks at it sees what came later, and it counts when they have closed it.
    for (call, dispute) in lines.iter().zip(&disputes) {
        let found = server.get("staff", &format!("/v1/disputes/{dispute}"));
        assert!(!found["records"].as_array().expect("a list").is_empty(), "{found}");
        let close = json!({"by": "A. Clerk", "reason": "it was", "outcome": "same-person"});
        server.post("staff", &format!("/v1/disputes/{dispute}/close"), &close).expect("closed");
        assert!(server.is_yes(call, "record"));
    }
    assert!(server.is_yes(&later, "record"));
}

/// The names of the reasons, or none for a yes.
fn why_not(server: &Server, call: &str, purpose: &str) -> Vec<String> {
    let answer = server.ask(call, purpose);
    if answer["allow"] == true { Vec::new() } else { why(&answer) }
}

/// Opens a dispute, and returns its path.
fn dispute(server: &Server, body: &Value) -> String {
    let opened = server.post("website", "/v1/disputes", body).expect("a dispute");
    format!("/v1/disputes/{}", opened["dispute"].as_str().expect("a name"))
}

fn close(server: &Server, dispute: &str, outcome: &str) {
    let body = json!({"by": "A. Clerk", "reason": "asked", "outcome": outcome});
    server.post("staff", &format!("{dispute}/close"), &body).expect("closed");
}

fn agreed_state(server: &Server, call: &str) -> Value {
    let path = format!("/v1/sessions/{call}/agreed");
    server.post("recorder", &path, &json!({"purpose": "record"})).expect("an answer")["state"]
        .take()
}

#[test]
fn where_one_is_enough_a_dispute_without_a_record_is_still_a_no() {
    let rules = RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'");
    let mut server = Server::with_rules("one-disputes", &rules);
    server.john_is_known();
    let human = |name: Option<&str>| json!({"kind": "human", "taken_for": name});
    for (name, about) in [(None, false), (Some(JOHN), false), (Some(JOHN), true)] {
        // The second line did not answer, and the yes of the first one is enough.
        let call = server.call_of(&json!([human(None), human(name)]));
        server.press(&call, 0, &yes()).expect("filed");
        assert!(server.is_yes(&call, "record"));
        assert_eq!(agreed_state(&server, &call), "ok");
        let about = about.then_some(&call);
        let opened = dispute(&server, &json!({"session": call, "party": 1, "about": about}));
        server.restart(|_| ());
        assert_eq!(server.why(&call, "record"), ["disputed"], "{name:?} {about:?}");
        assert_eq!(agreed_state(&server, &call), "disputed");
        close(&server, &opened, "same-person");
        assert!(server.is_yes(&call, "record"));
        assert_eq!(agreed_state(&server, &call), "ok");
    }
}

#[test]
fn a_dispute_about_a_call_reaches_each_line_of_the_person() {
    let server = Server::start("two-lines-disputed");
    server.john_is_known();
    let john = json!({"kind": "human", "taken_for": JOHN});
    let call = server.call_of(&json!([john, john]));
    for line in 0..2 {
        server.press(&call, line, &yes()).expect("filed");
    }
    assert!(server.is_yes(&call, "record"));
    let opened = dispute(&server, &json!({"session": call, "party": 0, "about": call}));
    let answer = server.ask(&call, "record");
    let reasons = answer["reasons"].as_array().expect("reasons").iter();
    let reasons: Vec<_> = reasons.map(|one| (&one["code"], &one["party"])).collect();
    let disputed = json!("disputed");
    assert_eq!(reasons, [(&disputed, &json!(0)), (&disputed, &json!(1))]);
    // Whoever looks at it sees what both lines said.
    assert_eq!(server.get("staff", &opened)["records"].as_array().expect("a list").len(), 2);
}

#[test]
fn what_was_filed_for_somebody_on_a_disputed_line_counts_again_only_if_it_was_them() {
    let server = Server::start("disputed-staff");
    let staff = json!({"contacts": [], "staff": true});
    server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("a person");
    for (outcome, why) in [("same-person", &[][..]), ("other-person", &["no-person"][..])] {
        let person = json!({"kind": "human", "taken_for": "clerk", "staff_login": true});
        let call = server.call_of(&json!([person]));
        server.press(&call, 0, &json!({"train": true})).expect("filed");
        let before = why_not(&server, &call, "train");
        assert!(before.is_empty() || before == ["level-too-low"], "{before:?}");
        // A claim of a name alone reaches nobody of the staff, so this is about the line.
        let claimed = server.call(Some("clerk"), JANES_NUMBER);
        server.press(&claimed, 0, &json!({"train": true})).expect("filed");
        let opened = dispute(&server, &json!({"session": claimed, "party": 0}));
        let found = server.get("staff", &opened);
        assert_eq!(found["records"].as_array().expect("a list").len(), 1, "{found}");
        assert_eq!(why_not(&server, &claimed, "train"), ["disputed"]);
        close(&server, &opened, outcome);
        let after = why_not(&server, &claimed, "train");
        assert!(after == why || (why.is_empty() && after == ["level-too-low"]), "{after:?}");
        assert_eq!(why_not(&server, &call, "train"), before, "the other call is not concerned");
    }
}

/// What each of these tests needs: in a call one yes is enough, and a use that needs the person
/// takes the name for it.
fn where_one_is_enough(name: &str) -> Server {
    let rules =
        RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'").replace(
            "[purpose.train]\nabout = 'person'",
            "[purpose.train]\nabout = 'person'\nparties = 'one'\nlevel = 0\nallow_weak = true",
        );
    let server = Server::with_rules(name, &rules);
    server.john_is_known();
    server
}

fn human(name: Option<&str>) -> Value {
    json!({"kind": "human", "taken_for": name})
}

/// Whoever is on this line takes everything back.
fn stop(server: &Server, call: &str, party: usize) {
    let body = json!({"session": call, "party": party});
    server.post("website", "/v1/withdrawals", &body).expect("done");
}

fn erase(server: &Server, person: &str) {
    let path = format!("/v1/people/{person}");
    server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
}

/// It is said later who is on the first line.
fn take_for(server: &Server, call: &str, person: &str) {
    let path = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &path, &json!({"taken_for": person})).expect("known");
}

/// The no came with the name, and the name goes.
#[test]
fn where_one_is_enough_an_erasure_and_a_closed_dispute_keep_the_no_of_a_line() {
    let mut server = where_one_is_enough("one-noes");
    server.put("per_jane", &json!([]));
    let start = server.now();
    let call = server.call_of(&json!([human(None), human(Some(JOHN))]));
    server.press(&call, 0, &yes()).expect("filed");
    assert!(server.is_yes(&call, "record"));
    // He says no in another call, and in a later one he agrees again.
    server.advance(HOUR);
    stop(&server, &server.call(Some(JOHN), JANES_NUMBER), 0);
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    server.advance(HOUR);
    let later = server.call_of(&json!([human(None), human(Some(JOHN))]));
    server.press(&later, 1, &yes()).expect("filed");
    let agreed = intervals(&server, &call, start);
    assert!(agreed.len() == 1 && agreed[0].1.is_some_and(|end| end < 2 * HOUR), "{agreed:?}");
    server.advance(HOUR);
    erase(&server, JOHN);
    for _ in 0..2 {
        assert_eq!(server.why(&call, "record"), ["withdrawn"]);
        assert_eq!(intervals(&server, &call, start), agreed);
        assert!(server.is_yes(&later, "record"), "that yes is of after it");
        server.restart(|_| ());
    }

    // Somebody uses his name, and says no to what only he could agree to.
    server.john_is_known();
    let call = server.call_of(&json!([human(Some("per_jane")), human(Some(JOHN))]));
    server.press(&call, 0, &json!({"train": true})).expect("filed");
    assert!(server.is_yes(&call, "train"));
    server.press(&call, 1, &json!({"train": false})).expect("filed");
    let opened = dispute(&server, &json!({"session": call, "party": 1, "about": call}));
    assert_eq!(server.why(&call, "train"), ["disputed"]);
    close(&server, &opened, "other-person");
    assert_eq!(server.why(&call, "train"), ["refused"]);
}

/// Whoever it was, it was not John. What he took back in another call does not concern this line
/// any more, and what was said on it still does.
#[test]
fn a_closed_dispute_leaves_a_line_what_was_said_on_it_and_nothing_else() {
    let mut server = where_one_is_enough("name-gone");
    let calls = [false, true].map(|says_no| {
        let call = server.call_of(&json!([human(None), human(Some(JOHN))]));
        server.press(&call, 0, &yes()).expect("filed");
        if says_no {
            stop(&server, &call, 1);
        } else {
            assert!(server.is_yes(&call, "record"));
        }
        call
    });
    stop(&server, &server.call(Some(JOHN), JOHNS_NUMBER), 0);
    for call in &calls {
        assert_eq!(server.why(call, "record"), ["withdrawn"]);
        let opened = dispute(&server, &json!({"session": call, "party": 1, "about": call}));
        close(&server, &opened, "other-person");
    }
    for _ in 0..2 {
        assert!(server.is_yes(&calls[0], "record"));
        assert_eq!(server.why(&calls[1], "record"), ["withdrawn"]);
        server.restart(|_| ());
    }
}

/// Whoever is taken for somebody else gets the name after the backup: with a join, or because
/// nobody had this person on file before.
#[test]
fn a_restore_keeps_who_a_line_was_taken_for() {
    for (name, joins, disputes) in [
        ("joined-no", true, false),
        ("joined-dispute", true, true),
        ("new-no", false, false),
        ("new-dispute", false, true),
    ] {
        let mut server = where_one_is_enough(name);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        let person = if joins {
            let path = format!("/v1/sessions/{call}/parties");
            server.post("switchboard", &path, &human(Some(JOHN))).expect("joined");
            JOHN
        } else {
            server.put("per_new", &json!([]));
            take_for(&server, &call, "per_new");
            "per_new"
        };
        assert!(server.is_yes(&call, "record"), "{name}");
        let other = server.call(Some(person), JANES_NUMBER);
        let expected = if disputes {
            dispute(&server, &json!({"session": other, "party": 0}));
            "disputed"
        } else {
            stop(&server, &other, 0);
            "withdrawn"
        };
        assert_eq!(server.why(&call, "record"), [expected], "{name}");
        server.restart(|files| files.restore(&backup));
        assert_eq!(server.why(&call, "record"), [expected], "{name}: after the restore");
    }
}

/// The copy has the call, and nothing of this person. Their no is in the stop log alone.
#[test]
fn a_name_that_a_closed_server_hears_counts_after_the_release() {
    for (name, joins, disputes, is_erased) in [
        ("late-joined-no", true, false, false),
        ("late-joined-dispute", true, true, false),
        ("late-new-no", false, false, false),
        ("late-new-dispute", false, true, false),
        ("late-erased-and-on-file-anew", false, false, true),
    ] {
        let mut server = where_one_is_enough(name);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        server.put("per_new", &json!([]));
        if is_erased {
            erase(&server, "per_new");
            server.put("per_new", &json!([]));
        }
        let other = server.call(Some("per_new"), JANES_NUMBER);
        let expected = if disputes {
            dispute(&server, &json!({"session": other, "party": 0}));
            "disputed"
        } else {
            stop(&server, &other, 0);
            "withdrawn"
        };
        assert!(server.is_yes(&call, "record"), "{name}: nobody knows who is there");
        let good = close_with(&mut server, &backup);
        let line = format!("/v1/sessions/{call}/parties{}", if joins { "" } else { "/0" });
        let body = if joins { human(Some("per_new")) } else { json!({"taken_for": "per_new"}) };
        let answer = server.post("switchboard", &line, &body);
        assert_eq!(answer, Err((404, "unknown-person".to_owned())), "{name}");
        assert_eq!(release_with(&server, &good), Value::Null, "{name}: no two stories");
        assert_eq!(server.why(&call, "record"), [expected], "{name}");
        server.restart(|files| files.restore(&backup));
        assert_eq!(server.why(&call, "record"), [expected], "{name}: the copy");
    }
}

/// Neither the closed server nor the stop log knows who that is. What the line said stays, and the name
/// comes when they are on file, unless the line has another one.
#[test]
fn a_name_of_nobody_waits_until_they_are_on_file() {
    for (name, says, has_other) in [
        ("nobody", "", false),
        ("nobody-no", "/v1/withdrawals", false),
        ("nobody-dispute", "/v1/disputes", false),
        ("nobody-other", "", true),
        ("nobody-erased", "", false),
    ] {
        let mut server = where_one_is_enough(name);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        stop(&server, &server.call(None, JANES_NUMBER), 0);
        // The stop log knows that they were erased, and nothing newer.
        if name == "nobody-erased" {
            server.put("per_new", &json!([]));
            stop(&server, &server.call(Some("per_new"), JANES_NUMBER), 0);
            erase(&server, "per_new");
        }
        let good = close_with(&mut server, &backup);
        let line = format!("/v1/sessions/{call}/parties/0");
        let say = |name: &str| server.post("switchboard", &line, &json!({"taken_for": name}));
        assert_eq!(say("per_new"), Err((404, "unknown-person".to_owned())), "{name}");
        if has_other {
            say(JOHN).expect("known");
        }
        if !says.is_empty() {
            let body = json!({"session": call, "party": 0});
            server.post("website", says, &body).expect("a no counts");
        }
        release_with(&server, &good);
        let is_yes = says.is_empty();
        assert_eq!(server.is_yes(&call, "record"), is_yes, "{name}");
        let count = |table: &str| -> usize {
            let database = server.files.place.join("data").join("consent.sqlite");
            let database = rusqlite::Connection::open(database).expect("the database");
            let sql = format!("SELECT count(*) FROM {table} WHERE person = 'per_new'");
            database.query_row(&sql, [], |row| row.get(0)).expect("a number")
        };
        for table in ["party", "record", "dispute", "objection"] {
            assert_eq!(count(table), 0, "{name}: {table}");
        }
        server.put("per_new", &json!([]));
        assert_eq!(count("party"), usize::from(!has_other), "{name}: on file");
        assert_eq!(server.is_yes(&call, "record"), is_yes, "{name}: on file");
    }
}

/// The copy has another name on the line, which has gone since. Or the closed server hears two of them,
/// and does not know the first one.
#[test]
fn another_name_that_a_closed_server_hears_allows_nothing_in_this_call() {
    for (name, person, has_first) in [
        ("late-other", "per_new", true),
        ("late-other-known", JOHN, true),
        ("late-two", "per_new", false),
    ] {
        let mut server = where_one_is_enough(name);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        server.put("per_first", &json!([]));
        if has_first {
            take_for(&server, &call, "per_first");
        }
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        erase(&server, "per_first");
        if person != JOHN {
            server.put(person, &json!([]));
        }
        stop(&server, &server.call(Some(person), JANES_NUMBER), 0);
        let good = close_with(&mut server, &backup);
        let line = format!("/v1/sessions/{call}/parties/0");
        let answer = server.post("switchboard", &line, &json!({"taken_for": person}));
        let (status, code) = if has_first { (409, "known") } else { (404, "unknown-person") };
        assert_eq!(answer, Err((status, code.to_owned())), "{name}");
        if !has_first {
            take_for(&server, &call, JOHN);
        }
        assert_eq!(release_with(&server, &good), Value::Null, "{name}: no two stories");
        server.advance(MINUTE);
        _ = server.press(&call, 0, &yes());
        assert!(!server.is_yes(&call, "record"), "{name}");
    }
}

/// John has agreed for all calls, and somebody joined and was named since the copy. What he says then is not
/// kept, and he is told so. After the release it counts.
#[test]
fn a_closed_server_says_that_it_kept_nothing_about_what_it_lacks() {
    let mut server = where_one_is_enough("lacks");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&his, &json!({"party": 0, "link": true}));
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    let path = format!("/v1/sessions/{call}/parties");
    let joined = server.post("switchboard", &path, &human(Some(JOHN))).expect("joined");
    let place = joined["party"].as_u64().expect("a number");
    let lost = server.call(Some(JOHN), JOHNS_NUMBER);
    let good = close_with(&mut server, &backup);

    let refused = Err((503, "not-ready".to_owned()));
    let line = json!({"session": call, "party": place});
    let about = json!({"session": his, "party": 0, "about": call});
    for path in ["/v1/withdrawals", "/v1/disputes", "/v1/objections"] {
        assert_eq!(server.post("website", path, &line), refused, "{path}: the line");
        let of_lost = json!({"session": lost, "party": 0});
        assert_eq!(server.post("website", path, &of_lost), refused, "{path}: the call");
    }
    assert_eq!(server.post("website", "/v1/disputes", &about), refused);
    let today = &server.time()[..10];
    let reference = json!({"reference": "0000000000", "call_date": today});
    assert_eq!(server.post("website", "/v1/withdrawals", &reference), refused);
    let child = format!("/v1/sessions/{call}/parties/{place}");
    assert_eq!(server.post("switchboard", &child, &json!({"child": true})), refused);
    let hold = json!({"by": "Ann", "reason": "dispute"});
    assert_eq!(server.post("staff", &format!("/v1/sessions/{lost}/hold"), &hold), refused);
    // A question gets its usual answer, and that is no yes.
    let ask = json!({"purpose": "record"});
    let asked = server.post("recorder", &format!("/v1/sessions/{lost}/agreed"), &ask);
    assert_eq!(asked.expect("an answer")["state"], "not-ready");
    let asked = server.ask(&lost, "record");
    assert_eq!(
        (&asked["allow"], &asked["reasons"][0]["code"]),
        (&json!(false), &json!("not-ready"))
    );

    assert_eq!(release_with(&server, &good), Value::Null);
    assert!(server.is_yes(&call, "record"), "nothing was kept");
    server.post("website", "/v1/withdrawals", &line).expect("done");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    let gone = server.post("website", "/v1/withdrawals", &json!({"session": lost, "party": 0}));
    assert_eq!(gone, Err((404, "unknown-session".to_owned())));
}

/// Both are on file since the copy, and the second one said no to all calls. Whose id sorts first says
/// nothing about that.
#[test]
fn two_names_that_a_closed_server_does_not_know_allow_nothing_in_this_call() {
    for (name, first, second) in
        [("two-up", "per_aaa", "per_zzz"), ("two-down", "per_zzz", "per_aaa")]
    {
        let mut server = where_one_is_enough(name);
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        for person in [first, second] {
            server.put(person, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        }
        stop(&server, &server.call(Some(second), JANES_NUMBER), 0);
        let good = close_with(&mut server, &backup);
        let line = format!("/v1/sessions/{call}/parties/0");
        for person in [first, second] {
            let answer = server.post("switchboard", &line, &json!({"taken_for": person}));
            assert_eq!(answer, Err((404, "unknown-person".to_owned())), "{name}");
        }
        release_with(&server, &good);
        for is_copy in [false, true] {
            if is_copy {
                server.restart(|files| files.restore(&backup));
            }
            server.advance(MINUTE);
            _ = server.press(&call, 0, &yes());
            assert!(!server.is_yes(&call, "record"), "{name}, the copy: {is_copy}");
        }
    }
}

/// The server has this copy, and a stop log that it cannot read. Returns the good one.
fn close_with(server: &mut Server, copy: &std::path::Path) -> Vec<u8> {
    let path = server.files.place.join("stop-log").join("stops.log");
    let good = std::fs::read(&path).expect("the stop log");
    server.restart(|files| {
        files.restore(copy);
        std::fs::write(&path, "1 - x y\n").expect("written");
    });
    good
}

/// The good stop log is there again. Returns the numbers of two stories, if there are some.
fn release_with(server: &Server, good: &[u8]) -> Value {
    let path = server.files.place.join("stop-log").join("stops.log");
    std::fs::write(path, good).expect("written");
    server.open(&json!({"by": "A. Clerk", "reason": "looked at it"})).expect("released").1
}

/// When the stop is said again, nobody knows yet that it concerns the yes.
#[test]
fn a_repeated_stop_reaches_a_line_that_is_named_later() {
    let server = Server::start("named-later");
    server.john_is_known();
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let presses = [false, true].map(|presses| {
        let say_no = || {
            if presses {
                answer_for_all(&server, &his, &json!({"record": false})).expect("filed");
            } else {
                stop(&server, &his, 0);
            }
        };
        say_no();
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        say_no();
        take_for(&server, &call, JOHN);
        server.why(&call, "record")
    });
    assert_eq!(presses, [["withdrawn"], ["refused"]]);

    // The other way round: a line says no twice, and his yes for all calls came in between.
    server.john_confirms(&his, &json!({"party": 0, "link": true}));
    for presses in [false, true] {
        let call = server.call(None, JOHNS_NUMBER);
        let say_no = || {
            if presses {
                server.press(&call, 0, &json!({"record": false})).expect("filed");
            } else {
                stop(&server, &call, 0);
            }
        };
        say_no();
        answer_for_all(&server, &his, &yes()).expect("filed");
        say_no();
        take_for(&server, &call, JOHN);
        server.advance(2 * HOUR);
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        let expected = if presses { "refused" } else { "withdrawn" };
        assert_eq!(server.why(&call, "record"), [expected]);
        assert!(server.is_yes(&his, "record"));
    }
}

/// What was said again makes no new record, and it is later than a yes that seemed to be somebody
/// else's then.
#[test]
fn a_stop_that_is_said_again_counts_when_a_name_was_wrong_and_after_a_restore() {
    for (is_his_no, restores) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut server = Server::start(&format!("said-again-{is_his_no}-{restores}"));
        server.john_is_known();
        let clerk = json!({"contacts": [], "staff": false});
        server.send("customers", "PUT", "/v1/people/clerk", &clerk).expect("a person");
        let his = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&his, &json!({"party": 0, "link": true}));
        let call = server.call(Some("clerk"), JOHNS_NUMBER);
        // John answers for all of his calls, and the line that has the wrong name for itself.
        let say = |server: &Server, is_his: bool, answers: &Value| {
            let done = if is_his {
                answer_for_all(server, &his, answers)
            } else {
                server.press(&call, 0, answers)
            };
            assert_eq!(done.expect("filed")["second_copy"], true);
        };
        let no = json!({"record": false});
        say(&server, is_his_no, &no);
        say(&server, !is_his_no, &yes());
        let backup = restores.then(|| {
            server.stop();
            let backup = server.files.back_up();
            server.restart(|_| ());
            backup
        });
        let before = (acts(&server), signed_records(&server));
        say(&server, is_his_no, &no);
        assert_eq!((acts(&server), signed_records(&server)), before);
        server.restart(|files| {
            if let Some(backup) = &backup {
                files.restore(backup);
            }
        });

        let about = json!({"session": call, "party": 0, "about": call});
        close(&server, &dispute(&server, &about), "other-person");
        take_for(&server, &call, JOHN);
        server.advance(2 * HOUR);
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        assert_eq!(server.why(&call, "record"), ["refused"], "{is_his_no} {restores}");
        // It is no later than what comes after it.
        server.press(&call, 0, &yes()).expect("filed");
        assert!(server.is_yes(&call, "record"), "{is_his_no} {restores}");
        server.restart(|_| ());
        assert!(server.is_yes(&call, "record"), "{is_his_no} {restores}");
    }
}

/// The number of a no that was said again is one of the journal that was there then. In a copy with
/// another journal it says nothing about a yes of that one. In the first copy the no is the last
/// entry, so nothing in it shows that there was a yes since.
#[test]
fn a_stop_that_is_said_again_counts_in_a_copy_that_does_not_know_it() {
    let mut server = Server::start("two-copies");
    server.john_is_known();
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    let no = json!({"record": false});
    answer_for_all(&server, &his, &no).expect("filed");
    let copy = |server: &mut Server| {
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        backup
    };
    let first = copy(&mut server);
    for _ in 0..10 {
        server.call(None, JANES_NUMBER);
    }
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    let second = copy(&mut server);
    server.restart(|files| files.restore(&first));
    let before = (acts(&server), signed_records(&server));
    answer_for_all(&server, &his, &no).expect("filed");
    assert_eq!((acts(&server), signed_records(&server)), before, "it was filed again");
    server.restart(|files| files.restore(&second));
    assert!(server.is_yes(&call, "record"));
    take_for(&server, &call, JOHN);
    assert_eq!(server.why(&call, "record"), ["refused"]);
}

/// The old record is the only one of it.
#[test]
fn a_no_that_was_said_again_is_not_too_old_before_what_it_reached_is() {
    let rules = format!("{RULES}[keep]\nrecord_days = 20\n");
    let mut server = Server::with_rules("said-keep", &rules);
    server.john_is_known();
    server.confirm_time();
    let says_no = |server: &Server| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        answer_for_all(server, &call, &json!({"record": false})).expect("filed");
        end(server, &call);
    };
    let days_later = |server: &mut Server, days: i64| {
        server.advance(days * DAY);
        server.confirm_time();
        server.restart(|_| ());
    };
    says_no(&server);
    days_later(&mut server, 299);
    let call = server.call(None, JANES_NUMBER);
    let body = json!({
        "party": 0, "answers": yes(), "by": "key-press", "at": server.time(), "days": 300,
        "prompt": {"id": "record-en", "version": 3, "language": "en"}, "scope": "this",
    });
    server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body).expect("filed");
    says_no(&server);
    days_later(&mut server, 100);
    assert!(server.is_yes(&call, "record"));
    take_for(&server, &call, JOHN);
    assert_eq!(server.why(&call, "record"), ["refused"]);
}

#[test]
fn a_yes_stays_replaced_when_the_one_after_it_was_somebody_elses() {
    let server = Server::start("replaced");
    server.john_is_known();
    let agrees = |detail: &str| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let item = json!({
            "purpose": "share", "recipient": "acme", "scope": "all", "detail": detail,
        });
        server.john_confirms(&call, &json!({"party": 0, "link": true, "items": [item]}));
        server.advance(2 * HOUR);
        call
    };
    agrees("full");
    let other = agrees("full");
    let call = agrees("summary");
    let whole = || why(&server.ask_for(&call, "share", Some("acme")));
    assert_eq!(whole(), ["not-covered"]);
    let opened = dispute(&server, &json!({"session": other, "party": 0}));
    let body = json!({
        "by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [other],
    });
    server.post("staff", &format!("{opened}/close"), &body).expect("closed");
    assert_eq!(whole(), ["not-covered"]);
}

/// Until a member of staff has looked, each start has to see that the files do not fit.
#[test]
fn a_deletion_while_the_server_is_closed_does_not_open_it() {
    let mut server = Server::start("closed-deletion");
    server.john_is_known();
    let (call, reference, _) = finished_call(&server);
    // The deletion takes this out of the stop log, and the erasure his contact.
    let body = json!({"session": call, "party": 0, "purpose": "train"});
    server.post("website", "/v1/withdrawals", &body).expect("done");
    let other = server.call(None, JANES_NUMBER);
    server.press(&other, 0, &yes()).expect("filed");
    let path = server.files.place.join("stop-log").join("stops.log");
    for erases in [false, true] {
        let older = std::fs::read(&path).expect("the stop log");
        stop(&server, &server.call(None, JANES_NUMBER), 0);
        server.restart(|_| std::fs::write(&path, &older).expect("written"));
        assert_eq!(server.why(&other, "record"), ["not-ready"]);
        if erases {
            let path = format!("/v1/people/{JOHN}");
            let answer = server.send("customers", "DELETE", &path, &Value::Null);
            assert_eq!(answer, Err((503, "not-ready".to_owned())));
        } else {
            let later = json!({"state": "later", "why": "closed"});
            assert_eq!(delete(&server, &reference)["own_data"], later);
        }
        for _ in 0..2 {
            server.restart(|_| ());
            assert_eq!(server.why(&other, "record"), ["not-ready"], "erased: {erases}");
        }
        server.release("current");
        if erases {
            erase(&server, JOHN);
        }
        let is_blank = acts(&server).1 > 0;
        assert!(is_blank, "it is removed from the stop log too");
        server.restart(|_| ());
        assert!(server.is_yes(&other, "record"));
        assert_eq!(server.why(&call, "record"), ["deleted"]);
    }
}

/// Which disputes are open, as only the database says.
fn open_disputes(server: &Server) -> Vec<String> {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql = "SELECT '/v1/disputes/' || id FROM dispute WHERE closed IS NULL";
    let mut statement = database.prepare(sql).expect("a query");
    let found = statement.query_map([], |row| row.get(0)).expect("an answer");
    found.collect::<Result<_, _>>().expect("the names")
}

/// The call is deleted before he answers.
#[test]
fn a_no_to_a_message_opens_a_dispute_after_the_call_was_deleted() {
    let mut server = Server::start("late-reply");
    server.john_is_known();
    let call = standing_yes(&server, 300);
    let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
    end(&server, &call);
    assert_eq!(delete(&server, reference.as_str().expect("one"))["own_data"]["state"], "removed");
    server.restart(|_| ());
    server.advance(20 * HOUR);
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "disputed");
    let his = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&his, &json!({"party": 0, "link": true}));
    assert_eq!(server.why(&his, "record"), ["disputed"]);
    // No call is left that staff could name, and the yes from it does not count again.
    let opened = open_disputes(&server);
    assert_eq!(opened.len(), 1);
    close(&server, &opened[0], "other-person");
    assert_eq!(server.why(&his, "record"), ["no-record"]);

    // After a day it is too late, and nobody can see any more that he was asked.
    server.advance(2 * DAY);
    let (_, reference, _) = finished_call(&server);
    delete(&server, &reference);
    server.advance(DAY + HOUR);
    server.restart(|_| ());
    assert_eq!(server.reply(JOHNS_NUMBER, "NO"), "nothing-asked");
}

/// The name of a member of staff was only said on that line, so the dispute has the line alone.
#[test]
fn a_closed_dispute_about_a_line_holds_after_a_restore() {
    for is_deleted in [true, false] {
        let mut server = Server::start("void-line");
        let staff = json!({"contacts": [], "staff": true});
        server.send("customers", "PUT", "/v1/people/clerk", &staff).expect("a person");
        let logged_in = json!({"kind": "human", "taken_for": "clerk", "staff_login": true});
        let old = server.call_of(&json!([logged_in, human(Some("clerk"))]));
        answer_for_all(&server, &old, &yes()).expect("filed");
        let reference = server.press(&old, 0, &yes()).expect("filed")["reference"].clone();
        let is_agreed = |server: &Server| {
            let call = server.call_of(&json!([logged_in]));
            why_not(server, &call, "record").is_empty()
        };
        assert!(is_agreed(&server));
        server.stop();
        let backup = server.files.back_up();
        server.restart(|_| ());
        // This call is not in the copy.
        let call = server.call(Some("clerk"), JANES_NUMBER);
        let opened = dispute(&server, &json!({"session": call, "party": 0}));
        assert_eq!(server.get("staff", &opened)["person"], Value::Null);
        let body = json!({
            "by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [call, old],
            "lines": [{"session": old, "party": 0}],
        });
        server.post("staff", &format!("{opened}/close"), &body).expect("closed");
        assert!(!is_agreed(&server));
        if is_deleted {
            end(&server, &old);
            let reference = reference.as_str().expect("a reference");
            assert_eq!(delete(&server, reference)["own_data"]["state"], "removed");
        }
        server.restart(|files| files.restore(&backup));
        assert!(!is_agreed(&server), "deleted: {is_deleted}");
    }
}

/// Otherwise what was disputed would count again, because somebody typed a wrong name.
#[test]
fn a_dispute_stays_open_if_a_named_call_is_not_one_of_this_person() {
    let server = Server::start("wrong-call");
    server.john_is_known();
    let call = standing_yes(&server, 300);
    let his = server.call(Some(JOHN), JANES_NUMBER);
    let opened = dispute(&server, &json!({"session": his, "party": 0}));
    let janes = server.call(None, JANES_NUMBER);
    let close = |calls: Value| {
        let body = json!({
            "by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": calls,
        });
        server.post("staff", &format!("{opened}/close"), &body)
    };
    for wrong in [json!(["ses_none"]), json!([janes]), json!([call, janes])] {
        assert_eq!(close(wrong), Err((404, "unknown-session".to_owned())));
        assert_eq!(server.get("staff", &opened)["closed"], Value::Null);
        assert_eq!(server.why(&call, "record"), ["disputed"]);
    }
    close(json!([call])).expect("closed");
    assert_eq!(server.why(&call, "record"), ["no-record"]);
}

/// What a damaged record was, nobody knows. For an erasure it is a no.
#[test]
fn an_erasure_is_done_beside_a_damaged_record() {
    let mut server = Server::start("damaged-erasure");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    server.john_confirms(&call, &share());
    let other = server.call(Some(JOHN), JANES_NUMBER);
    server.press(&other, 0, &json!({"record": true})).expect("filed");
    stop(&server, &server.call(Some(JOHN), JANES_NUMBER), 0);
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE event SET signed = 'x' WHERE seq IN
            (SELECT seq FROM record WHERE person IS NOT NULL)";
        assert!(database.execute(sql, []).expect("changed") > 1);
    });
    let ask = json!({"purpose": "record", "session": call, "used_by": "x"});
    let failed = server.post("recorder", "/v1/decisions", &ask);
    assert_eq!(failed, Err((500, "storage-failed".to_owned())));
    erase(&server, JOHN);
    for call in [&call, &other] {
        assert_eq!(server.why(call, "record"), ["withdrawn"]);
    }
    assert!(!is_stored(&server, JOHN));
}

/// Faults that are in no member that only a yes needs, and in a report of who is on a line.
#[test]
fn a_no_and_a_name_count_whatever_else_is_wrong() {
    let server = Server::start("other-faults");
    server.john_is_known();
    let agreed = || {
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        assert!(server.is_yes(&call, "record"));
        call
    };
    let no = json!({"record": false});
    for (answers, fault) in [
        (&no, json!({"by": null})),
        (&no, json!({"by": "nodding"})),
        (&no, json!({"scope": "some"})),
        (&no, json!({"scope": 5})),
        (&no, json!({"mood": "bad"})),
        (&json!({"record": false, "share": "maybe"}), json!({})),
    ] {
        let call = agreed();
        let mut body = json!({
            "party": 0, "answers": answers, "by": "key-press", "at": server.time(),
            "prompt": {"id": "record-en", "version": 3, "language": "en"},
        });
        body.as_object_mut().expect("an object").extend(fault.as_object().expect("one").clone());
        let path = format!("/v1/sessions/{call}/evidence");
        let refused = server.post("switchboard", &path, &body);
        assert_eq!(refused, Err((400, "bad-request".to_owned())), "{answers} {fault}");
        assert_eq!(server.why(&call, "record"), ["refused"], "{answers} {fault}");
    }

    // It is said that this is John, and he took everything back after this line agreed.
    for (fault, code) in [("kind", "known"), ("staff_login", "not-staff")] {
        let call = agreed();
        stop(&server, &server.call(Some(JOHN), JANES_NUMBER), 0);
        let mut body = json!({"taken_for": JOHN});
        body[fault] = if fault == "kind" { "human".into() } else { true.into() };
        let path = format!("/v1/sessions/{call}/parties/0");
        assert_eq!(server.post("switchboard", &path, &body), Err((409, code.to_owned())));
        assert_eq!(server.why(&call, "record"), ["withdrawn"], "{fault}");
    }
    let call = agreed();
    let path = format!("/v1/sessions/{call}/parties");
    let joins = json!({"kind": "human", "taken_for": JOHN, "number": "anonymous"});
    server.post("switchboard", &path, &joins).expect_err("refused");
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
}

#[test]
fn a_call_with_too_many_parties_stays_a_no_when_the_last_one_becomes_known() {
    let mut server = Server::start("one-too-many");
    let call = server.call(None, JANES_NUMBER);
    server.press(&call, 0, &yes()).expect("filed");
    let joins = |server: &Server| {
        let path = format!("/v1/sessions/{call}/parties");
        server.post("switchboard", &path, &json!({"kind": "machine"}))
    };
    for _ in 2..64 {
        joins(&server).expect("joined");
    }
    assert!(server.is_yes(&call, "record"));
    let too_many = Err((400, "too-many".to_owned()));
    assert_eq!(joins(&server), too_many);
    // Nobody after this one is counted, so nobody can say what they all are.
    let path = format!("/v1/sessions/{call}/parties/64");
    let known = server.post("switchboard", &path, &json!({"kind": "machine"}));
    assert_eq!(known, Err((409, "too-many".to_owned())));
    assert_eq!(leave(&server, &call, 64), Err((409, "too-many".to_owned())), "nor that all left");
    assert_eq!(server.why(&call, "record"), ["parties-not-known"]);
    assert_eq!(joins(&server), too_many);
    // The same with a database in which it is known: nothing that is stored of this place makes a yes.
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE party SET kind = 'machine', left_at = joined WHERE place = 64";
        assert_eq!(database.execute(sql, []).expect("changed"), 1);
    });
    assert_eq!(server.why(&call, "record"), ["parties-not-known"]);
    assert_eq!(intervals(&server, &call, 0).len(), 1, "what was agreed to before stays");
}

#[test]
fn a_no_counts_with_a_time_or_a_prompt_that_cannot_be_read() {
    let server = Server::start("no-with-faults");
    let good = json!({"id": "record-en", "version": 3, "language": "en"});
    let long = "x".repeat(65);
    let faults = [
        (json!({"at": "yesterday"}), "bad-time"),
        (json!({"at": 5}), "bad-request"),
        (json!({"prompt": {"id": "", "version": 3, "language": "en"}}), "bad-name"),
        (json!({"prompt": {"id": long, "version": 3, "language": "en"}}), "bad-name"),
        (json!({"prompt": {"id": "x", "version": 3, "language": long}}), "bad-name"),
        (json!({"prompt": {"id": "x", "version": -3, "language": "en"}}), "bad-request"),
        (json!({"recipient": "Acme Ltd"}), "bad-recipient"),
        (json!({"recipient": 5}), "bad-request"),
        (json!({"detail": "a bit"}), "bad-request"),
        (json!({"days": -1}), "bad-request"),
    ];
    let send = |answers: Value, fault: &Value| {
        let call = server.call(None, JANES_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        assert!(server.is_yes(&call, "record"));
        let mut body = json!({
            "party": 0, "answers": answers, "by": "key-press", "at": server.time(), "prompt": good,
        });
        body.as_object_mut().expect("an object").extend(fault.as_object().expect("one").clone());
        let path = format!("/v1/sessions/{call}/evidence");
        (server.post("switchboard", &path, &body), why_not(&server, &call, "record"))
    };
    for (fault, code) in &faults {
        let refused = Err((400, (*code).to_owned()));
        for answers in [json!({"record": false}), json!({"record": false, "share": true})] {
            let (answer, why) = send(answers, fault);
            assert_eq!((&answer, &why[..]), (&refused, &["refused".to_owned()][..]), "{fault}");
        }
        // Nothing is filed for a yes, but for one that is for less a no to the rest.
        let before = signed_records(&server);
        assert_eq!(send(yes(), fault).0, refused, "{fault}");
        let is_less = fault.get("detail").or(fault.get("days")).is_some();
        assert_eq!(signed_records(&server), before + 1 + usize::from(is_less), "{fault}");
    }
    // Without them a no is whole, and a yes is not.
    let none = json!({"at": null, "prompt": null});
    let (answer, why) = send(json!({"record": false}), &none);
    assert!(answer.is_ok() && why == ["refused"], "{answer:?} {why:?}");
    for lacks in ["at", "prompt"] {
        let (answer, why) = send(yes(), &json!({lacks: null}));
        assert_eq!((answer, why.len()), (Err((400, "bad-request".to_owned())), 0), "{lacks}");
    }
}

#[test]
fn noes_that_change_nothing_add_no_entry() {
    let server = Server::start("many-noes");
    server.john_is_known();
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    let reference = server.press(&call, 0, &yes()).expect("filed")["reference"].clone();
    // Somebody presses 0 again and again.
    let no = json!({"record": false});
    for all in [false, true] {
        let press = || {
            let answer =
                if all { answer_for_all(&server, &call, &no) } else { server.press(&call, 0, &no) };
            let answer = answer.expect("filed");
            assert_eq!(answer["second_copy"], true);
            (answer["records"].clone(), acts(&server), signed_records(&server))
        };
        let once = press();
        assert_eq!(press(), once);
        assert_eq!(press(), once);
        // Nor beside a yes that is refused.
        let refused = server.press(&call, 0, &json!({"record": false, "sing": true}));
        assert_eq!(refused, Err((400, "purpose-not-configured".to_owned())));
        assert_eq!(press(), once);
        server.press(&call, 0, &yes()).expect("filed");
        assert!(server.is_yes(&call, "record"));
        assert_ne!(press(), once, "after a yes it is a new one");
        assert_eq!(server.why(&call, "record"), ["refused"]);
        server.press(&call, 0, &yes()).expect("filed");
    }
    // Somebody with a reference withdraws what nobody knows, or for one recipient after another.
    let day = server.time()[..10].to_owned();
    let withdraw = |purpose: Option<String>, recipient: Option<String>| {
        let body = json!({
            "reference": reference, "call_date": day, "purpose": purpose, "recipient": recipient,
        });
        server.post("website", "/v1/withdrawals", &body).expect("done");
    };
    for number in 0..66 {
        withdraw(Some(format!("use-{number}")), None);
    }
    // The first ones for themselves, and then one for all: the purposes that the rules name, and
    // the 64 others.
    assert_eq!(server.why(&call, "record"), ["withdrawn"]);
    let before = (acts(&server), signed_records(&server));
    for number in 0..4 {
        withdraw(Some("record".to_owned()), Some(format!("firm-{number}")));
        withdraw(None, Some(format!("firm-{number}")));
        withdraw(Some(format!("other-{number}")), None);
    }
    withdraw(None, None);
    assert_eq!((acts(&server), signed_records(&server)), before);
    // A yes is a yes again, and a no to one recipient is no no to the others.
    server.john_confirms(&call, &share());
    let shared = || server.ask_for(&call, "share", Some("acme"))["allow"].clone();
    assert_eq!(shared(), true);
    withdraw(Some("share".to_owned()), Some("another".to_owned()));
    assert_eq!(shared(), true);
    withdraw(Some("share".to_owned()), Some("acme".to_owned()));
    assert_eq!(shared(), false);
}

#[test]
fn a_no_to_the_source_counts_again_beside_a_yes_in_the_same_answer() {
    let rules = format!("{RULES}[purpose.transcribe]\nabout = 'participant'\n");
    let server = Server::with_rules("again-beside-yes", &rules);
    let call = server.call(None, JANES_NUMBER);
    let both = json!({"record": false, "transcribe": true});
    server.press(&call, 0, &json!({"record": false})).expect("filed");
    // It was said before too, but in one answer the no wins.
    server.press(&call, 0, &both).expect("filed");
    assert_eq!(server.why(&call, "transcribe"), ["source-refused"]);
}

#[test]
fn a_withdrawal_counts_beside_a_damaged_record_of_another_purpose() {
    let mut server = Server::start("damaged");
    server.john_is_known();
    let calls: [_; 4] = std::array::from_fn(|_| {
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.press(&call, 0, &yes()).expect("filed");
        server.john_confirms(&call, &share());
        server.advance(HOUR);
        call
    });
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE event SET signed = 'x' WHERE seq IN
            (SELECT seq FROM record WHERE purpose = 'share')";
        assert_eq!(database.execute(sql, []).expect("changed"), 4);
    });
    let stops = |body: &Value| {
        let answer = server.post("website", "/v1/withdrawals", body).expect("done");
        assert_eq!(answer["done"], true);
    };
    for call in &calls {
        assert!(server.is_yes(call, "record"));
    }
    server.press(&calls[0], 0, &json!({"record": false})).expect("filed");
    // Nobody can say which yes the new one takes the place of. The no beside it counts.
    let refused = server.press(&calls[1], 0, &json!({"record": false, "share": true}));
    assert_eq!(refused, Err((500, "storage-failed".to_owned())));
    for call in &calls[..2] {
        assert_eq!(server.why(call, "record"), ["refused"]);
    }
    assert!(server.is_yes(&calls[2], "record") && server.is_yes(&calls[3], "record"));
    stops(&json!({"session": calls[2], "party": 0, "purpose": "record"}));
    assert_eq!(server.why(&calls[2], "record"), ["withdrawn"]);
    server.press(&calls[3], 0, &yes()).expect("filed");
    assert!(server.is_yes(&calls[3], "record"));
    stops(&json!({"session": calls[3], "party": 0}));
    assert_eq!(server.why(&calls[3], "record"), ["withdrawn"]);
}

#[test]
fn a_time_in_which_two_sessions_had_one_call_id_is_not_agreed() {
    let mut server = Server::start("shared-time");
    server.john_is_known();
    let begin = |calls: &[&str], name: Option<&str>| {
        let person = json!({"kind": "human", "taken_for": name});
        let body = json!({"call_ids": calls, "recorder": "relay-1", "parties": [person]});
        let answer = server.post("switchboard", "/v1/sessions", &body).expect("a session");
        answer["session"].as_str().expect("a name").to_owned()
    };
    let erase = || server.send("customers", "DELETE", &format!("/v1/people/{JOHN}"), &Value::Null);
    let start = server.now();
    // In minutes, because the test itself takes some time.
    let agreed = |call: &str| -> Vec<_> {
        let minutes = |ms: i64| ms / MINUTE;
        let found = intervals(&server, call, start).into_iter();
        found.map(|(from, until)| (minutes(from), until.map(minutes))).collect()
    };
    let first = begin(&["a", "b"], None);
    server.press(&first, 0, &yes()).expect("filed");
    server.advance(10 * MINUTE);
    assert_eq!(agreed(&first), [(0, None)]);
    // Another call with one of its Call-IDs, on which nobody agrees, and one with none of them.
    let second = begin(&["x", "b"], None);
    begin(&["y"], None);
    server.advance(10 * MINUTE);
    assert_eq!(agreed(&first), [(0, Some(10))]);
    end(&server, &second);
    server.advance(10 * MINUTE);
    assert_eq!(agreed(&first), [(0, Some(10)), (20, None)]);
    // Somebody of the third one is erased while it goes on. Then nobody knows its Call-ID, and it
    // is still not one of the first one alone.
    let third = begin(&["a"], Some(JOHN));
    let listed = || {
        let found = server.get("recorder", "/v1/recordings?recorder=relay-1");
        let found = found["recordings"].as_array().expect("a list").iter();
        found.map(|one| (one["session"].clone(), one["call_ids"].clone())).collect::<Vec<_>>()
    };
    let is_listed = |call: &str, ids: Value| listed().contains(&(json!(call), ids));
    assert!(is_listed(&first, json!(["b"])));
    erase().expect("erased");
    assert!(is_listed(&first, json!(["b"])));
    assert!(!listed().iter().any(|one| one.0 == third.as_str()), "nobody can say which it is");
    server.advance(10 * MINUTE);
    end(&server, &third);
    server.advance(10 * MINUTE);
    assert!(is_listed(&first, json!(["a", "b"])));
    let whole = [(0, Some(10)), (20, Some(30)), (40, None)];
    assert_eq!(agreed(&first), whole);
    end(&server, &first);
    // A recorder that did not hear of its end goes on, and takes what comes next.
    begin(&["b"], None);
    server.advance(10 * MINUTE);
    assert_eq!(agreed(&first), [(0, Some(10)), (20, Some(30)), (40, Some(50))]);
    assert_eq!(agreed(&second), [], "nobody agreed there");
    // A day later nobody needs the codes of the erased one any more.
    for (days, left) in [(0, 1), (2, 0)] {
        server.advance(days * DAY);
        server.restart(|_| ());
        server.stop();
        let path = server.files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "SELECT count(calls) FROM session WHERE id = ?1";
        let count: u32 = database.query_row(sql, [&third], |row| row.get(0)).expect("known");
        assert_eq!(count, left);
        drop(database);
        server.restart(|_| ());
    }
}

#[test]
fn a_call_id_in_two_sessions_is_listed_for_neither() {
    let server = Server::start("two-sessions");
    let begin = |calls: &[&str], recorder: Option<&str>| {
        let body = json!({"call_ids": calls, "recorder": recorder, "parties": [{"kind": "human"}]});
        server.post("switchboard", "/v1/sessions", &body).expect("a session")["session"].clone()
    };
    let listed = || {
        let found = server.get("recorder", "/v1/recordings?recorder=relay-1");
        let found = found["recordings"].as_array().expect("a list").iter();
        found.map(|one| (one["session"].clone(), one["call_ids"].clone())).collect::<Vec<_>>()
    };
    let first = begin(&["a", "b"], Some("relay-1"));
    assert_eq!(listed(), [(first.clone(), json!(["a", "b"]))]);
    // The other one is recorded by nobody, or by somebody else.
    let second = begin(&["a"], None);
    assert_eq!(listed(), [(first.clone(), json!(["b"]))]);
    let third = begin(&["b", "c"], Some("relay-1"));
    assert_eq!(listed(), [(first.clone(), json!([])), (third.clone(), json!(["c"]))]);
    end(&server, second.as_str().expect("a name"));
    end(&server, third.as_str().expect("a name"));
    assert_eq!(listed(), [(first.clone(), json!(["a", "b"]))]);
    // One call can name an id twice.
    let fourth = begin(&["d", "d"], Some("relay-1"));
    assert_eq!(listed(), [(first, json!(["a", "b"])), (fourth, json!(["d"]))]);
}

/// Whether a connection was closed by the other side in this time.
fn is_closed(stream: &mut TcpStream, within: std::time::Duration) -> bool {
    stream.set_read_timeout(Some(within)).expect("a time");
    match stream.read(&mut [0]) {
        Ok(len) => len == 0,
        Err(error) => error.kind() == std::io::ErrorKind::ConnectionReset,
    }
}

#[cfg(target_os = "linux")]
#[test]
fn one_address_cannot_take_all_places() {
    let server = Server::start("places");
    let port = port(&server);
    let mut silent: Vec<_> =
        (0..256).map(|_| TcpStream::connect(("127.0.0.1", port)).expect("a connection")).collect();
    let mut more = TcpStream::connect(("127.0.0.1", port)).expect("a connection");
    assert!(is_closed(&mut more, std::time::Duration::from_secs(5)), "it has too many");
    // This machine has more than one address, and a withdrawal comes from another one.
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
    let other = runtime.expect("a runtime").block_on(async {
        let socket = tokio::net::TcpSocket::new_v4().expect("a socket");
        socket.bind(([127, 0, 0, 2], 0).into()).expect("bound");
        socket.connect(([127, 0, 0, 1], port).into()).await.expect("a connection").into_std()
    });
    let mut other = other.expect("a connection");
    other.set_nonblocking(false).expect("it waits");
    assert!(!is_closed(&mut other, std::time::Duration::from_millis(500)), "it has a place");
    // Whoever goes makes room.
    silent.clear();
    let start = std::time::Instant::now();
    while !shake_hands(port, vec![kx_group::X25519MLKEM768]) {
        assert!(start.elapsed() < std::time::Duration::from_secs(5), "there is no place");
    }
}

/// A key has nothing of a Call-ID in it, and no Call-ID has the key. A short part can be there by
/// chance, and a long Call-ID beside it is as good as a short one.
#[test]
fn a_key_is_bad_only_if_it_shows_a_part_of_the_call_id() {
    const KEY: &str = "2b7e151628aed2a6abf7158809cf4f3c";
    let begin = |server: &Server, call_id: &str| {
        let report = json!({
            "key": KEY, "call_ids": [call_id], "recorder": "relay-1", "parties": [human(None)],
        });
        server.post("switchboard", "/v1/sessions", &report)
    };
    let server = Server::plain("key-bad", RULES);
    let whole = format!("x{KEY}x@pbx.example");
    for call_id in ["28aed2a", "28aed2a6@pbx.example", whole.as_str()] {
        assert_eq!(begin(&server, call_id), Err((400, "bad-key".to_owned())), "{call_id}");
    }
    for (number, call_id) in ["28aed2a@pbx.example", "a84b4c76e66710@192.0.2.1"].iter().enumerate()
    {
        let server = Server::plain(&format!("key-good-{number}"), RULES);
        let answer = begin(&server, call_id).expect(call_id);
        assert!(answer["session"].is_string(), "{call_id}: {answer}");
    }
}

/// The stop log has the deletion, and a no of that call could not be taken out of it. So the second copy
/// is not done yet.
#[test]
fn a_deletion_by_staff_says_if_the_stop_log_could_not_be_written_anew() {
    let server = Server::plain("delete-not-anew", RULES);
    let [one, other] = [(); 2].map(|()| {
        let call = server.call(None, JANES_NUMBER);
        stop(&server, &call, 0);
        end(&server, &call);
        call
    });
    let delete = |call: &str| {
        let body = json!({"by": "A. Clerk", "reason": "asked"});
        let path = format!("/v1/sessions/{call}/delete");
        let done = server.post("staff", &path, &body).expect("deleted");
        assert_eq!(done["own_data"]["state"], "removed", "{done}");
        done["second_copy"].clone()
    };
    // What is open can be written, and no new file can come beside it.
    let log = server.files.place.join("stop-log");
    let allow = |mode| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        std::fs::set_permissions(&log, mode).expect("the mode");
    };
    allow(0o500);
    assert_eq!(delete(&one), false);
    allow(0o700);
    assert_eq!(delete(&other), true);
}

/// A recorder can say that files are gone only of its own calls. Where somebody was erased, and the call
/// was not deleted, its files have to be looked at, and that they are gone is no answer to that.
#[test]
fn a_recorder_confirms_only_what_was_asked_of_it() {
    let mut server = Server::plain("done-not-asked", RULES);
    server.restart(|files| std::fs::write(files.place.join("server-name"), "main").expect("named"));
    if !server.is_ready() {
        server.confirm_time();
    }
    server.john_is_known();
    let call = |id: &str, recorder: &str| {
        let parties = [human(Some(JOHN)), human(None)];
        let body = json!({"call_ids": [id], "recorder": recorder, "parties": parties});
        let begun = server.post("switchboard", "/v1/sessions", &body).expect("begun");
        let call = begun["session"].as_str().expect("a name").to_owned();
        server.press(&call, 0, &yes()).expect("filed");
        end(&server, &call);
        call
    };
    let (own, other) = (call("a@pbx", "relay-1"), call("b@pbx", "relay-2"));
    erase(&server, JOHN);
    let body = json!({"by": "A. Clerk", "reason": "asked"});
    server.post("staff", &format!("/v1/sessions/{other}/delete"), &body).expect("deleted");
    let list = server.get("files", "/v1/recordings/changes?recorder=relay-1");
    let asked = &list["changes"].as_array().expect("a list").last().expect("one");
    assert_eq!((&asked["session"], &asked["state"]), (&json!(own), &json!("erased")));
    let done = |call: &str| {
        let body = json!({"what": "deleted", "place": asked["place"]});
        server.post("files", &format!("/v1/recordings/{call}/done"), &body)
    };
    assert_eq!(done(&own), Err((409, "changed".to_owned())), "it was not deleted");
    let agreed = format!("/v1/sessions/{own}/agreed");
    let agreed = server.post("recorder", &agreed, &json!({"purpose": "record"})).expect("told");
    assert_eq!(agreed["recording_removed"], Value::Null, "{agreed}");
    assert_eq!(done(&other), Err((403, "not-yours".to_owned())));
}

/// A call of before the update, in which one agreed to the transcript alone. With a yes to the
/// recording beside it nothing of the old rule is left, for whoever said it and for nobody else.
#[test]
fn an_old_yes_with_one_to_the_recording_needs_no_old_rule() {
    let rules = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.transcribe]
about = 'participant'
";
    for lines in [1, 2] {
        let server = Server::plain(&format!("old-rule-ends-{lines}"), rules);
        let call = server.call_of(&json!(vec![human(None); lines]));
        for party in 0..lines {
            server.press(&call, party, &json!({"transcribe": true})).expect("filed");
        }
        let path = server.files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE session SET old = 1; UPDATE head SET old_until = seq;";
        database.execute_batch(sql).expect("written");
        let looks = |said: usize| {
            let answer = server.ask(&call, "transcribe");
            let old_rule = if said < lines { json!(true) } else { Value::Null };
            assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &old_rule));
        };
        looks(0);
        for party in 0..lines {
            server.press(&call, party, &json!({"record": true})).expect("filed");
            looks(party + 1);
        }
    }
}
