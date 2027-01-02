// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Databases and stop logs that released versions made, and what this version makes of them.
//! Whoever is in `made-by-0.2.1`, `made-by-0.3.1`, `made-by-0.3.3`, `made-by-0.4.1` and `made-by-0.4.3` is invented, and their keys
//! are used nowhere else. The one of 0.3.3 is for the random sequences of `restore.rs`.
//!
//! In `made-by-0.2.1` six calls came in. Everybody said yes to `record` and `transcribe`, but in
//! the second call only to `transcribe`. `before/consent.sqlite` is a copy from then. After it the
//! third took back `record`, the fourth had the call deleted, the fifth was disputed for this call,
//! and the sixth for all calls of a person who was erased then.
//!
//! In `made-by-0.3.1` are the calls that `calls.json` names, with what 0.3.1 answered to each
//! question about them.
//!
//! In `made-by-0.4.1` are the calls that `calls.json` names, each with a yes to `record`.
//! `before/consent.sqlite` is a copy from then, with one of them on hold. After it John and Jane sent
//! STOP and Jane got another number, two calls were deleted, of which one names a recorder, Mary was
//! erased, and the first call was disputed. Then 0.4.1 was asked about each call.
//! `made-by-0.4.1-text` has two calls: one with a yes to a transcript alone, and one with a yes to both.
//! In `made-by-0.4.3` John and Jane each agreed to the recording of all their calls, and five days later, in a
//! second call, to a summary of it. A copy from just before that was put back then, so 0.4.3 filed a no in
//! the place of each. John disputed what he said in all his calls. `calls.json` names the two second calls.
//! The last checkpoint is not in these files, as in the older ones: a search for secrets takes a signed
//! text for one.

mod common;

use std::os::unix::process::ExitStatusExt as _;
use std::path::Path;
use std::process::Stdio;

