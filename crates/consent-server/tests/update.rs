// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Databases and stop logs that released versions made, and what this version makes of them.
//! Whoever is in `made-by-0.2.1`, `made-by-0.3.1` and `made-by-0.3.3` is invented, and their keys
//! are used nowhere else. The last one is for the random sequences of `restore.rs`.
//!
//! In `made-by-0.2.1` six calls came in. Everybody said yes to `record` and `transcribe`, but in
//! the second call only to `transcribe`. `before/consent.sqlite` is a copy from then. After it the
//! third took back `record`, the fourth had the call deleted, the fifth was disputed for this call,
//! and the sixth for all calls of a person who was erased then.
//!
//! In `made-by-0.3.1` are the calls that `calls.json` names, with what 0.3.1 answered to each
//! question about them.

mod common;

use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::Stdio;

use common::{DAY, Files, Server, ms, now, receipts};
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

/// The files of an earlier version, with tokens of this one and the database in `database`.
fn files(name: &str, version: &str, database: &str) -> Files {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let made = tests.join(format!("made-by-{version}"));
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
    // Before 0.4 there was no such file.
    std::fs::remove_file(files.place.join("stop-log/repeated.log")).expect("removed");
    put(&format!("{database}/consent.sqlite"), "data/consent.sqlite");
    let key = std::fs::read_to_string(made.join("data/signing-key")).expect("the key");
    let line = |word: &str| format!("-----{word} {} KEY-----", "PRIVATE");
    let key = format!("{}\n{key}{}\n", line("BEGIN"), line("END"));
    std::fs::write(files.place.join("data/signing-key.pem"), key).expect("the key");
    files
}

/// How far a clock is ahead that shows a minute after this time.
fn ahead(time: u64) -> i64 {
    let time = i64::try_from(time).expect("a time");
    time - i64::try_from(now(0)).expect("a time") + 60_000
}

#[test]
fn what_0_2_1_wrote_means_the_same_after_the_update() {
    for is_old_copy in [false, true] {
        let database = if is_old_copy { "before" } else { "data" };
        let mut server = Server::on(files("update", "0.2.1", database), ahead(TIME));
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

#[test]
fn what_0_3_1_wrote_means_the_same_after_the_update() {
    let files = files("update-0.3.1", "0.3.1", "data");
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/made-by-0.3.1/calls.json");
    let made = std::fs::read_to_string(made).expect("the calls");
    let made: Value = serde_json::from_str(&made).expect("JSON");
    let path = files.place.join("data/consent.sqlite");
    let mut server = Server::on(files, ahead(made["time"].as_u64().expect("a time")));
    // What a yes of then had replaced stays replaced, so each of them is marked.
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql = "SELECT count(*), sum(old IS 1) FROM record";
    let (all, old): (u64, u64) =
        database.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?))).expect("the records");
    assert!(all > 0 && old == all, "{old} of {all}");
    drop(database);
    let calls = made["calls"].as_object().expect("the calls");
    let call = |name: &str| calls[name]["session"].as_str().expect("a name");
    for _ in 0..2 {
        for (name, about) in calls {
            for purpose in ["record", "train"] {
                let answer = server.ask(call(name), purpose);
                // Since 0.3.2 an open dispute is the reason for each purpose.
                let then = if name == "disputed" { "record" } else { purpose };
                let (now, then) = (&answer["reasons"], &about[then]);
                assert_eq!(now, then, "{name} {purpose}");
            }
        }
        server.restart(|_| ());
    }

    // Since when it is on hold is found too.
    let holds = server.get("staff", "/v1/holds");
    assert_eq!(holds["count"], 2, "{holds}");
    let hold = holds["holds"].as_array().expect("a list").iter().find(|one| one["kind"] == "hold");
    let hold = hold.expect("a hold");
    assert_eq!((&hold["reason"], &hold["session"]), (&json!("billing"), &json!(call("held"))));
    let since = made["on_hold_since"].as_u64().expect("a time");
    assert!((since..since + 10_000).contains(&ms(&hold["since"])), "{since} {hold}");

    // His yes of 0.3.1 does not say on which of the two lines he was asked. He can say it now.
    server.john_confirms(call("two-lines"), &json!({"party": 0, "link": true}));
    assert_eq!(server.why(call("two-lines"), "train"), ["not-linked"]);
    server.john_confirms(call("two-lines"), &json!({"party": 2, "link": true}));
    assert!(server.is_yes(call("two-lines"), "train"));
    // In a call that was going on at the update, somebody leaves.
    let path = format!("/v1/sessions/{}/parties/2/left", call("somebody-joined"));
    server.post("switchboard", &path, &json!({})).expect("known");
    assert!(server.is_yes(call("somebody-joined"), "record"));

    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    verify(&data, Some(&stop_log), None).expect("a good journal");
}

