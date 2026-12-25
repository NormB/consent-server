// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! A database and a stop log that the released 0.2.1 made, and what this version makes of them.
//! Whoever is in `made-by-0.2.1` is invented, and its keys are used nowhere else.
//!
//! Six calls came in. Everybody said yes to `record` and `transcribe`, but in the second call only
//! to `transcribe`. `before/consent.sqlite` is a copy from then. After it the third took back
//! `record`, the fourth had the call deleted, the fifth was disputed for this call, and the sixth
//! for all calls of a person who was erased then.

mod common;

use std::path::Path;

use common::{DAY, Files, Server, now, receipts};
use consent_server::verify;
use serde_json::{Value, json};

const YES: &str = "ses_dinVR7y_G6ka3iNk1iVq5Q";
const NO: &str = "ses_qacBB9IFwA1DJXfZdOAKsg";
const WITHDRAWN: &str = "ses_q2mVal4LtdQdDM60jF4U5A";
const DELETED: &str = "ses_f1g2ZBgR2v-b-ANIjZQwsg";
const DISPUTED: &str = "ses_cppwnqOFRy1RPj5E4st-ag";
const ERASED: &str = "ses_Rs29KYRBvC1E2jKYzhFkCw";
/// What the fourth got, and when 0.2.1 stopped.
const REFERENCE: &str = "0098512139";
const TIME: u64 = 1_798_228_911_000;

/// The files of 0.2.1, with tokens of this version.
fn files(name: &str, is_old_copy: bool) -> Files {
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/made-by-0.2.1");
    let rules = std::fs::read_to_string(made.join("rules.toml")).expect("the rules");
    let files = Files::new(name, &rules);
    // Only the content: the modes are those of the files that are there.
    let put = |from: &str, to: &str| {
        let content = std::fs::read(made.join(from)).expect(from);
        std::fs::write(files.place.join(to), content).expect(to);
    };
    put("data/store-key", "data/store-key");
    put("data/signing-public-key", "data/signing-public-key.pem");
    for path in ["stops.log", "position", "checkpoints.log"] {
        put(&format!("stop-log/{path}"), &format!("stop-log/{path}"));
    }
    let database = if is_old_copy { "before" } else { "data" };
    put(&format!("{database}/consent.sqlite"), "data/consent.sqlite");
    let key = std::fs::read_to_string(made.join("data/signing-key")).expect("the key");
    let line = |word: &str| format!("-----{word} {} KEY-----", "PRIVATE");
    let key = format!("{}\n{key}{}\n", line("BEGIN"), line("END"));
    std::fs::write(files.place.join("data/signing-key.pem"), key).expect("the key");
    files
}

#[test]
fn what_0_2_1_wrote_means_the_same_after_the_update() {
    for is_old_copy in [false, true] {
        let files = files("update", is_old_copy);
        let ahead = i64::try_from(TIME).expect("a time") - i64::try_from(now(0)).expect("a time");
        let mut server = Server::on(files, ahead + 60_000);
        let check = |server: &Server| {
            for (call, record, transcribe) in [
                (NO, "refused", "source-refused"),
                (WITHDRAWN, "withdrawn", "source-withdrawn"),
                (DELETED, "deleted", "deleted"),
                (DISPUTED, "disputed", "disputed"),
                (ERASED, "disputed", "disputed"),
            ] {
                let whys = [server.why(call, "record"), server.why(call, "transcribe")];
                assert_eq!(whys[0], [record], "{call} {is_old_copy}");
                assert!(whys[1].iter().any(|why| why == transcribe), "{call} {:?}", whys[1]);
            }
            for purpose in ["record", "transcribe"] {
                assert!(server.is_yes(YES, purpose), "{purpose}");
            }
        };
        check(&server);
        // The old copy does not know that the call to delete was over, so that takes a day.
        server.advance(DAY);
        server.restart(|_| ());
        check(&server);

        // The deletion that 0.2.1 only marked is done, with a receipt.
        let found = receipts(&server, "reference", REFERENCE);
        let purposes: Vec<_> = found.iter().map(|one| &one["receipt"]["purpose"]).collect();
        assert_eq!(purposes, ["record", "transcribe"]);
        let erased = server.send("customers", "DELETE", "/v1/people/per_jane", &Value::Null);
        assert_eq!(erased, Err((404, "unknown-person".to_owned())));

        // Whoever took the recording back can agree again, to the text too.
        server.press(WITHDRAWN, 0, &json!({"record": true, "transcribe": true})).expect("filed");
        assert!(server.is_yes(WITHDRAWN, "record") && server.is_yes(WITHDRAWN, "transcribe"));

        // The contact is known, and still has to be a week old.
        for (days, is_good) in [(0, false), (8, true)] {
            server.advance(days * DAY);
            let call = server.call(Some("per_john"), "+12025550123");
            let asked = server.confirm(&call, &json!({"party": 0, "link": true}));
            assert_eq!(asked.is_ok(), is_good, "{asked:?}");
        }
        let sent = server.phones.0.lock().expect("the messages").pop().expect("a message");
        assert_eq!(sent.contact, "+12025550123");

        server.stop();
        let (data, stop_log) =
            (server.files.place.join("data"), server.files.place.join("stop-log"));
        verify(&data, Some(&stop_log), None).expect("a good journal");
    }
}
