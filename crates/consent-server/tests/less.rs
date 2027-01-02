// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The last yes says for how much: what a yes is less for reaches as far as a no in its place.

mod common;

use common::{DAY, HOUR, JOHN, JOHNS_NUMBER, MINUTE, SECOND, Server};
use serde_json::{Value, json};

const RULES: &str = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.transcribe]
about = 'participant'
[purpose.share]
about = 'person'
level = 0
allow_weak = true
text = 'share this recording'
[purpose.train]
about = 'person'
level = 0
allow_weak = true
[recipient.acme]
name = 'Acme Ltd'
[recipient.globex]
name = 'Globex Ltd'
";

fn start(name: &str) -> Server {
    let server = Server::plain(name, RULES);
    server.john_is_known();
    server
}

/// A call in which it is surely John.
fn johns(server: &Server) -> String {
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    call
}

/// The first line agrees at this time, with `more` in the answer.
fn say_at(server: &Server, call: &str, at: u64, purpose: &str, more: &Value) {
    let mut body = json!({
        "party": 0, "answers": {purpose: true}, "by": "key-press", "at": common::text(at),
        "prompt": {"id": "record-en", "version": 3, "language": "en"},
    });
    body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
    server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body).expect("filed");
}

fn say(server: &Server, call: &str, purpose: &str, more: &Value) {
    say_at(server, call, server.now(), purpose, more);
}

/// Each call of now is one from before the update, and so is each yes. A transcript needed no yes to the
/// recording then.
fn as_before_the_update(server: &Server) {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql = "UPDATE session SET old = 1; UPDATE head SET old_until = seq;";
    database.execute_batch(sql).expect("written");
}

/// Whether there is a yes, by the decision and by the intervals, which have to say the same.
fn is_yes(server: &Server, call: &str, purpose: &str, to: Option<&str>, detail: &str) -> bool {
    let mut asked = json!({"purpose": purpose, "detail": detail});
    if let Some(to) = to {
        asked["recipient"] = to.into();
    }
    let agreed = server.post("recorder", &format!("/v1/sessions/{call}/agreed"), &asked);
    let agreed = agreed.expect("told");
    let is_open = |one: &Value| one["until"].is_null();
    let is_agreed = agreed["intervals"].as_array().expect("some").iter().any(is_open);
    (asked["session"], asked["used_by"]) = (call.into(), "test".into());
    let decision = server.post("recorder", "/v1/decisions", &asked).expect("told");
    assert_eq!(decision["allow"], is_agreed, "{purpose} {detail}: {decision} {agreed}");
    is_agreed
}

#[test]
fn the_last_yes_says_for_how_much_in_this_call_and_in_all() {
    for (first, second) in [("all", "this"), ("this", "all"), ("all", "all"), ("this", "this")] {
        for purpose in ["record", "train"] {
            let server = start(&format!("less-{purpose}-{first}-{second}"));
            let before = johns(&server);
            server.advance(MINUTE);
            let call = johns(&server);
            say(
                &server,
                if first == "all" { &before } else { &call },
                purpose,
                &json!({"scope": first}),
            );
            server.advance(MINUTE);
            assert!(is_yes(&server, &call, purpose, None, "full"));
            say(&server, &call, purpose, &json!({"scope": second, "detail": "summary"}));
            server.advance(MINUTE);
            assert!(!is_yes(&server, &call, purpose, None, "full"), "{purpose} {first} {second}");
            assert!(is_yes(&server, &call, purpose, None, "summary"));
            // The call from before it goes on as it was.
            assert_eq!(is_yes(&server, &before, purpose, None, "full"), first == "all");
            say(&server, &call, purpose, &json!({"scope": first}));
            server.advance(MINUTE);
            assert!(is_yes(&server, &call, purpose, None, "full"));
        }
    }
}