/// Whoever makes the backup before the update can look at it with the new program.
#[test]
fn verify_reads_a_database_and_a_stop_log_of_0_3_before_the_update() {
    for (version, number) in [("0.2.1", 2), ("0.3.1", 3)] {
        let files = files("verify-before", version, "data");
        let before = format(&files);
        let (data, stop_log) = (files.place.join("data"), files.place.join("stop-log"));
        verify(&data, Some(&stop_log), None).expect(version);
        assert_eq!(before.0, number);
        assert_eq!(format(&files), before, "{version}: it only reads");

        // It does compare them: this stop log lacks the last acts.
        let log = stop_log.join("stops.log");
        let text = std::fs::read(&log).expect("the stop log");
        std::fs::write(&log, &text[..text.len() / 2]).expect("cut");
        assert!(verify(&data, Some(&stop_log), None).is_err(), "{version}");
    }
}

/// The number of the format, and the tables with their columns.
fn format(files: &Files) -> (i32, Vec<String>) {
    let path = files.place.join("data/consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let number = database.pragma_query_value(None, "user_version", |row| row.get(0));
    let sql = "SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name";
    let mut tables = database.prepare(sql).expect("the tables");
    let tables = tables.query_map([], |row| row.get(0)).expect("the tables");
    (number.expect("a number"), tables.collect::<Result<_, _>>().expect("the tables"))
}

/// A place is looked for only in the journal that goes on.
#[test]
fn a_place_from_before_a_restore_of_0_3_is_in_no_other_copy() {
    let files = files("restored-before", "0.3.1", "data");
    let path = files.place.join("data/consent.sqlite");
    let count = |which: &str| {
        let database = rusqlite::Connection::open(&path).expect("the database");
        let sql = format!("SELECT count(*) FROM epoch WHERE {which}");
        database.query_row(&sql, [], |row| row.get::<_, u64>(0)).expect("a number")
    };
    let database = rusqlite::Connection::open(&path).expect("the database");
    let sql = "UPDATE epoch SET since = 2; INSERT INTO epoch (id, since) VALUES ('older', 0)";
    database.execute_batch(sql).expect("changed");
    let last: String = database
        .query_row("SELECT id FROM epoch WHERE since = 2", [], |row| row.get(0))
        .expect("an epoch");
    drop(database);
    let mut server = Server::on(files, 0);
    server.stop();
    // The one that goes on keeps its name: the stop log has places in it.
    assert_eq!(count(&format!("since = 2 AND id = '{last}'")), 1);
    assert_eq!((count("since = 0"), count("id = 'older'")), (1, 0));
}

/// The first start of 0.4 signs a checkpoint, and the copy is from before it.
#[test]
fn a_restore_is_found_once() {
    let files = files("found-once", "0.3.1", "data");
    let backup = files.back_up();
    let mut server = Server::on(files, 0);
    server.restart(|files| files.restore(&backup));
    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    verify(&data, Some(&stop_log), None).expect("nothing is behind");
}

#[test]
fn an_update_that_is_cut_off_leaves_the_database_as_it_was() {
    for (version, number) in [("0.2.1", 2), ("0.3.1", 3)] {
        let files = files("update-crash", version, "data");
        let before = format(&files);
        assert_eq!(before.0, number);
        let mut server = files.serve_with(env!("CARGO_BIN_EXE_consent-server"));
        server.env("CONSENT_SERVER_TEST_CRASH", "in-upgrade").stderr(Stdio::null());
        let status = server.status().expect("the program runs");
        assert_eq!(status.signal(), Some(6), "{version}: it was to end in the update");
        assert_eq!(format(&files), before, "{version}");
        // The next start does all of it.
        let mut server = Server::on(files, 0);
        server.stop();
        assert_eq!(format(&server.files).0, 4, "{version}");
    }
}