use common::{DAY, Files, MINUTE, Server, ms, now, receipts};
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
    if made.join("stop-log/repeated.log").exists() {
        put("stop-log/repeated.log", "stop-log/repeated.log");
    } else {
        std::fs::remove_file(files.place.join("stop-log/repeated.log")).expect("removed");
    }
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
fn verify_reads_an_older_database_and_stop_log_before_the_update() {
    for (version, number) in [("0.2.1", 2), ("0.3.1", 3), ("0.4.1", 4)] {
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
    for (version, number) in [("0.2.1", 2), ("0.3.1", 3), ("0.4.1", 4)] {
        let files = files("update-crash", version, "data");
        let before = format(&files);
        assert_eq!(before.0, number);
        if version == "0.4.1" {
            // John agreed to a transcript of all his calls and not to the recording.
            let path = files.place.join("data/consent.sqlite");
            let database = rusqlite::Connection::open(path).expect("the database");
            let sql =
                "UPDATE record SET session = NULL, person = 'per_john', purpose = 'transcribe'
                WHERE seq = (SELECT min(seq) FROM record)";
            assert_eq!(database.execute(sql, []).expect("changed"), 1);
            // Somebody else has the number of a STOP.
            let sql = "INSERT INTO contact (id, person, kind, search, since, confirmed, stopped)
                SELECT 'con_other', 'per_other', kind, search, since, confirmed, 0
                FROM contact WHERE stopped LIMIT 1";
            assert_eq!(database.execute(sql, []).expect("added"), 1);
        }
        // Whoever looks at a copy before the update hears the same.
        let tells = |files: &Files| {
            let mut verify = std::process::Command::new(env!("CARGO_BIN_EXE_consent-server"));
            let looked = verify.arg("verify").arg("--data").arg(files.place.join("data")).output();
            let looked = looked.expect("the program runs");
            assert!(looked.status.success(), "{looked:?}");
            String::from_utf8_lossy(&looked.stderr).contains("1 people agreed to a transcript")
        };
        assert_eq!(tells(&files), version == "0.4.1");
        let mut server = files.serve_with(env!("CARGO_BIN_EXE_consent-server"));
        server.env("CONSENT_SERVER_TEST_CRASH", "in-upgrade").stderr(Stdio::piped());
        let ended = server.output().expect("the program runs");
        assert_eq!(ended.status.signal(), Some(6), "{version}: it was to end in the update");
        // The recorder of a deleted call is not known from before, so staff have to hear of it.
        let log = String::from_utf8_lossy(&ended.stderr);
        if version == "0.4.1" {
            assert!(log.contains("calls deleted before the update: 1."), "{log}");
            assert!(log.contains("whoever has it: 1 more contacts"), "{log}");
            assert!(log.contains(" 1 people agreed to a transcript of all their calls"), "{log}");
        } else {
            assert!(!log.contains("agreed to a transcript"), "{version}: {log}");
            assert!(!log.contains("STOP holds for a number now"), "{version}: {log}");
            assert!(!log.contains("before the update: 0."), "{version}: {log}");
        }
        assert_eq!(format(&files), before, "{version}");
        // The next start does all of it.
        let mut server = Server::on(files, 0);
        server.stop();
        assert_eq!(format(&server.files).0, 5, "{version}");
        assert!(!tells(&server.files), "{version}: after it there is nothing more to do");
    }
}

/// The files of 0.4.1 with this database, how far their time is ahead, and what `calls.json` says.
fn of_0_4_1(name: &str, database: &str) -> (Files, i64, Value) {
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/made-by-0.4.1/calls.json");
    let made = std::fs::read_to_string(made).expect("the calls");
    let made: Value = serde_json::from_str(&made).expect("JSON");
    let ahead = ahead(made["time"].as_u64().expect("a time"));
    (files(name, "0.4.1", database), ahead, made)
}

/// A yes to a transcript alone, given to 0.4.1, counts in its call, also when a copy of before or after
/// the update is restored. In a new call it needs one to the recording.
#[test]
fn a_transcript_agreed_to_before_the_update_counts_in_its_call() {
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/made-by-0.4.1-text/calls.json");
    let made: Value =
        serde_json::from_str(&std::fs::read_to_string(made).expect("the calls")).expect("JSON");
    let ahead = ahead(made["time"].as_u64().expect("a time"));
    let call = |name: &str| made["calls"][name].as_str().expect("a name");
    for restored in ["nothing", "0.5", "0.4"] {
        let files = files(&format!("update-text-{restored}"), "0.4.1-text", "data");
        let rules = files.place.join("rules.toml");
        let text = std::fs::read_to_string(&rules)
            .expect("the rules")
            .replace("version = 1", "version = 2");
        let more = "[purpose.analyze]\nabout = 'participant'\nfrom = 'transcribe'\n";
        std::fs::write(&rules, format!("{text}\n{more}")).expect("written");
        let old = files.back_up();
        let mut server = Server::on(files, ahead);
        server.advance(MINUTE);
        let check = |server: &Server| {
            let answer = server.ask(call("text"), "transcribe");
            assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &json!(true)));
            assert!(!server.is_yes(call("text"), "record"), "{restored}");
            assert!(server.is_yes(call("both"), "transcribe"), "{restored}");
            let new = server.call(None, "+12025550100");
            server.press(&new, 0, &json!({"transcribe": true})).expect("filed");
            assert_eq!(server.why(&new, "transcribe"), ["source-missing"], "{restored}");
        };
        check(&server);
        if restored == "nothing" {
            // The same for what is made from a transcript: a yes to it from before the update.
            server.press(call("text"), 0, &json!({"analyze": true})).expect("filed");
            assert_eq!(server.why(call("text"), "analyze"), ["source-missing"]);
            server.restart(|files| {
                let database = files.place.join("data/consent.sqlite");
                let database = rusqlite::Connection::open(database).expect("the database");
                let sql = "UPDATE head SET old_until = seq";
                assert!(database.execute(sql, []).expect("changed") > 0);
            });
            let answer = server.ask(call("text"), "analyze");
            assert_eq!((&answer["allow"], &answer["old_rule"]), (&json!(true), &json!(true)));
            continue;
        }
        server.stop();
        let new = server.files.back_up();
        server.restart(|_| ());
        // The copy lacks this no, and the stop log has it.
        let other = server.call(None, "+12025550101");
        server.press(&other, 0, &json!({"record": false})).expect("a no");
        server.advance(MINUTE);
        server.restart(|files| files.restore(if restored == "0.5" { &new } else { &old }));
        assert!(server.is_ready(), "{restored}: {:?}", server.not_ready());
        server.advance(MINUTE);
        check(&server);
    }
}