#[test]
fn a_yes_for_less_without_a_recipient_is_about_each_of_them() {
    let server = start("less-recipient");
    let (acme, globex) = (json!({"recipient": "acme"}), json!({"recipient": "globex"}));
    let shares = |call: &str, to| is_yes(&server, call, "share", Some(to), "full");
    let call = johns(&server);
    say(&server, &call, "share", &acme);
    say(&server, &call, "share", &globex);
    server.advance(MINUTE);
    say(&server, &call, "share", &json!({"recipient": "acme", "detail": "summary"}));
    server.advance(MINUTE);
    assert_eq!((shares(&call, "acme"), shares(&call, "globex")), (false, true));
    say(&server, &call, "share", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    assert!(!shares(&call, "globex"), "a summary for each");
    // The same for an end that is sooner.
    let call = johns(&server);
    say(&server, &call, "share", &acme);
    server.advance(MINUTE);
    say(&server, &call, "share", &json!({"days": 1}));
    server.advance(MINUTE);
    assert!(shares(&call, "acme"));
    server.advance(2 * DAY);
    assert!(!shares(&call, "acme"), "a day for each");
}

#[test]
fn a_line_that_gets_its_name_later_has_said_for_how_much() {
    let server = start("less-named-later");
    let first = johns(&server);
    say(&server, &first, "train", &json!({"scope": "all"}));
    server.advance(HOUR);
    let call = server.call(None, JOHNS_NUMBER);
    say(&server, &call, "train", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    assert!(!is_yes(&server, &call, "train", None, "full"));
}

/// A clock can be ahead by nine seconds. Then the yes for more has the later time, and came first.
#[test]
fn a_yes_for_more_by_a_clock_that_is_ahead_does_not_end_a_later_one_for_less() {
    let server = start("less-clock-ahead");
    let ms = 9 * u64::try_from(SECOND).expect("a number");
    let call = johns(&server);
    say_at(&server, &call, server.now() + ms, "record", &json!({"scope": "all"}));
    server.advance(5 * SECOND);
    say(&server, &call, "record", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    assert!(!is_yes(&server, &call, "record", None, "full"));
    assert!(is_yes(&server, &call, "record", None, "summary"));
}

/// The yes for all calls was said first, and came last.
#[test]
fn the_last_yes_is_the_one_that_was_said_last() {
    for late in [0, 5] {
        let server = start(&format!("less-order-{late}"));
        let call = johns(&server);
        server.advance(MINUTE);
        let at = server.now();
        let ms = late * u64::try_from(SECOND).expect("a number");
        say_at(&server, &call, at + ms, "record", &json!({"detail": "summary"}));
        say_at(&server, &call, at, "record", &json!({"scope": "all"}));
        server.advance(MINUTE);
        assert!(!is_yes(&server, &call, "record", None, "full"), "{late}");
        let later = johns(&server);
        assert!(is_yes(&server, &later, "record", None, "full"), "{late}");
    }
}

/// Each was said five seconds before the summary, and came after it.
#[test]
fn a_yes_that_comes_late_is_limited_for_the_same_recipient_only() {
    let server = start("less-order-recipient");
    let seconds = 5 * u64::try_from(SECOND).expect("a number");
    for (of_less, of_more, is_whole) in [
        (Some("acme"), Some("acme"), false),
        (None, Some("acme"), false),
        (Some("acme"), None, false),
        (Some("acme"), Some("globex"), true),
    ] {
        let to = |to: Option<&str>| to.map_or(json!({}), |to| json!({"recipient": to}));
        let call = johns(&server);
        let at = server.now();
        let mut less = to(of_less);
        less["detail"] = "summary".into();
        say_at(&server, &call, at + seconds, "share", &less);
        let mut more = to(of_more);
        more["scope"] = "all".into();
        say_at(&server, &call, at, "share", &more);
        server.advance(MINUTE);
        let is_agreed = is_yes(&server, &call, "share", of_more, "full");
        assert_eq!(is_agreed, is_whole, "{of_less:?} {of_more:?}");
        // A person gets three messages in an hour.
        server.advance(HOUR);
    }
}

/// Nobody has shown that it is John on this line, but his phone agreed to this for the call.
#[test]
fn a_yes_for_less_reaches_a_line_with_the_name_that_nobody_proved() {
    let server =
        Server::plain("less-not-proved", &RULES.replace("level = 0\nallow_weak = true\n", ""));
    server.john_is_known();
    let sure = johns(&server);
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    server.john_confirms(&call, &json!({"party": 0, "items": [{"purpose": "train"}]}));
    server.advance(MINUTE);
    assert!(is_yes(&server, &call, "train", None, "full"));
    let less = json!([{"purpose": "train", "scope": "all", "detail": "summary"}]);
    server.john_confirms(&sure, &json!({"party": 0, "items": less}));
    server.advance(MINUTE);
    assert!(!is_yes(&server, &call, "train", None, "full"));
}

/// The rule for the recording asks for a proof that a key press has not.
#[test]
fn a_yes_to_the_source_that_is_too_weak_says_for_how_much_too() {
    for less in [json!({"detail": "summary"}), json!({"days": 1})] {
        let rules = RULES.replace("about = 'participant'", "about = 'participant'\nlevel = 2");
        let server = Server::plain("less-weak-source", &rules);
        server.john_is_known();
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        let items = json!([{"purpose": "record"}, {"purpose": "transcribe"}]);
        server.john_confirms(&call, &json!({"party": 0, "link": true, "items": items}));
        server.advance(MINUTE);
        assert!(is_yes(&server, &call, "transcribe", None, "full"));
        say(&server, &call, "record", &less);
        server.advance(2 * DAY);
        assert!(!is_yes(&server, &call, "transcribe", None, "full"), "{less}");
    }
}

/// The copy has only the yes for more.
#[test]
fn a_yes_for_less_that_a_restore_lost_ends_each_one_for_more_that_it_reached() {
    let acme = json!({"scope": "all", "recipient": "acme"});
    for (name, purpose, to, more, less) in [
        ("this-after-all", "record", None, json!({"scope": "all"}), json!({"detail": "summary"})),
        ("all-after-this", "record", None, json!({}), json!({"scope": "all", "detail": "summary"})),
        ("day-after-all", "record", None, json!({"scope": "all"}), json!({"days": 1})),
        ("no-recipient", "share", Some("acme"), acme, json!({"detail": "summary"})),
    ] {
        let mut server = start(&format!("less-lost-{name}"));
        let before = johns(&server);
        server.advance(MINUTE);
        let call = johns(&server);
        let is_all = more["scope"] == "all";
        say(&server, if is_all { &before } else { &call }, purpose, &more);
        server.advance(MINUTE);
        server.stop();
        let older = server.files.back_up();
        server.restart(|_| ());
        say(&server, &call, purpose, &less);
        server.advance(MINUTE);
        server.restart(|files| files.restore(&older));
        assert!(!is_yes(&server, &call, purpose, to, "full"), "{name}");
        // Nobody knows any more when it was said, so nothing of this call was agreed for more.
        let mut asked = json!({"purpose": purpose});
        if let Some(to) = to {
            asked["recipient"] = to.into();
        }
        let agreed = server.post("recorder", &format!("/v1/sessions/{call}/agreed"), &asked);
        assert_eq!(agreed.expect("told")["intervals"], json!([]), "{name}");
        assert_eq!(is_yes(&server, &before, purpose, to, "full"), is_all, "{name}, before");
        // The journal says once that a yes ended, and not where a no stands in the place of the lost one.
        let path = server.files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "SELECT count(*) FROM event WHERE body ->> '$.event' = 'cut-down'";
        let count: u64 = database.query_row(sql, [], |row| row.get(0)).expect("a number");
        assert_eq!(count, u64::from(less["scope"] == "all"), "{name}, the journal");
    }
}

/// Training is made from the recording, and a transcript too. John agreed to that alone, and then to a
/// recording for a summary or for a day. The copy has only the first yes.
#[test]
fn a_yes_for_less_to_a_source_reaches_what_is_made_from_it_after_a_restore_too() {
    let rules = RULES.replace("[purpose.train]", "[purpose.train]\nfrom = 'record'");
    for (purpose, less) in [
        ("train", json!({"scope": "all", "detail": "summary"})),
        ("train", json!({"detail": "summary"})),
        ("train", json!({"scope": "all", "days": 1})),
        ("transcribe", json!({"scope": "all", "detail": "summary"})),
    ] {
        let mut server = Server::plain("less-source-lost", &rules);
        server.john_is_known();
        let before = johns(&server);
        server.advance(MINUTE);
        say(&server, &before, purpose, &json!({"scope": "all"}));
        let call = johns(&server);
        if purpose == "transcribe" {
            as_before_the_update(&server);
        }
        assert!(is_yes(&server, &call, purpose, None, "full"), "{purpose} {less}");
        server.advance(MINUTE);
        let older = {
            server.stop();
            let older = server.files.back_up();
            server.restart(|_| ());
            older
        };
        say(&server, &call, "record", &less);
        server.advance(MINUTE);
        if less.get("days").is_none() {
            assert!(!is_yes(&server, &call, purpose, None, "full"), "{purpose} {less}");
        }
        server.restart(|files| files.restore(&older));
        server.advance(2 * DAY);
        assert!(!is_yes(&server, &call, purpose, None, "full"), "{purpose} {less}: restored");
        let why = if less.get("scope").is_some() { "no-record" } else { "withdrawn" };
        assert_eq!(server.why(&call, purpose), [why], "{purpose} {less}");
        assert!(is_yes(&server, &before, purpose, None, "full"), "{purpose} {less}: before it");
    }
}

/// The report of a yes to the recording for less comes late. It is no yes, and what he agreed to for
/// more is over, also if that is only made from the recording.
#[test]
fn a_refused_yes_for_less_to_a_source_ends_what_is_made_from_it() {
    let rules = RULES.replace("[purpose.train]", "[purpose.train]\nfrom = 'record'");
    for scope in ["this", "all"] {
        let server = Server::plain(&format!("less-source-refused-{scope}"), &rules);
        server.john_is_known();
        let before = johns(&server);
        server.advance(MINUTE);
        let call = johns(&server);
        say(&server, &before, "train", &json!({"scope": "all"}));
        server.advance(HOUR);
        let at = common::text(server.now() - 60_000);
        let less = json!({"detail": "summary", "at": at, "scope": scope});
        assert_eq!(refused(&server, &call, "record", &less)["code"], "late");
        assert!(!is_yes(&server, &call, "train", None, "full"), "{scope}");
        assert_eq!(server.why(&call, "train"), ["source-withdrawn"], "{scope}");
        assert!(is_yes(&server, &before, "train", None, "full"), "{scope}: before it");
        server.advance(HOUR);
        let later = johns(&server);
        assert_eq!(is_yes(&server, &later, "train", None, "full"), scope == "this");
    }
}

/// This database lacks his yes to the training, and another copy has it. So the refused yes goes into the
/// stop log for that too.
#[test]
fn a_refused_yes_for_less_to_a_source_reaches_another_copy() {
    let rules = RULES.replace("[purpose.train]", "[purpose.train]\nfrom = 'record'");
    let mut server = Server::plain("less-source-refused-copy", &rules);
    server.john_is_known();
    let call = johns(&server);
    server.stop();
    let before = server.files.back_up();
    server.restart(|_| ());
    // Something that the copy lacks, so that it is found to be older.
    let other = johns(&server);
    server.press(&other, 0, &json!({"share": false})).expect("a no");
    say(&server, &call, "train", &json!({}));
    assert!(is_yes(&server, &call, "train", None, "full"));
    server.stop();
    let after = server.files.back_up();
    server.restart(|files| files.restore(&before));
    server.advance(HOUR);
    let less = json!({"detail": "summary", "at": common::text(server.now() - 60_000)});
    assert_eq!(refused(&server, &call, "record", &less)["code"], "late");
    server.restart(|files| files.restore(&after));
    assert!(!is_yes(&server, &call, "train", None, "full"));
}

/// A line without a name agreed to all of it. Then John said in an older call that it is a summary only, in
/// all calls, and after that the line got his name. The report of his yes was good, or it was refused.
#[test]
fn a_yes_for_less_reaches_a_line_that_gets_the_name_later() {
    for (how, is_late) in [("filed", false), ("refused", false), ("filed", true), ("refused", true)]
    {
        let mut server = start(&format!("named-after-less-{how}-{is_late}"));
        let his = johns(&server);
        server.advance(MINUTE);
        let call = server.call(None, "+12025550188");
        say(&server, &call, "record", &json!({}));
        server.stop();
        let copy = server.files.back_up();
        server.restart(|_| ());
        server.advance(HOUR);
        let less = json!({"scope": "all", "detail": "summary"});
        if how == "filed" {
            say(&server, &his, "record", &less);
        } else {
            let mut late = less.clone();
            late["at"] = common::text(server.now() - 60_000).into();
            refused(&server, &his, "record", &late);
        }
        server.advance(MINUTE);
        let line = format!("/v1/sessions/{call}/parties/0");
        let name = |server: &Server| {
            server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        };
        if is_late {
            server.restart(|files| files.restore(&copy));
            assert!(is_yes(&server, &call, "record", None, "full"), "{how}, without the name");
            name(&server);
            assert!(!is_yes(&server, &call, "record", None, "full"), "{how}, named in the copy");
            continue;
        }
        name(&server);
        assert!(!is_yes(&server, &call, "record", None, "full"), "{how}");
        server.restart(|files| files.restore(&copy));
        assert!(!is_yes(&server, &call, "record", None, "full"), "{how}, in the copy");
    }
}

/// Two calls of one person can begin in the same second. A yes for all calls is for its own and later ones.
#[test]
fn a_yes_for_all_calls_reaches_none_that_began_earlier_in_the_same_second() {
    let mut server = start("same-second");
    // The next call is not the first thing in this second, and not the last one.
    let rest = 1000 - i64::try_from(server.now() % 1000).expect("less than a second");
    server.advance(rest + 100);
    let earlier = johns(&server);
    server.advance(100);
    let call = johns(&server);
    server.advance(MINUTE);
    say(&server, &call, "record", &json!({"scope": "all"}));
    server.stop();
    let copy = server.files.back_up();
    server.restart(|_| ());
    assert!(is_yes(&server, &call, "record", None, "full"));
    assert!(!is_yes(&server, &earlier, "record", None, "full"));
    server.advance(MINUTE);
    say(&server, &call, "record", &json!({"scope": "all", "detail": "summary"}));
    assert!(!is_yes(&server, &earlier, "record", None, "summary"));
    server.restart(|files| files.restore(&copy));
    for call in [&earlier, &call] {
        assert!(!is_yes(&server, call, "record", None, "full"));
    }
}

/// The call in between began before the one of the yes for less, and the yes for more was for it too.
#[test]
fn a_yes_for_less_to_all_calls_allows_no_more_in_an_earlier_one_after_a_restore() {
    let mut server = start("between");
    let first = johns(&server);
    server.advance(MINUTE);
    let between = johns(&server);
    server.advance(MINUTE);
    say(&server, &first, "record", &json!({"scope": "all"}));
    assert!(is_yes(&server, &between, "record", None, "full"));
    server.advance(MINUTE);
    let last = johns(&server);
    server.stop();
    let copy = server.files.back_up();
    server.restart(|_| ());
    server.advance(MINUTE);
    say(&server, &last, "record", &json!({"scope": "all", "detail": "summary"}));
    let whole = |server: &Server| {
        [&first, &between, &last].map(|call| is_yes(server, call, "record", None, "full"))
    };
    let before = whole(&server);
    assert!(!before[2]);
    server.restart(|files| files.restore(&copy));
    assert_eq!(whole(&server), before);
}

/// The report names the line of a program, and can only mean the one who agreed to the training.
#[test]
fn a_refused_yes_for_less_of_a_program_reaches_what_is_made_from_its_purpose() {
    let rules = RULES.replace("[purpose.train]", "[purpose.train]\nfrom = 'record'");
    let server = Server::plain("less-source-program", &rules);
    server.john_is_known();
    let call = johns(&server);
    say(&server, &call, "train", &json!({}));
    server.advance(MINUTE);
    assert!(is_yes(&server, &call, "train", None, "full"));
    let less = json!({"party": 1, "detail": "summary"});
    assert_eq!(refused(&server, &call, "record", &less)["code"], "not-a-person");
    assert!(!is_yes(&server, &call, "train", None, "full"));
}

/// The clock was ahead when he agreed to less. Staff confirm the right one, and what that yes limited
/// does not go on: what is made from its purpose, and the same for one recipient. Without it that does.
#[test]
fn a_yes_for_less_by_a_clock_that_was_ahead_lets_nothing_go_on() {
    let from = |purpose: &str| format!("[purpose.{purpose}]\nfrom = 'record'");
    let rules = RULES.replace("[purpose.train]", &from("train"));
    let rules = rules.replace("[purpose.share]", &from("share"));
    for (less, more, to) in [
        ("record", "train", None),
        ("record", "share", Some("acme")),
        ("share", "share", Some("acme")),
    ] {
        for (is_less, is_restored) in [(false, false), (true, false), (true, true)] {
            let name = format!("less-ahead-{less}-{more}-{is_less}-{is_restored}");
            let mut server = Server::plain(&name, &rules);
            server.john_is_known();
            let mut whole = json!({"scope": "all"});
            if let Some(to) = to {
                whole["recipient"] = to.into();
            }
            say(&server, &johns(&server), more, &whole);
            server.advance(3 * HOUR);
            server.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
            server.stop();
            let older = server.files.back_up();
            server.restart(|_| ());
            let call = johns(&server);
            if is_less {
                say(&server, &call, less, &json!({"scope": "all", "detail": "summary"}));
            }
            server.advance(MINUTE - 3 * HOUR);
            assert!(!server.is_ready());
            let body = json!({"by": "A. Clerk", "reason": "the clock is right"});
            server.post("staff", "/v1/release", &body).expect("the server opens");
            // This call began later than that yes was said, and by the clock of then it did not.
            server.advance(MINUTE);
            let soon = johns(&server);
            assert_eq!(is_yes(&server, &soon, more, to, "full"), !is_less, "{name}: soon");
            if is_less && to.is_none() {
                assert_eq!(server.why(&soon, more), ["no-record"], "{name}");
            }
            server.advance(5 * HOUR);
            if is_restored {
                server.restart(|files| files.restore(&older));
            }
            let next = johns(&server);
            assert_eq!(is_yes(&server, &next, more, to, "full"), !is_less, "{name}");
        }
    }
}

/// The copy has not the name either, which comes again after the restore.
#[test]
fn a_yes_for_less_that_a_restore_lost_reaches_a_name_that_comes_later() {
    let mut server = start("less-lost-named-later");
    let first = johns(&server);
    say(&server, &first, "train", &json!({"scope": "all"}));
    let call = server.call(None, JOHNS_NUMBER);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    say(&server, &call, "train", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    server.restart(|files| files.restore(&older));
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    assert!(!is_yes(&server, &call, "train", None, "full"));
    assert!(is_yes(&server, &first, "train", None, "full"));
}

/// What was said after it stands, also when the stop log is read a second time. And a no in the
/// place of a lost yes is in no stop log, so one of the person has to be filed beside it.
#[test]
fn what_is_said_after_a_restore_stands() {
    let mut server = start("less-after-a-restore");
    let first = johns(&server);
    say(&server, &first, "record", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let call = johns(&server);
    let copy = |server: &mut Server| {
        server.stop();
        let copy = server.files.back_up();
        server.restart(|_| ());
        copy
    };
    let older = copy(&mut server);
    say(&server, &call, "record", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    server.restart(|files| files.restore(&older));
    assert!(!is_yes(&server, &call, "record", None, "summary"), "it is lost");
    server.advance(MINUTE);
    say(&server, &call, "record", &json!({}));
    server.advance(MINUTE);
    assert!(is_yes(&server, &call, "record", None, "full"));
    let newer = copy(&mut server);
    server.restart(|files| files.restore(&newer));
    assert!(is_yes(&server, &call, "record", None, "full"));

    server.restart(|files| files.restore(&older));
    assert!(!is_yes(&server, &call, "record", None, "summary"));
    let path = format!("/v1/sessions/{call}/evidence");
    let no = json!({
        "party": 0, "answers": {"record": false}, "by": "key-press", "at": server.time(),
    });
    let stops = |server: &Server| {
        std::fs::read_to_string(server.files.place.join("stop-log").join("stops.log"))
            .expect("the stop log")
            .lines()
            .count()
    };
    let before = stops(&server);
    server.post("switchboard", &path, &no).expect("filed");
    assert!(stops(&server) > before);
    server.restart(|_| ());
    assert!(is_yes(&server, &first, "record", None, "full"));
}

/// He said for how much in an earlier call that still ran, while the clock was three hours ahead.
#[test]
fn what_a_yes_for_less_reached_stays_ended_when_staff_confirm_the_clock() {
    for detail in ["summary", "full"] {
        let server = start(&format!("less-clock-confirmed-{detail}"));
        let first = johns(&server);
        server.advance(MINUTE);
        let call = johns(&server);
        say(&server, &call, "record", &json!({}));
        server.advance(3 * HOUR);
        let is_whole = detail == "full";
        say(&server, &first, "record", &json!({"scope": "all", "detail": detail}));
        assert_eq!(is_yes(&server, &call, "record", None, "full"), is_whole);
        server.advance(MINUTE - 3 * HOUR);
        let body = json!({"by": "A. Clerk", "reason": "the clock is right"});
        server.post("staff", "/v1/release", &body).expect("the server opens");
        server.advance(MINUTE);
        assert_eq!(is_yes(&server, &call, "record", None, "full"), is_whole);
    }
}

/// The stop log was lost, and is written again from the copy with the no in the place of the lost yes.
#[test]
fn a_no_in_the_place_of_a_lost_yes_fits_a_new_stop_log() {
    let mut server = start("less-new-stop-log");
    let first = johns(&server);
    say(&server, &first, "record", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let call = johns(&server);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    say(&server, &call, "record", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    server.restart(|files| files.restore(&older));
    let verify = |server: &Server| {
        let place = &server.files.place;
        consent_server::verify(&place.join("data"), Some(&place.join("stop-log")), None)
            .expect("they fit");
    };
    server.stop();
    verify(&server);
    let newer = server.files.back_up();
    server.restart(|files| {
        std::fs::remove_file(files.place.join("stop-log").join("stops.log")).expect("removed");
    });
    server.release("current");
    server.advance(MINUTE);
    server.stop();
    verify(&server);
    server.restart(|files| files.restore(&newer));
    assert!(!is_yes(&server, &call, "record", None, "full"));
    assert!(is_yes(&server, &first, "record", None, "full"));
}

/// The stop log could not be read when the older copy came back, and the good one comes with the
/// release.
#[test]
fn a_yes_for_less_ends_what_it_reached_at_a_release_too() {
    let mut server = start("less-at-a-release");
    let first = johns(&server);
    say(&server, &first, "record", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let call = johns(&server);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    say(&server, &call, "record", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    let path = server.files.place.join("stop-log").join("stops.log");
    let good = std::fs::read(&path).expect("the stop log");
    server.restart(|files| {
        files.restore(&older);
        std::fs::write(&path, "1 - x y\n").expect("written");
    });
    std::fs::write(&path, &good).expect("written");
    server.release("restored");
    server.advance(MINUTE);
    assert!(is_yes(&server, &first, "record", None, "full"));
    assert!(!is_yes(&server, &call, "record", None, "full"));
}

/// This server went on with an older copy and an empty stop log, and then the other one comes back.
/// Nobody can tell which of the two came first, so what he said here before the release ends too.
#[test]
fn what_is_said_after_two_stories_came_together_counts() {
    let mut server = start("less-two-stories");
    let call = server.call(None, JOHNS_NUMBER);
    say(&server, &call, "record", &json!({}));
    server.advance(MINUTE);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    say(&server, &call, "record", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    let path = server.files.place.join("stop-log").join("stops.log");
    let theirs = std::fs::read(&path).expect("the stop log");
    server.restart(|files| {
        files.restore(&older);
        std::fs::remove_file(&path).expect("removed");
    });
    server.release("restored");
    server.advance(MINUTE);
    say(&server, &call, "record", &json!({}));
    server.advance(MINUTE);
    assert!(is_yes(&server, &call, "record", None, "full"));
    server.restart(|_| std::fs::write(&path, &theirs).expect("written"));
    server.release("restored");
    server.advance(MINUTE);
    assert!(!is_yes(&server, &call, "record", None, "full"));
    say(&server, &call, "record", &json!({}));
    server.advance(MINUTE);
    assert!(is_yes(&server, &call, "record", None, "full"));
}

/// Staff found that it was somebody else, so it was not his word.
#[test]
fn a_yes_for_less_of_somebody_else_limits_nobody() {
    let server = start("less-somebody-else");
    let first = johns(&server);
    say(&server, &first, "record", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let other = johns(&server);
    say(&server, &other, "record", &json!({"scope": "all", "detail": "summary"}));
    server.advance(MINUTE);
    let call = johns(&server);
    assert!(!is_yes(&server, &call, "record", None, "full"));
    let body = json!({"session": other, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &body).expect("opened");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let body = json!({
        "by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [other],
    });
    server.post("staff", &path, &body).expect("closed");
    assert!(is_yes(&server, &call, "record", None, "full"));
}

/// The call in which he agreed for one day is deleted. Staff find somebody else in a third call, and then
/// nobody can say who that was in the deleted one: it can have been John.
#[test]
fn a_yes_that_nobody_can_place_is_no_yes_and_still_limits() {
    let server = start("less-not-placed");
    let first = johns(&server);
    say(&server, &first, "train", &json!({"scope": "all", "days": 60}));
    server.advance(MINUTE);
    let deleted = johns(&server);
    say(&server, &deleted, "train", &json!({"scope": "all", "days": 1}));
    server.post("switchboard", &format!("/v1/sessions/{deleted}/end"), &json!({})).expect("over");
    let body = json!({"by": "A. Clerk", "reason": "asked"});
    server.post("staff", &format!("/v1/sessions/{deleted}/delete"), &body).expect("deleted");
    let same_day = johns(&server);
    assert!(is_yes(&server, &same_day, "train", None, "full"));
    server.advance(2 * DAY);
    let after = johns(&server);
    assert!(!is_yes(&server, &after, "train", None, "full"), "the day is over");
    let third = johns(&server);
    let body = json!({"session": third, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &body).expect("opened");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let body = json!({
        "by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [third],
    });
    server.post("staff", &path, &body).expect("closed");
    let asked = json!({"purpose": "train"});
    let told = server.post("recorder", &format!("/v1/sessions/{after}/agreed"), &asked);
    assert_eq!(told.expect("told")["intervals"], json!([]));
    assert!(!is_yes(&server, &after, "train", None, "full"));
}

/// Staff found that it was not Jane, and then the line gets the name of John, who had said it.
#[test]
fn a_yes_for_less_stays_with_its_line_when_the_name_was_wrong() {
    for purpose in ["train", "record"] {
        let mut server = start(&format!("less-wrong-name-{purpose}"));
        server.put("per_jane", &json!([]));
        let first = johns(&server);
        say(&server, &first, purpose, &json!({"scope": "all"}));
        server.advance(MINUTE);
        let call = server.call(Some("per_jane"), JOHNS_NUMBER);
        server.stop();
        let older = server.files.back_up();
        server.restart(|_| ());
        say(&server, &call, purpose, &json!({"detail": "summary"}));
        server.advance(MINUTE);
        let body = json!({"session": call, "party": 0});
        let dispute = server.post("website", "/v1/disputes", &body).expect("opened");
        let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
        let body = json!({"by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [call]});
        server.post("staff", &path, &body).expect("closed");
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        assert!(!is_yes(&server, &call, purpose, None, "full"), "{purpose}");
        assert!(is_yes(&server, &first, purpose, None, "full"), "{purpose}");
        // A copy from before it was said knows it from the stop log.
        server.advance(MINUTE);
        server.restart(|files| files.restore(&older));
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        assert!(!is_yes(&server, &call, purpose, None, "full"), "{purpose}, restored");
        // The line can still say that it is for more.
        server.advance(MINUTE);
        say(&server, &call, purpose, &json!({}));
        server.advance(MINUTE);
        assert!(is_yes(&server, &call, purpose, None, "full"), "{purpose}");
        assert!(is_yes(&server, &first, purpose, None, "full"), "{purpose}");
    }
}

/// The line had the name of somebody else when it said for less, and the copy lacks that. Whoever gets the
/// line later has a yes for all calls from before the restore. It counts there no more, whether the stop log
/// knows of the one for less or not, and however the wrong name went.
#[test]
fn a_line_that_had_a_wrong_name_has_no_yes_of_before_a_restore() {
    for (purpose, has_more, is_erased) in [
        ("record", false, false),
        ("record", true, false),
        ("train", false, false),
        ("train", true, false),
        ("record", false, true),
        ("train", true, true),
    ] {
        let what = format!("{purpose}-{has_more}-{is_erased}");
        let mut server = start(&format!("less-name-goes-{what}"));
        server.put("per_jane", &json!([]));
        let first = johns(&server);
        say(&server, &first, purpose, &json!({"scope": "all"}));
        server.advance(MINUTE);
        let call = server.call(Some("per_jane"), JOHNS_NUMBER);
        server.stop();
        let older = server.files.back_up();
        server.restart(|_| ());
        if has_more {
            say(&server, &call, purpose, &json!({}));
            server.advance(MINUTE);
        }
        say(&server, &call, purpose, &json!({"detail": "summary"}));
        server.advance(MINUTE);
        server.restart(|files| files.restore(&older));
        server.advance(MINUTE);
        let is_johns = |server: &Server, call: &str| {
            if is_erased {
                erase(server, "per_jane");
            } else {
                close_as_other(server, call);
            }
            let line = format!("/v1/sessions/{call}/parties/0");
            server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
            server.john_confirms(call, &json!({"party": 0, "link": true}));
        };
        is_johns(&server, &call);
        for detail in ["full", "summary"] {
            assert!(!is_yes(&server, &call, purpose, None, detail), "{what} {detail}");
        }
        let agreed = format!("/v1/sessions/{call}/agreed");
        let agreed = server.post("recorder", &agreed, &json!({"purpose": purpose})).expect("told");
        assert_eq!(agreed["intervals"], json!([]), "{what}");
        assert!(is_yes(&server, &first, purpose, None, "full"), "{what}");
        // In a call that began after it nothing is lost.
        server.advance(MINUTE);
        if is_erased {
            server.put("per_jane", &json!([]));
        }
        let later = server.call(Some("per_jane"), JOHNS_NUMBER);
        is_johns(&server, &later);
        assert!(is_yes(&server, &later, purpose, None, "full"), "{what}, later");
        // The line can say it again, and so can John in another call.
        say(&server, &call, purpose, &json!({"detail": "summary"}));
        server.advance(MINUTE);
        assert!(is_yes(&server, &call, purpose, None, "summary"), "{what}, again");
        assert!(!is_yes(&server, &call, purpose, None, "full"), "{what}, again");
        // What they say there for all calls ends the older one in each later call.
        say(&server, &call, purpose, &json!({"detail": "summary", "scope": "all"}));
        server.advance(MINUTE);
        assert!(is_yes(&server, &later, purpose, None, "summary"), "{what}, for all");
        assert!(!is_yes(&server, &later, purpose, None, "full"), "{what}, for all");
    }
}

/// John is on another line of the same call too, and said yes there. The line that gets his name had said
/// for less, and the copy lacks that.
#[test]
fn a_yes_on_another_line_of_the_call_does_not_reach_a_line_that_had_a_wrong_name() {
    let mut server = start("less-name-goes-beside");
    server.put("per_jane", &json!([]));
    let call = server.call_of(&json!([
        {"kind": "human", "number": JOHNS_NUMBER, "taken_for": "per_jane"},
        {"kind": "human", "number": JOHNS_NUMBER, "taken_for": JOHN},
    ]));
    server.john_confirms(&call, &json!({"party": 1, "link": true}));
    say(&server, &call, "train", &json!({"party": 1}));
    server.advance(MINUTE);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    say(&server, &call, "train", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    server.restart(|files| files.restore(&older));
    server.advance(MINUTE);
    close_as_other(&server, &call);
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    assert!(!is_yes(&server, &call, "train", None, "full"));
}

/// Staff find that it was somebody else in this call.
fn close_as_other(server: &Server, call: &str) {
    let body = json!({"session": call, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &body).expect("opened");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let body =
        json!({"by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [call]});
    server.post("staff", &path, &body).expect("closed");
}

/// A restore by 0.4.0 has left a mark on the yes for less, and none on the other one.
#[test]
fn a_yes_for_less_that_an_earlier_restore_ended_limits_what_it_reached() {
    let mut server = start("less-ended-before");
    let first = johns(&server);
    say(&server, &first, "record", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let call = johns(&server);
    say(&server, &call, "record", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE record SET ends_for = 1 WHERE session IS NOT NULL";
        assert_eq!(database.execute(sql, []).expect("marked"), 1);
    });
    assert!(!is_yes(&server, &call, "record", None, "full"));
    assert!(is_yes(&server, &first, "record", None, "full"));
}

/// Whoever says that they are of the staff has to show it with a login, or it is for this call alone.
#[test]
fn a_yes_for_less_of_staff_without_a_login_stays_in_its_call() {
    for has_login in [false, true] {
        let server = start(&format!("less-staff-{has_login}"));
        let contacts = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
        let staff = json!({"contacts": contacts, "staff": true});
        server.send("customers", "PUT", &format!("/v1/people/{JOHN}"), &staff).expect("on file");
        server.advance(MINUTE);
        let line = json!({"kind": "human", "taken_for": JOHN, "staff_login": has_login});
        let new = || {
            let call = server.call_of(&json!([line]));
            server.john_confirms(&call, &json!({"party": 0, "link": true}));
            say(&server, &call, "record", &json!({}));
            server.advance(MINUTE);
            call
        };
        let (call, next) = (new(), new());
        say(&server, &call, "record", &json!({"scope": "all", "detail": "summary"}));
        server.advance(MINUTE);
        assert!(!is_yes(&server, &call, "record", None, "full"), "{has_login}");
        assert_eq!(is_yes(&server, &next, "record", None, "full"), !has_login);
        erase(&server, JOHN);
        assert_eq!(is_yes(&server, &next, "record", None, "full"), !has_login, "erased");
    }
}

/// The yes that ended came last, and only from it was the order not sure.
#[test]
fn a_yes_that_a_restore_ended_makes_no_other_one_less() {
    let mut server = start("less-ended-between");
    let call = johns(&server);
    let at = server.now();
    let second = u64::try_from(SECOND).expect("a number");
    say_at(&server, &call, at + 8 * second, "share", &json!({"detail": "summary"}));
    server.advance(12 * SECOND);
    say_at(&server, &call, at + 12 * second, "share", &json!({"recipient": "acme"}));
    say_at(&server, &call, at + 6 * second, "share", &json!({"scope": "all"}));
    server.advance(MINUTE);
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE record SET ends_for = 1 WHERE session IS NULL";
        assert_eq!(database.execute(sql, []).expect("marked"), 1);
    });
    assert!(is_yes(&server, &call, "share", Some("acme"), "full"));
}

/// The last one is in the place of the one that ended, so also in that of the first one. In another
/// call it limits nothing (SRV-341), so there only its place says that the first one is over.
#[test]
fn a_yes_that_a_restore_ended_gives_its_place_to_the_next_one() {
    let mut server = start("less-ended-place");
    let contacts = json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]);
    let staff = json!({"contacts": contacts, "staff": true});
    server.send("customers", "PUT", &format!("/v1/people/{JOHN}"), &staff).expect("on file");
    let call = johns(&server);
    server.advance(MINUTE);
    let next = johns(&server);
    let mut handles = Vec::new();
    for more in [json!({"recipient": "acme"}), json!({}), json!({}), json!({"detail": "summary"})] {
        let mut more = more;
        more["scope"] = "all".into();
        server.advance(MINUTE);
        say(&server, &call, "share", &more);
        let database =
            rusqlite::Connection::open(server.files.place.join("data").join("consent.sqlite"))
                .expect("the database");
        let sql = "SELECT handle FROM record ORDER BY seq DESC LIMIT 1";
        let last = database.query_row(sql, [], |row| row.get::<_, String>(0));
        handles.push(last.expect("a record"));
    }
    server.advance(MINUTE);
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE record SET ends_for = 1 WHERE handle = ?1";
        assert_eq!(database.execute(sql, [&handles[2]]).expect("marked"), 1);
    });
    assert!(is_yes(&server, &next, "share", Some("acme"), "full"));
    assert!(is_yes(&server, &next, "share", None, "summary"));
    assert!(!is_yes(&server, &next, "share", None, "full"));
}

fn erase(server: &Server, person: &str) {
    server
        .send("customers", "DELETE", &format!("/v1/people/{person}"), &Value::Null)
        .expect("erased");
}

/// What was recorded after "a summary" stays without a yes to the whole when nobody knows any more
/// who said that. A yes for as much as before ends nothing.
#[test]
fn what_a_person_agreed_to_for_less_stays_with_the_line_when_they_are_erased() {
    for detail in ["summary", "full"] {
        let mut server = start(&format!("less-erased-{detail}"));
        let earlier = johns(&server);
        say(&server, &earlier, "record", &json!({}));
        server.advance(MINUTE);
        let call = johns(&server);
        server.stop();
        let older = server.files.back_up();
        server.restart(|_| ());
        say(&server, &call, "record", &json!({"days": 60}));
        server.advance(HOUR);
        // The switchboard reports it five seconds later.
        let said = server.now() - 5 * u64::try_from(SECOND).expect("a number");
        let less = json!({"scope": "all", "days": 60, "detail": detail});
        say_at(&server, &call, said, "record", &less);
        server.advance(HOUR);
        let last = || {
            let asked = json!({"purpose": "record", "detail": "full"});
            let agreed = server.post("recorder", &format!("/v1/sessions/{call}/agreed"), &asked);
            let agreed = agreed.expect("told");
            let intervals = agreed["intervals"].as_array().expect("some").clone();
            assert_eq!(intervals.len(), 1, "{agreed}");
            intervals[0]["until"].as_str().map(ToOwned::to_owned)
        };
        // The texts have one form, so their order is that of the times.
        let is_near =
            |until: Option<String>| until.is_some_and(|until| until < common::text(said + 2_000));
        assert_eq!(is_near(last()), detail == "summary");
        erase(&server, JOHN);
        assert_eq!(is_near(last()), detail == "summary", "{detail}, erased");
        assert!(is_yes(&server, &earlier, "record", None, "full"), "it began before that");
        // A copy from before both has neither the yes nor what ended it.
        server.restart(|files| files.restore(&older));
        let path = server.files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "SELECT count(*) FROM objection";
        let count: u64 = database.query_row(sql, [], |row| row.get(0)).expect("a number");
        assert_eq!(count, 0, "he objected to nothing, so his line does not either");
        assert!(!is_yes(&server, &call, "record", None, "full"));
    }
}

/// It was said in the name of Jane, and she is erased.
#[test]
fn what_somebody_else_said_for_less_stays_with_the_line_when_the_person_is_erased() {
    let server = start("less-erased-other");
    server.put("per_jane", &json!([]));
    let first = johns(&server);
    say(&server, &first, "train", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let call = server.call(Some("per_jane"), JOHNS_NUMBER);
    say(&server, &call, "train", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    let body = json!({"session": call, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &body).expect("opened");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let body =
        json!({"by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [call]});
    server.post("staff", &path, &body).expect("closed");
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    erase(&server, "per_jane");
    assert!(!is_yes(&server, &call, "train", None, "full"));
    assert!(is_yes(&server, &first, "train", None, "full"));
}

/// Jane is in the same call. Her yes, and for how much, stay as they are.
#[test]
fn the_erasure_of_one_person_leaves_what_another_one_said() {
    let server = start("less-erased-one");
    server.put("per_jane", &json!([]));
    let line = |person: &str| json!({"kind": "human", "taken_for": person});
    let call = server.call_of(&json!([line(JOHN), line("per_jane")]));
    let say = |party: usize, detail: &str| {
        let body = json!({
            "party": party, "answers": {"record": true}, "by": "key-press", "at": server.time(),
            "prompt": {"id": "record-en", "version": 3, "language": "en"}, "detail": detail,
        });
        server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body).expect("filed");
        server.advance(MINUTE);
    };
    let theirs = |detail: &str| {
        let asked =
            json!({"purpose": "record", "detail": detail, "session": call, "used_by": "test"});
        let no = server.post("recorder", "/v1/decisions", &asked).expect("told");
        no["reasons"].as_array().map_or_else(Vec::new, |reasons| {
            reasons.iter().map(|one| one["party"].as_u64().expect("a line")).collect()
        })
    };
    say(0, "full");
    say(1, "full");
    assert_eq!(theirs("full"), [] as [u64; 0]);
    say(1, "summary");
    for is_erased in [false, true] {
        if is_erased {
            erase(&server, JOHN);
        }
        assert_eq!(theirs("full"), [1], "{is_erased}");
        assert_eq!(theirs("summary"), [] as [u64; 0], "{is_erased}");
    }
}

/// The copy has the summary and not the closing. It says the same as before, and is no no.
#[test]
fn a_copy_that_has_the_yes_for_less_keeps_it_when_the_name_goes() {
    let mut server = start("less-closed-later");
    server.put("per_jane", &json!([]));
    let call = server.call(Some("per_jane"), JOHNS_NUMBER);
    say(&server, &call, "record", &json!({"detail": "summary"}));
    server.advance(MINUTE);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    let body = json!({"session": call, "party": 0});
    let dispute = server.post("website", "/v1/disputes", &body).expect("opened");
    let path = format!("/v1/disputes/{}/close", dispute["dispute"].as_str().expect("a name"));
    let body =
        json!({"by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": [call]});
    server.post("staff", &path, &body).expect("closed");
    for stage in ["closed", "restored"] {
        assert!(is_yes(&server, &call, "record", None, "summary"), "{stage}");
        assert!(!is_yes(&server, &call, "record", None, "full"), "{stage}");
        server.restart(|files| files.restore(&older));
    }
}

/// Where one is enough. John took it back for all calls, agreed to all of it, and then only to a
/// summary: for the whole his no is still there, and what the clerk says is not enough.
#[test]
fn a_no_ends_only_as_far_as_the_last_yes_goes_where_one_is_enough() {
    let rules =
        RULES.replacen("about = 'participant'", "about = 'participant'\nparties = 'one'", 1);
    for (first, second) in [("all", "this"), ("this", "all"), ("all", "all"), ("this", "this")] {
        let server = Server::plain(&format!("less-one-{first}-{second}"), &rules);
        server.john_is_known();
        let line = |person: Option<&str>| json!({"kind": "human", "taken_for": person});
        let call = server.call_of(&json!([line(Some(JOHN)), line(None)]));
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        let say = |party: usize, is_yes: bool, more: &Value| {
            let mut body = json!({
                "party": party, "answers": {"record": is_yes}, "by": "key-press",
                "at": server.time(),
                "prompt": {"id": "record-en", "version": 3, "language": "en"},
            });
            body.as_object_mut().expect("one").extend(more.as_object().expect("one").clone());
            let path = format!("/v1/sessions/{call}/evidence");
            server.post("switchboard", &path, &body).expect("filed");
            server.advance(MINUTE);
        };
        say(0, false, &json!({"scope": "all"}));
        say(1, true, &json!({}));
        assert!(!is_yes(&server, &call, "record", None, "full"), "{first} {second}");
        say(0, true, &json!({"scope": first}));
        assert!(is_yes(&server, &call, "record", None, "full"), "{first} {second}");
        say(0, true, &json!({"scope": second, "detail": "summary"}));
        assert!(!is_yes(&server, &call, "record", None, "full"), "{first} {second}");
        assert!(is_yes(&server, &call, "record", None, "summary"), "{first} {second}");
    }
}

/// The one to Globex has nothing to do with the summary for Acme, also if it was said before it and
/// came last. What was said to Acme after the summary goes on.
#[test]
fn a_late_yes_for_another_recipient_makes_no_other_one_less() {
    let server = start("less-late-other");
    let call = johns(&server);
    let at = server.now();
    let second = u64::try_from(SECOND).expect("a number");
    let acme = json!({"recipient": "acme"});
    say_at(
        &server,
        &call,
        at + 8 * second,
        "share",
        &json!({"recipient": "acme", "detail": "summary"}),
    );
    server.advance(12 * SECOND);
    say_at(&server, &call, at + 12 * second, "share", &acme);
    say_at(&server, &call, at + 6 * second, "share", &json!({"recipient": "globex"}));
    server.advance(MINUTE);
    for to in ["acme", "globex"] {
        assert!(is_yes(&server, &call, "share", Some(to), "full"), "{to}");
    }
}

/// The recording for less was for Acme, and the transcript is for nobody by name.
#[test]
fn a_yes_to_the_source_for_less_for_one_recipient_limits_what_is_made_for_nobody_by_name() {
    let less = ("record", json!({"recipient": "acme", "detail": "summary"}));
    let whole = ("transcribe", json!({}));
    for (at, said) in [[&less, &whole], [&whole, &less]].into_iter().enumerate() {
        let server = start(&format!("less-source-recipient-{at}"));
        let call = johns(&server);
        for (purpose, more) in said {
            say(&server, &call, purpose, more);
            server.advance(MINUTE);
        }
        as_before_the_update(&server);
        assert!(!is_yes(&server, &call, "transcribe", None, "full"), "{said:?}");
        assert!(is_yes(&server, &call, "transcribe", None, "summary"), "{said:?}");
    }
}

/// He said it where it was surely him. Nobody has shown that it is John here, so his yes for all his
/// calls is none for the recording.
#[test]
fn a_yes_to_the_source_for_less_for_all_calls_limits_a_line_that_is_not_surely_theirs() {
    let less = ("record", json!({"scope": "all", "detail": "summary"}));
    let whole = ("transcribe", json!({}));
    for (at, said) in [[&less, &whole], [&whole, &less]].into_iter().enumerate() {
        let server = start(&format!("less-source-claimed-{at}"));
        let sure = johns(&server);
        server.advance(MINUTE);
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        for (purpose, more) in said {
            let place = if *purpose == "record" { &sure } else { &call };
            say(&server, place, purpose, more);
            server.advance(MINUTE);
        }
        as_before_the_update(&server);
        assert!(!is_yes(&server, &call, "transcribe", None, "full"), "{said:?}");
        assert!(is_yes(&server, &call, "transcribe", None, "summary"), "{said:?}");
    }
}

/// All of the recording for nobody by name is no yes for Acme, so it takes nothing back that was
/// said for Acme. It does take back what was said for nobody by name.
#[test]
fn a_yes_to_the_source_for_more_takes_back_only_what_was_said_for_the_same_recipient() {
    let acme = json!({"recipient": "acme"});
    for (less, is_taken_back) in [
        (json!({"recipient": "acme", "detail": "summary"}), false),
        (json!({"detail": "summary"}), true),
    ] {
        let server = start(&format!("less-source-back-{is_taken_back}"));
        let call = johns(&server);
        for (purpose, more) in [("record", &less), ("record", &json!({})), ("transcribe", &acme)] {
            say(&server, &call, purpose, more);
            server.advance(MINUTE);
        }
        let is_whole = is_yes(&server, &call, "transcribe", Some("acme"), "full");
        assert_eq!(is_whole, is_taken_back, "{less}");
        assert!(is_yes(&server, &call, "transcribe", Some("acme"), "summary"), "{less}");
    }
}

/// The no came from another call, and only then it was known who is on this line. Nobody can tell
/// which of the two he said later, so the summary limits the transcript too, whatever else he said
/// to the transcript with it or right after it.
#[test]
fn a_yes_to_the_source_for_less_that_came_right_after_a_no_still_limits() {
    let record = json!({"record": true});
    let transcribe = json!({"transcribe": true});
    let both = json!({"record": true, "transcribe": true});
    let courses =
        [vec![&record], vec![&both], vec![&record, &transcribe], vec![&transcribe, &record]];
    for (at, answers) in courses.into_iter().enumerate() {
        let server = start(&format!("less-source-unsure-{at}"));
        let sure = johns(&server);
        let call = server.call(None, JOHNS_NUMBER);
        server.advance(MINUTE);
        say(&server, &sure, "record", &json!({"scope": "all", "answers": {"record": false}}));
        server.advance(5 * SECOND);
        for answer in &answers {
            say(&server, &call, "record", &json!({"answers": answer, "detail": "summary"}));
            server.advance(SECOND);
        }
        server.advance(MINUTE);
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        assert!(!is_yes(&server, &call, "record", None, "summary"), "{answers:?}");
        say(&server, &call, "transcribe", &json!({}));
        server.advance(MINUTE);
        as_before_the_update(&server);
        assert!(!is_yes(&server, &call, "transcribe", None, "full"), "{answers:?}");
        assert!(is_yes(&server, &call, "transcribe", None, "summary"), "{answers:?}");
    }
}

/// The no came from another call. Only if it was surely later, by more than the 20 seconds that the
/// clocks of two calls can be apart, is there nothing left of the summary.
/// It can be in doubt with a later yes to the transcript too. Of a yes from before 0.4 nobody knows
/// the time, and there the order in which they were filed counts.
#[test]
fn a_no_right_after_a_yes_to_the_source_for_less_leaves_what_it_says_for_how_much() {
    let summary = json!({"detail": "summary"});
    for (apart, has_time, says_more, is_by_website, is_whole) in [
        (5, true, false, false, false),
        (5, true, true, false, false),
        (20, true, false, false, false),
        (30, true, false, false, true),
        (15, true, false, true, false),
        (30, true, false, true, true),
        (5, false, false, false, true),
    ] {
        let story = format!("{apart}-{has_time}-{says_more}-{is_by_website}");
        let server = start(&format!("less-source-before-{story}"));
        let (other, call) = (johns(&server), server.call(None, JOHNS_NUMBER));
        server.advance(MINUTE);
        let at = server.now();
        say_at(&server, &call, at, "record", &summary);
        if !has_time {
            let path = server.files.place.join("data").join("consent.sqlite");
            let database = rusqlite::Connection::open(path).expect("the database");
            let sql = "UPDATE record SET heard = NULL WHERE session = ?1";
            assert_eq!(database.execute(sql, [&call]).expect("changed"), 1);
        }
        server.advance(apart * SECOND);
        if is_by_website {
            // It has the time of the server's own clock.
            let no = json!({"session": other, "party": 0, "purpose": "record"});
            server.post("website", "/v1/withdrawals", &no).expect("done");
        } else {
            let no = json!({"scope": "all", "answers": {"record": false}});
            say_at(&server, &other, at.saturating_add_signed(apart * SECOND), "record", &no);
        }
        if says_more {
            server.advance(SECOND);
            say(&server, &call, "transcribe", &summary);
        }
        server.advance(MINUTE);
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        assert!(!is_yes(&server, &call, "record", None, "summary"), "{story}");
        say(&server, &call, "transcribe", &json!({}));
        server.advance(MINUTE);
        as_before_the_update(&server);
        assert_eq!(is_yes(&server, &call, "transcribe", None, "full"), is_whole, "{story}");
        assert!(is_yes(&server, &call, "transcribe", None, "summary"), "{story}");
    }
}

/// He said the summary after the no, and the no is filed later, or it is in doubt with a yes that is
/// filed later.
#[test]
fn a_yes_to_the_source_for_less_that_came_after_a_no_limits_whatever_is_filed_last() {
    let no = json!({"scope": "all", "answers": {"record": false}});
    let summary = json!({"detail": "summary"});
    for is_no_filed_last in [true, false] {
        let server = start(&format!("less-source-filed-{is_no_filed_last}"));
        let (other, call) = (johns(&server), server.call(None, JOHNS_NUMBER));
        server.advance(MINUTE);
        let began = server.now();
        if !is_no_filed_last {
            say(&server, &other, "record", &no);
        }
        server.advance(16 * SECOND);
        let soon = server.now();
        server.advance(9 * SECOND);
        say(&server, &call, "record", &summary);
        if is_no_filed_last {
            // It is late, and it counts all the same.
            let body = json!({
                "party": 0, "answers": {"record": false}, "by": "key-press", "scope": "all",
                "at": common::text(began),
                "prompt": {"id": "record-en", "version": 3, "language": "en"},
            });
            let path = format!("/v1/sessions/{other}/evidence");
            server.post("switchboard", &path, &body).expect("filed");
        } else {
            say_at(&server, &call, soon, "transcribe", &summary);
        }
        server.advance(MINUTE);
        let line = format!("/v1/sessions/{call}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        say(&server, &call, "transcribe", &json!({}));
        server.advance(MINUTE);
        as_before_the_update(&server);
        assert!(!is_yes(&server, &call, "transcribe", None, "full"), "{is_no_filed_last}");
        assert!(is_yes(&server, &call, "transcribe", None, "summary"), "{is_no_filed_last}");
    }
}

/// He agrees twice by a code from a message, and the journal says that the second yes has the place
/// of the first one.
#[test]
fn a_yes_by_message_names_the_one_whose_place_it_takes() {
    let server = start("less-by-message");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    for _ in 0..2 {
        server.john_confirms(&call, &common::share());
        server.advance(MINUTE);
    }
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql =
        "SELECT r.handle, e.body ->> '$.record.replaces' FROM record r JOIN event e USING (seq)
        WHERE r.purpose = 'share' ORDER BY seq";
    let mut statement = database.prepare(sql).expect("read");
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?))).expect("read");
    let said: Vec<(String, Option<String>)> = rows.map(|row| row.expect("a record")).collect();
    let [(first, None), (_, Some(replaced))] = &said[..] else { panic!("{said:?}") };
    assert_eq!(replaced, first);
}

/// He said no and then yes. What the other line said before his no comes last, and it is not his.
#[test]
fn a_late_yes_of_another_line_leaves_the_yes_after_a_no() {
    let server = start("less-other-line");
    let human = |number: &str| json!({"kind": "human", "number": number});
    let parties = [human(JOHNS_NUMBER), json!({"kind": "machine"}), human(common::JANES_NUMBER)];
    let call = server.call_of(&json!(parties));
    server.advance(MINUTE);
    let at = server.now();
    say_at(&server, &call, at + 2000, "record", &json!({"answers": {"record": false}}));
    server.advance(4 * SECOND);
    say_at(&server, &call, at + 4000, "record", &json!({}));
    say_at(&server, &call, at, "record", &json!({"party": 2}));
    server.advance(MINUTE);
    assert!(is_yes(&server, &call, "record", None, "full"));
}

/// The stop log has what takes something away. A yes for all of it does not, with or without a name.
#[test]
fn a_yes_for_no_less_than_before_is_not_in_the_stop_log() {
    let mut server = start("less-no-act");
    let path = server.files.place.join("data").join("consent.sqlite");
    let count = || -> u64 {
        let database = rusqlite::Connection::open(&path).expect("the database");
        let sql = "SELECT count(*) FROM stop";
        database.query_row(sql, [], |row| row.get(0)).expect("a number")
    };
    let (his, unknown) = (johns(&server), server.call(None, common::JANES_NUMBER));
    let before = count();
    say(&server, &unknown, "record", &json!({}));
    say(&server, &his, "record", &json!({"detail": "summary"}));
    assert_eq!(count(), before);
    say(&server, &unknown, "transcribe", &json!({"detail": "summary"}));
    assert_eq!(count(), before + 1, "nobody can tell what else this line has agreed to");
    // After a restore neither, if it is for as long as a yes can be.
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    say(&server, &his, "record", &json!({"answers": {"record": false}}));
    server.advance(MINUTE);
    server.restart(|files| files.restore(&older));
    let his = johns(&server);
    let before = count();
    say(&server, &his, "record", &json!({"scope": "all"}));
    assert_eq!(count(), before);
    say(&server, &his, "transcribe", &json!({"scope": "all", "days": 364}));
    assert_eq!(count(), before + 1, "another copy can have one for longer");
    server.restart(|files| files.restore(&older));
    let database = rusqlite::Connection::open(&path).expect("the database");
    let sql = "SELECT count(*) FROM event WHERE body ->> '$.event' = 'cut-down'";
    let ended: u64 = database.query_row(sql, [], |row| row.get(0)).expect("a number");
    assert_eq!(ended, 0, "it reached no yes here, so the journal says of none that it ended");
}

/// The older copy lacks the yes for more. Two days after its restore he agrees to less, and then the
/// newer copy comes back, which has the yes for more and not that for less.
#[test]
fn a_yes_for_less_in_the_year_after_a_restore_ends_the_one_that_only_another_copy_has() {
    for less in [json!({"detail": "summary"}), json!({"days": 30})] {
        let mut server = start(&format!("less-other-copy-{}", less["days"]));
        let back_up = |server: &mut Server| {
            server.stop();
            let copy = server.files.back_up();
            server.restart(|_| ());
            copy
        };
        let older = back_up(&mut server);
        let first = johns(&server);
        say(&server, &first, "record", &json!({"scope": "all"}));
        let newer = back_up(&mut server);
        server.advance(MINUTE);
        server.restart(|files| files.restore(&older));
        server.advance(2 * DAY);
        let mut more = json!({"scope": "all"});
        more.as_object_mut().expect("an object").extend(less.as_object().expect("one").clone());
        let second = johns(&server);
        say(&server, &second, "record", &more);
        server.advance(MINUTE);
        server.restart(|files| files.restore(&newer));
        let third = johns(&server);
        assert!(!is_yes(&server, &third, "record", None, "full"), "{less}");
        assert!(is_yes(&server, &first, "record", None, "full"), "{less}: it began before that");
    }
}

/// He said on this line for how much, and later more than that in his name. It is less than what he
/// said in another call, but not less than the line has, so his erasure takes nothing from the line.
#[test]
fn what_a_line_agreed_to_stays_when_the_person_had_said_more_elsewhere() {
    let server = start("less-erased-more-elsewhere");
    let first = johns(&server);
    say(&server, &first, "record", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let call = johns(&server);
    say(&server, &call, "record", &json!({"detail": "summary", "days": 30}));
    server.advance(MINUTE);
    say(&server, &call, "record", &json!({"scope": "all", "detail": "summary", "days": 60}));
    server.advance(MINUTE);
    erase(&server, JOHN);
    assert!(is_yes(&server, &call, "record", None, "summary"));
    assert!(!is_yes(&server, &call, "record", None, "full"));
}

/// He agreed for two days only, and is erased, in a copy that has no yes of his line. In the copy that
/// has one, that yes does not count for longer either.
#[test]
fn for_how_long_a_person_agreed_stays_with_a_line_of_another_copy() {
    let mut server = start("less-erased-days");
    let call = johns(&server);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    say(&server, &call, "record", &json!({}));
    server.advance(MINUTE);
    server.stop();
    let newer = server.files.back_up();
    server.restart(|files| files.restore(&older));
    say(&server, &call, "record", &json!({"scope": "all", "days": 2}));
    server.advance(MINUTE);
    erase(&server, JOHN);
    server.restart(|files| files.restore(&newer));
    server.advance(49 * HOUR);
    assert!(!is_yes(&server, &call, "record", None, "full"));
}

/// The line agreed to all of it for 30 days. In his name it is for two days, or for the same 30.
#[test]
fn a_line_keeps_fewer_days_of_its_person_and_nothing_of_as_many() {
    for days in [2, 30] {
        let server = start(&format!("less-erased-as-many-{days}"));
        let call = johns(&server);
        let said = server.now();
        say_at(&server, &call, said, "record", &json!({"days": 30}));
        say_at(&server, &call, said, "record", &json!({"scope": "all", "days": days}));
        server.advance(MINUTE);
        erase(&server, JOHN);
        server.advance(49 * HOUR);
        assert_eq!(is_yes(&server, &call, "record", None, "full"), days == 30, "{days}");
    }
}

/// Jane said on her line for how much, and later for less. What John said on his for all calls has
/// ended. When she is erased, her line has all that it needs, so it gets no no.
#[test]
fn a_line_that_says_all_itself_gets_nothing_when_its_person_is_erased() {
    let mut server = start("less-erased-nothing-new");
    server.put("per_jane", &json!([]));
    let line = |person: &str| json!({"kind": "human", "taken_for": person});
    let call = server.call_of(&json!([line("per_jane"), line(JOHN)]));
    server.john_confirms(&call, &json!({"party": 1, "link": true}));
    let say = |party: usize, scope: &str, detail: &str| {
        let body = json!({
            "party": party, "answers": {"record": true}, "by": "key-press", "at": server.time(),
            "prompt": {"id": "record-en", "version": 3, "language": "en"}, "detail": detail,
            "scope": scope,
        });
        server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body).expect("filed");
        server.advance(MINUTE);
    };
    say(0, "this", "full");
    say(1, "all", "summary");
    say(0, "this", "summary");
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE record SET void = 1 WHERE person = 'per_john'";
        assert_eq!(database.execute(sql, []).expect("ended"), 1);
    });
    let path = server.files.place.join("data").join("consent.sqlite");
    let count = || -> u64 {
        let database = rusqlite::Connection::open(&path).expect("the database");
        let sql = "SELECT count(*) FROM record WHERE session = ?1 AND party = 0";
        database.query_row(sql, [&call], |row| row.get(0)).expect("a number")
    };
    assert_eq!(count(), 2);
    erase(&server, "per_jane");
    assert_eq!(count(), 2);
}

/// John is on two lines of a call, and says no on one of them for all calls. When he is erased, the
/// other one gets that no. Three seconds after it somebody says yes on each. One clock has all
/// these times, so the yeses are surely later.
#[test]
fn a_no_that_stays_with_a_line_keeps_the_clock_that_heard_it() {
    let server = start("less-erased-clock");
    let line = json!({"kind": "human", "taken_for": JOHN});
    let call = server.call_of(&json!([line, line]));
    let say = |party: usize, answers: Value, scope: &str, at: u64| {
        let body = json!({
            "party": party, "answers": answers, "by": "key-press", "at": common::text(at),
            "prompt": {"id": "record-en", "version": 3, "language": "en"}, "scope": scope,
        });
        server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body).expect("filed");
    };
    server.advance(MINUTE);
    let said = server.now();
    say(0, json!({"record": false}), "all", said);
    erase(&server, JOHN);
    server.advance(3 * SECOND);
    for party in [0, 1] {
        assert!(!is_yes(&server, &call, "record", None, "full"));
        say(party, json!({"record": true}), "this", said + 3_000);
    }
    assert!(is_yes(&server, &call, "record", None, "full"));
}

/// Two calls lose the name of Jane, because it was somebody else. The first one had the name of John
/// before, and a no of his for all calls. If it was somebody else then too, whoever it was said that
/// no, and it holds for the second call. If John was erased, it says nothing about anybody else.
#[test]
fn a_no_for_all_calls_goes_with_whoever_was_on_the_line() {
    for is_erased in [true, false] {
        let server = start(&format!("less-two-names-{is_erased}"));
        server.put("per_jane", &json!([]));
        let not_them = |call: &str, calls: &[&String]| {
            let body = json!({"session": call, "party": 0});
            let dispute = server.post("website", "/v1/disputes", &body).expect("opened");
            let name = dispute["dispute"].as_str().expect("a name");
            let body = json!({
                "by": "A. Clerk", "reason": "asked", "outcome": "other-person", "calls": calls,
            });
            server.post("staff", &format!("/v1/disputes/{name}/close"), &body).expect("closed");
        };
        let (said, first) = (johns(&server), johns(&server));
        let second = server.call(Some("per_jane"), common::JANES_NUMBER);
        say(&server, &second, "record", &json!({}));
        server.advance(MINUTE);
        let body = json!({"session": said, "party": 0});
        server.post("website", "/v1/withdrawals", &body).expect("done");
        server.advance(MINUTE);
        if is_erased {
            erase(&server, JOHN);
        } else {
            not_them(&said, &[&said, &first]);
        }
        let line = format!("/v1/sessions/{first}/parties/0");
        server.post("switchboard", &line, &json!({"taken_for": "per_jane"})).expect("named");
        not_them(&second, &[&first, &second]);
        assert_eq!(is_yes(&server, &second, "record", None, "full"), is_erased, "{is_erased}");
    }
}

/// Sends what `change` makes of a good report, and gives the refusal of it.
fn refused(server: &Server, call: &str, purpose: &str, change: &Value) -> Value {
    let mut body = json!({
        "party": 0, "answers": {purpose: true}, "by": "key-press", "at": server.time(),
        "prompt": {"id": "record-en", "version": 3, "language": "en"},
    });
    for (name, value) in change.as_object().expect("an object") {
        body[name] = value.clone();
    }
    body.as_object_mut().expect("an object").retain(|_, value| !value.is_null());
    let path = format!("/v1/sessions/{call}/evidence");
    let (status, answer) = server.post_text("switchboard", &path, &body.to_string());
    assert!(status >= 400, "{change}: {answer}");
    answer
}

/// Whatever is wrong with the report, whoever said "only a summary" takes back the rest, and a new
/// yes counts as after each no.
#[test]
fn a_yes_for_less_that_is_refused_ends_the_one_for_more() {
    let early = || common::text(common::now(0) - 60_000);
    for (name, code, change, ends) in [
        ("late", "late", json!({"at": early()}), true),
        ("days", "bad-days", json!({"detail": null, "days": 0}), true),
        ("no-at", "bad-request", json!({"at": null}), true),
        ("no-prompt", "bad-request", json!({"prompt": null}), true),
        ("staff", "not-staff", json!({"by": "staff-login"}), true),
        (
            "text",
            "not-in-text",
            json!({"prompt": {"id": "x", "version": 1, "language": "en"}}),
            false,
        ),
        ("unread", "bad-request", json!({"detail": "sumary"}), true),
        ("days-unread", "bad-request", json!({"detail": null, "days": "one"}), true),
        ("program", "not-a-person", json!({"party": 1}), true),
        ("left", "left", json!({}), true),
        ("ended", "session-ended", json!({}), true),
        ("early", "said-before", json!({}), false),
        ("plain", "late", json!({"at": early(), "detail": null}), false),
        ("whole", "late", json!({"at": early(), "detail": "full"}), false),
    ] {
        let rules = format!(
            "{RULES}[[prompt]]\nid = 'record-en'\nversion = 3\npurposes = ['record', 'train']\n"
        );
        let server = Server::plain(&format!("less-refused-{name}"), &rules);
        server.john_is_known();
        let before = johns(&server);
        server.advance(MINUTE);
        let call = johns(&server);
        say(&server, &before, "train", &json!({"scope": "all"}));
        let later = johns(&server);
        server.advance(HOUR);
        match name {
            "left" => {
                let path = format!("/v1/sessions/{call}/parties/0/left");
                server.post("switchboard", &path, &json!({})).expect("gone");
            }
            "ended" => {
                let path = format!("/v1/sessions/{call}/end");
                server.post("switchboard", &path, &json!({})).expect("over");
            }
            "early" => {
                say_at(&server, &call, server.now() + 5 * SECOND as u64, "train", &json!({}));
            }
            _ => {}
        }
        let mut less = json!({"detail": "summary"});
        less.as_object_mut().expect("one").extend(change.as_object().expect("one").clone());
        let answer = refused(&server, &call, "train", &less);
        assert_eq!(answer["code"], code, "{name}: {answer}");
        let noes = answer["records"].as_array().map_or(0, Vec::len);
        // Nobody has a name on the line of the program.
        let expected = if name == "program" { 1 } else { 2 * usize::from(ends) };
        assert_eq!(noes, expected, "{name}: {answer}");
        assert_eq!(is_yes(&server, &call, "train", None, "full"), !ends, "{name}");
        assert_eq!(is_yes(&server, &call, "train", None, "summary"), !ends, "{name}");
        for other in [&before, &later] {
            assert!(is_yes(&server, other, "train", None, "full"), "{name}: only in its call");
        }
        if ends && !matches!(name, "left" | "ended" | "program") {
            server.advance(MINUTE);
            say(&server, &call, "train", &json!({}));
            assert!(is_yes(&server, &call, "train", None, "full"), "{name}: a new yes");
        }
    }
}

/// The report names the line of a program, and nobody has agreed yet. It can mean the one whose name is
/// not known: that line can agree again, and if it gets the name of somebody who agreed to more, that is over.
#[test]
fn a_refused_yes_for_less_of_a_program_is_one_of_each_line_without_a_name() {
    let server = start("less-refused-nameless");
    let before = johns(&server);
    server.advance(MINUTE);
    say(&server, &before, "record", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let [first, second] = [(); 2].map(|()| server.call(None, JOHNS_NUMBER));
    let report = json!({"party": 1, "detail": "summary", "at": server.time()});
    for call in [&first, &second] {
        let answer = refused(&server, call, "record", &report);
        assert_eq!(answer["code"], "not-a-person");
        assert_eq!(answer["records"].as_array().map(Vec::len), Some(1), "{answer}");
    }
    server.advance(MINUTE);
    say(&server, &first, "record", &json!({}));
    assert!(is_yes(&server, &first, "record", None, "full"), "a new yes");
    // The report comes once more, and that yes was said after it.
    server.advance(MINUTE);
    refused(&server, &first, "record", &report);
    assert!(is_yes(&server, &first, "record", None, "full"), "the same report again");
    let line = format!("/v1/sessions/{second}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    server.john_confirms(&second, &json!({"party": 0, "link": true}));
    assert!(!is_yes(&server, &second, "record", None, "full"), "he can have said it");
}

/// Nobody can tell which of the two was meant.
#[test]
fn a_term_that_is_there_twice_is_the_one_for_less() {
    for twice in [r#""detail": "full", "detail": "summary""#, r#""days": 3650, "days": 1"#] {
        let server = start("less-refused-doubled");
        let call = johns(&server);
        say(&server, &call, "train", &json!({}));
        server.advance(MINUTE);
        let body = format!(
            r#"{{"party": 0, "answers": {{"train": true}}, "by": "key-press", "at": "{}", {twice},
                "prompt": {{"id": "record-en", "version": 3, "language": "en"}}}}"#,
            server.time()
        );
        let path = format!("/v1/sessions/{call}/evidence");
        let (status, answer) = server.post_text("switchboard", &path, &body);
        assert_eq!((status, &answer["code"]), (400, &json!("bad-request")), "{answer}");
        assert!(!is_yes(&server, &call, "train", None, "full"), "{twice}");
    }
}

/// Whoever is not shown to be this person said it all the same. A machine that turns out to be somebody
/// did too.
#[test]
fn who_cannot_agree_can_want_less() {
    let server = start("less-refused-who");
    let call = server.call(Some(JOHN), JOHNS_NUMBER);
    say(&server, &call, "train", &json!({}));
    server.advance(HOUR);
    let less = json!({"detail": "summary", "scope": "all"});
    let answer = refused(&server, &call, "train", &less);
    assert_eq!(answer["code"], "not-linked", "{answer}");
    assert!(!answer["records"].as_array().expect("noes").is_empty(), "{answer}");
    server.advance(MINUTE);
    let call = johns(&server);
    let line = json!({"kind": "unknown", "taken_for": JOHN});
    let joined = server.post("switchboard", &format!("/v1/sessions/{call}/parties"), &line);
    let place = joined.expect("joined")["party"].clone();
    say(&server, &call, "train", &json!({}));
    assert!(server.ask(&call, "train")["reasons"].to_string().contains("parties-not-known"));
    server.advance(MINUTE);
    let less = json!({"detail": "summary", "party": place});
    let answer = refused(&server, &call, "train", &less);
    assert_eq!(answer["code"], "not-a-person", "{answer}");
    assert!(!answer["records"].as_array().expect("noes").is_empty(), "{answer}");
}

/// Their later yes counts by its time, whatever else is wrong with the report.
#[test]
fn a_refused_yes_for_less_ends_nothing_that_was_said_after_it() {
    let server = start("less-refused-before");
    let call = johns(&server);
    server.advance(MINUTE);
    let at = server.time();
    server.advance(5 * SECOND);
    say(&server, &call, "train", &json!({}));
    let less = json!({"detail": "summary", "at": at, "prompt": null});
    let answer = refused(&server, &call, "train", &less);
    assert_eq!(answer["code"], "bad-request", "{answer}");
    assert!(is_yes(&server, &call, "train", None, "full"));
}

/// Somebody is on two calls, and says no in the other one, for that one alone. It is no later word
/// about this one, whatever way the yes for less came.
#[test]
fn a_no_to_another_call_alone_saves_no_yes_from_a_refused_one_for_less() {
    for (name, code, change) in [
        ("summary", "bad-request", json!({"detail": "summary", "by": "nodding"})),
        ("days", "bad-request", json!({"days": 1, "by": "nodding"})),
        ("early", "said-before", json!({"detail": "summary"})),
        ("by-code", "", json!(null)),
    ] {
        let server = start(&format!("less-refused-other-{name}"));
        let (other, call) = (johns(&server), johns(&server));
        for call in [&other, &call] {
            say(&server, call, "train", &json!({}));
        }
        server.advance(MINUTE);
        let asked = (name == "by-code").then(|| {
            let items = json!([{"purpose": "train", "detail": "summary"}]);
            let code = server.confirm(&call, &json!({"party": 0, "items": items})).expect("a code");
            format!("{} {code}", server.word())
        });
        server.press(&other, 0, &json!({"train": false})).expect("a no");
        server.advance(SECOND);
        assert!(!is_yes(&server, &other, "train", None, "full"), "{name}");
        assert!(is_yes(&server, &call, "train", None, "full"), "{name}: it is for the other call");
        if let Some(text) = asked {
            let body = json!({"channel": "text-message", "from": JOHNS_NUMBER, "text": text});
            let answer = server.post("messages", "/v1/replies", &body).expect("an answer");
            assert_eq!(answer["result"], "not-confirmed", "{name}: {answer}");
        } else {
            let answer = refused(&server, &call, "train", &change);
            assert_eq!(answer["code"], code, "{name}: {answer}");
        }
        assert!(!is_yes(&server, &call, "train", None, "full"), "{name}");
        server.advance(MINUTE);
        say(&server, &call, "train", &json!({}));
        assert!(is_yes(&server, &call, "train", None, "full"), "{name}: a new yes");
    }
}

/// The report was on its way during the restore. Nobody can file its yes, and what it takes back is over.
#[test]
fn a_yes_for_less_from_before_a_restore_ends_the_one_for_more() {
    let mut server = start("less-refused-restore");
    let call = johns(&server);
    say(&server, &call, "train", &json!({}));
    server.advance(MINUTE);
    server.stop();
    let backup = server.files.back_up();
    server.restart(|_| ());
    // Something that the copy lacks, so that it is found to be older.
    let other = johns(&server);
    server.press(&other, 0, &json!({"record": false})).expect("a no");
    let at = server.time();
    server.restart(|files| files.restore(&backup));
    let answer = refused(&server, &call, "train", &json!({"detail": "summary", "at": at}));
    assert_eq!(answer["code"], "said-before", "{answer}");
    assert!(!is_yes(&server, &call, "train", None, "full"));
}

/// The right code for a summary says it. A wrong one is nobody's word.
#[test]
fn a_closed_server_hears_a_code_for_less() {
    for (name, is_right, detail) in
        [("right", true, "summary"), ("wrong", false, "summary"), ("whole", true, "full")]
    {
        let mut server = start(&format!("less-code-closed-{name}"));
        let call = johns(&server);
        say(&server, &call, "train", &json!({}));
        server.advance(MINUTE);
        let items = json!([{"purpose": "train", "detail": detail}]);
        let code = server.confirm(&call, &json!({"party": 0, "items": items})).expect("a code");
        let text = format!("{} {}", server.word(), if is_right { &code } else { "000000" });
        let path = server.files.place.join("stop-log").join("stops.log");
        let good = std::fs::read(&path).expect("the stop log");
        server.restart(|_| std::fs::write(&path, "1 - x y\n").expect("written"));
        let body = json!({"channel": "text-message", "from": JOHNS_NUMBER, "text": text});
        let answer = server.post("messages", "/v1/replies", &body);
        assert_eq!(answer, Err((503, "not-ready".to_owned())), "{name}");
        server.stop();
        std::fs::write(&path, &good).expect("written");
        server.restart(|_| ());
        if !server.is_ready() {
            let release = json!({"by": "A. Clerk", "reason": "looked at it"});
            server.open(&release).expect("released");
        }
        let ends = is_right && detail == "summary";
        assert_eq!(is_yes(&server, &call, "train", None, "full"), !ends, "{name}");
    }
}

/// One for all calls ends the yes in this call and in each one that began later, also after it.
#[test]
fn a_refused_yes_for_less_for_all_calls_reaches_no_older_one() {
    let mut server = start("less-refused-all");
    let before = johns(&server);
    server.advance(MINUTE);
    let call = johns(&server);
    say(&server, &before, "train", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let beside = johns(&server);
    server.stop();
    let older = server.files.back_up();
    server.restart(|_| ());
    let agreed = server.time();
    server.advance(HOUR);
    let at = common::text(server.now() - 60_000);
    let answer =
        refused(&server, &call, "train", &json!({"scope": "all", "detail": "summary", "at": at}));
    assert_eq!(answer["reached"], "person", "{answer}");
    let looks = |server: &Server, when: &str| {
        let after = johns(server);
        for (one, yes) in [(&before, true), (&call, false), (&beside, false), (&after, false)] {
            assert_eq!(is_yes(server, one, "train", None, "full"), yes, "{when}");
        }
    };
    looks(&server, "at once");
    // What was agreed until then stays.
    let path = format!("/v1/sessions/{beside}/agreed");
    let asked = json!({"purpose": "train"});
    let told = server.post("recorder", &path, &asked).expect("told");
    assert_eq!(told["intervals"][0]["until"], at, "{told} {agreed}");
    server.restart(|files| files.restore(&older));
    looks(&server, "after a restore");
}

/// The last yes on file is for as little, but for one call or for later calls alone.
#[test]
fn a_yes_for_as_little_stands_for_a_refused_one_only_where_it_reaches() {
    for (name, small, is_in_first) in [
        ("one-call", json!({"detail": "summary"}), true),
        ("later-calls", json!({"detail": "summary", "scope": "all"}), false),
    ] {
        let server = start(&format!("less-reach-{name}"));
        let older = johns(&server);
        say(&server, &older, "share", &json!({"scope": "all"}));
        server.advance(MINUTE);
        let first = johns(&server);
        server.advance(MINUTE);
        let second = johns(&server);
        say(&server, if is_in_first { &first } else { &second }, "share", &small);
        let other = if is_in_first { &second } else { &first };
        assert!(is_yes(&server, other, "share", None, "full"), "{name}");
        server.advance(HOUR);
        let at = common::text(server.now() - 60_000);
        let less = json!({"scope": "all", "detail": "summary", "at": at});
        refused(&server, &older, "share", &less);
        let later = johns(&server);
        for (which, call) in
            [("older", &older), ("first", &first), ("second", &second), ("later", &later)]
        {
            assert!(!is_yes(&server, call, "share", None, "full"), "{name}: {which}");
        }
    }
}

/// The same report again, from a queue, says nothing after a new yes. A report of a yes that is on
/// file says nothing either.
#[test]
fn a_refused_yes_for_less_that_comes_twice_counts_once() {
    for (name, ahead) in [("behind", -60_000_i64), ("ahead", 60_000)] {
        let server = start(&format!("less-refused-twice-{name}"));
        let call = johns(&server);
        say(&server, &call, "train", &json!({}));
        server.advance(HOUR);
        let at = common::text(server.now().checked_add_signed(ahead).expect("a time"));
        let less = json!({"detail": "summary", "at": at});
        let first = refused(&server, &call, "train", &less);
        server.advance(MINUTE);
        say(&server, &call, "train", &json!({}));
        assert!(is_yes(&server, &call, "train", None, "full"), "{name}");
        server.advance(5 * MINUTE);
        let again = refused(&server, &call, "train", &less);
        assert_eq!(again["code"], "late");
        assert!(is_yes(&server, &call, "train", None, "full"), "{name}, once more");
        let names = |answer: &Value| answer["records"][1].clone();
        assert_eq!(names(&first)["handle"], again["records"][0]["handle"], "{name}");
        // This one was filed, and its report comes late once more.
        let at = server.time();
        let less = json!({"detail": "summary", "at": at});
        say(&server, &call, "train", &less);
        server.advance(MINUTE);
        say(&server, &call, "train", &json!({}));
        server.advance(MINUTE);
        let again = refused(&server, &call, "train", &less);
        assert_eq!(again["records"], Value::Null, "{name}: {again}");
        assert!(is_yes(&server, &call, "train", None, "full"), "{name}, a filed one");
    }
}

/// It takes away only what is for more. Whoever agreed to a summary already keeps that.
#[test]
fn a_refused_yes_for_less_leaves_what_is_for_as_little() {
    let server = start("less-refused-as-little");
    let call = johns(&server);
    let summary = json!({"detail": "summary"});
    let late = |server: &Server| {
        let at = common::text(server.now() - 60_000);
        refused(server, &call, "train", &json!({"detail": "summary", "at": at}))
    };
    // Nobody agreed to anything yet, and a program can never agree.
    assert_eq!(late(&server)["records"], Value::Null);
    let program = refused(&server, &call, "train", &json!({"party": 1, "detail": "summary"}));
    assert_eq!((&program["code"], &program["records"]), (&json!("not-a-person"), &Value::Null));
    server.advance(MINUTE);
    say(&server, &call, "train", &json!({"scope": "all"}));
    assert!(is_yes(&server, &call, "train", None, "full"));
    server.advance(MINUTE);
    say(&server, &call, "train", &summary);
    server.advance(MINUTE);
    assert_eq!(late(&server)["records"], Value::Null);
    assert!(is_yes(&server, &call, "train", None, "summary"));
    assert!(!is_yes(&server, &call, "train", None, "full"));
}

/// Nobody knows who is on the line. Whoever it turns out to be said it.
#[test]
fn a_refused_yes_for_less_of_a_line_without_a_name_limits_the_name_of_later() {
    let server = start("less-refused-no-name");
    let first = johns(&server);
    say(&server, &first, "train", &json!({"scope": "all"}));
    server.advance(MINUTE);
    let call = server.call(None, JOHNS_NUMBER);
    let at = common::text(server.now() - 60_000);
    refused(&server, &call, "train", &json!({"detail": "summary", "at": at}));
    let line = format!("/v1/sessions/{call}/parties/0");
    server.post("switchboard", &line, &json!({"taken_for": JOHN})).expect("named");
    server.john_confirms(&call, &json!({"party": 0, "link": true}));
    assert!(!is_yes(&server, &call, "train", None, "full"));
    assert!(is_yes(&server, &first, "train", None, "full"));
}

/// A closed server files no yes, and what somebody takes back by it counts: here after the release, and
/// in a copy that has the yes for more, if this one lacks it.
#[test]
fn a_closed_server_hears_a_yes_for_less_too() {
    // The report can name the line of the program and mean John.
    for (has_it, line) in [(true, 0), (false, 0), (true, 1), (false, 1)] {
        let mut server = start(&format!("less-refused-closed-{has_it}-{line}"));
        let call = johns(&server);
        server.stop();
        let without = server.files.back_up();
        server.restart(|_| ());
        server.advance(MINUTE);
        say(&server, &call, "train", &json!({}));
        server.advance(MINUTE);
        server.stop();
        let with = server.files.back_up();
        let path = server.files.place.join("stop-log").join("stops.log");
        let good = std::fs::read(&path).expect("the stop log");
        server.restart(|files| {
            files.restore(if has_it { &with } else { &without });
            std::fs::write(&path, "1 - x y\n").expect("written");
        });
        let answer = refused(&server, &call, "train", &json!({"party": line, "detail": "summary"}));
        assert_eq!(answer["code"], if line == 0 { "not-ready" } else { "not-a-person" });
        std::fs::write(&path, &good).expect("written");
        let release = json!({"by": "A. Clerk", "reason": "looked at it"});
        let released = server.open(&release);
        assert!(released.is_ok(), "{has_it} {line}: {released:?}");
        assert!(!is_yes(&server, &call, "train", None, "full"), "{has_it} {line}");
        // The stop log has it for the other copy.
        server.advance(MINUTE);
        server.restart(|files| files.restore(&with));
        assert!(server.is_ready());
        assert!(!is_yes(&server, &call, "train", None, "full"), "{has_it} {line}, the other copy");
    }
}