/// With ten days in the rules, what 0.4.3 filed in the place of a lost yes keeps its call from that time on, and
/// an open dispute about it as long as it is open, as in 0.4.3 itself. So does one about all that he said, if
/// staff find after the update that it was not him on that line.
#[test]
fn a_no_that_0_4_3_filed_in_the_place_of_a_yes_keeps_its_call_as_long() {
    let made = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/made-by-0.4.3/calls.json");
    let made: Value =
        serde_json::from_str(&std::fs::read_to_string(made).expect("the calls")).expect("JSON");
    let ahead = ahead(made["time"].as_u64().expect("a time"));
    for is_nameless in [false, true] {
        let server =
            Server::on(files(&format!("update-0.4.3-{is_nameless}"), "0.4.3", "data"), ahead);
        if is_nameless {
            let call = &made["calls"]["disputed"];
            let body = json!({"session": call, "party": 0, "about": call});
            let opened = server.post("website", "/v1/disputes", &body).expect("a dispute");
            let path =
                format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
            let body = json!({
                "by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [call],
            });
            server.post("staff", &path, &body).expect("closed");
        }
        for (days, stays) in [(6, true), (3, true), (2, false)] {
            server.advance(days * DAY);
            if !server.is_ready() {
                server.confirm_time();
            }
            for (name, is_there) in [("disputed", true), ("agreed", stays)] {
                let ask =
                    json!({"purpose": "record", "session": made["calls"][name], "used_by": "x"});
                let told = server.post("recorder", "/v1/decisions", &ask);
                assert_eq!(told.is_ok(), is_there, "{name}, {days} days later: {told:?}");
            }
        }
    }
}

/// What this format has more, and what is known of it from before, also in an older copy.
#[test]
fn what_0_4_1_wrote_gets_its_place_in_the_new_format() {
    for database in ["data", "before"] {
        let (files, ahead, made) = of_0_4_1("update-0.4.1", database);
        let (calls, answers) = (&made["calls"], &made["why"]);
        let path = files.place.join("data/consent.sqlite");
        if database == "data" {
            // 0.4 removed a contact that had ended when it was old enough. The acts still have it.
            let database = rusqlite::Connection::open(&path).expect("the database");
            let gone = database.execute("DELETE FROM contact WHERE ended IS NOT NULL", []);
            assert_eq!(gone.expect("done"), 1);
        }
        let mut server = Server::on(files, ahead);
        assert!(server.is_ready(), "{database}: {:?}", server.not_ready());
        let name = |call: &str| calls[call].as_str().expect("a name");
        let count = |sql: &str| {
            let database = rusqlite::Connection::open(&path).expect("the database");
            database.query_row(sql, [], |row| row.get::<_, u64>(0)).expect("a number")
        };
        assert_eq!(count("SELECT count(*) FROM session WHERE NOT old OR NOT is_named"), 0);
        assert_eq!(count("SELECT count(*) FROM session WHERE recorder = ''"), 0);
        assert!(count("SELECT old_until FROM head") > 0, "{database}");
        // Jane's STOP holds for the number that she has no more, and not for her new one.
        let stopped = "SELECT count(*) FROM contact WHERE stopped";
        assert_eq!(count(stopped), 2, "{database}");
        assert_eq!(count("SELECT count(*) FROM contact WHERE ended IS NULL AND NOT stopped"), 1);
        let waits = |call: &str| {
            count(&format!(
                "SELECT count(*) FROM recording WHERE deleted AND session = '{}'",
                name(call)
            ))
        };
        // Somebody has to hear of each deletion: the recorder, or staff if nobody knows one.
        let counts = ["agreed", "deleted", "nobody", "erased", "held"].map(waits);
        assert_eq!(counts, [0, 1, 1, 0, 0], "{database}");
        let gate = "SELECT count(*) FROM recording WHERE recorder = 'gate' AND deleted";
        assert_eq!(count(gate), 1, "{database}");
        let same = "SELECT count(*) FROM recording r JOIN session s ON s.id = r.session
            WHERE r.number != s.changed";
        assert_eq!(count(same), 0, "{database}");
        for (call, then) in answers.as_object().expect("the answers") {
            assert_eq!(&server.ask(name(call), "record")["reasons"], then, "{database} {call}");
        }
        server.stop();
        let (data, stop_log) =
            (server.files.place.join("data"), server.files.place.join("stop-log"));
        verify(&data, Some(&stop_log), None).expect("a good journal");
    }
}

/// The copy gets the new tables at its start, and then what the stop log says since.
#[test]
fn a_copy_of_0_4_fits_a_stop_log_that_went_on_since() {
    let (files, ahead, made) = of_0_4_1("copy-of-0.4", "data");
    let backup = files.back_up();
    let mut server = Server::on(files, ahead);
    let held = made["calls"]["held"].as_str().expect("a name");
    server.press(held, 0, &json!({"record": false})).expect("a no");
    assert!(!server.is_yes(held, "record"));
    server.restart(|files| files.restore(&backup));
    assert_eq!(format(&server.files).0, 5);
    assert!(!server.is_yes(held, "record"), "the no came after the copy");
    server.stop();
    let (data, stop_log) = (server.files.place.join("data"), server.files.place.join("stop-log"));
    verify(&data, Some(&stop_log), None).expect("nothing is behind");
}
