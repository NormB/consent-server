// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Whatever happened after a backup: with it in the place of the database, nothing is allowed that
//! was not, and nothing is there again that was deleted. The sequences are random, and the same in
//! each run.

mod common;

use std::collections::BTreeSet;

use common::{DAY, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, Server};
use serde_json::{Value, json};

const RULES: &str = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.transcribe]
about = 'participant'
[purpose.call-data]
about = 'participant'
[basis.billing]
lawful_basis = 'contract'
fields = ['start']
days = 100
document = 'section 2'
responsible = 'role:billing'
review = 9999-12-31
[basis.fraud]
lawful_basis = 'legitimate_interests'
fields = ['ip']
days = 30
document = 'assessment 7'
responsible = 'role:security'
review = 9999-12-31
[keep]
call_days = 5
record_days = 10
";

/// How many sequences there are, and how many steps one has. `CONSENT_SEQUENCES` is another number
/// of sequences: after a change of what is kept, run some hundred with a release build.
const SEQUENCES: u64 = 5;
const STEPS: u64 = 30;

/// Random numbers that are the same in each run (`SplitMix64`).
struct Random(u64);

impl Random {
    fn below(&mut self, limit: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (mixed ^ (mixed >> 31)) % limit
    }

    fn one_of<'a, T>(&mut self, list: &'a [T]) -> Option<&'a T> {
        let count = u64::try_from(list.len()).expect("a number");
        if count == 0 { None } else { list.get(usize::try_from(self.below(count)).ok()?) }
    }
}

/// What was done so far.
#[derive(Default)]
struct World {
    calls: Vec<String>,
    references: Vec<(String, String)>,
    disputes: Vec<String>,
    /// How many days each yes lasts. If they differed, a yes that ends sooner than the one whose
    /// place it took could be missing in the copy, and that is no stop.
    days: u64,
    /// What was done, for the message of a test that fails.
    log: Vec<String>,
}

impl World {
    /// Does one random thing. What the server refuses is refused.
    fn step(&mut self, server: &Server, random: &mut Random) {
        let what = random.below(15);
        let call = random.one_of(&self.calls).cloned().unwrap_or_default();
        let party = [0, 0, 2][usize::try_from(random.below(3)).expect("a place")];
        self.log.push(format!("{what} {call} {party}"));
        let done = match what {
            0 | 1 => return self.call(server, random),
            2 | 3 => return self.answer(server, random, &call, party),
            4 => {
                let purpose = random.one_of(&[None, Some("record"), Some("transcribe")]);
                let stop = json!({"session": call, "party": party, "purpose": purpose});
                server.post("website", "/v1/withdrawals", &stop)
            }
            5 | 6 => {
                let Some((reference, day)) = random.one_of(&self.references) else { return };
                let body = json!({"reference": reference, "call_date": day, "delete": what == 5});
                server.post("website", "/v1/withdrawals", &body)
            }
            7 => {
                let about = if random.below(2) == 0 { Some(&call) } else { None };
                let body = json!({"session": call, "party": party, "about": about});
                let answer = server.post("website", "/v1/disputes", &body);
                if let Ok(answer) = &answer {
                    self.disputes.push(answer["dispute"].as_str().expect("a name").to_owned());
                }
                answer
            }
            8 => {
                let Some(dispute) = random.one_of(&self.disputes) else { return };
                let outcome = random.one_of(&["same-person", "other-person"]);
                let calls = if random.below(2) == 0 { vec![&call] } else { Vec::new() };
                let body = json!({"by": "x", "reason": "x", "outcome": outcome, "calls": calls});
                server.post("staff", &format!("/v1/disputes/{dispute}/close"), &body)
            }
            9 => {
                let body = json!({"by": "x", "reason": "billing"});
                server.post("staff", &format!("/v1/sessions/{call}/hold"), &body)
            }
            10 => {
                server.post("staff", &format!("/v1/sessions/{call}/hold/end"), &json!({"by": "x"}))
            }
            11 => {
                let body = json!({"session": call, "party": 0});
                server.post("website", "/v1/objections", &body)
            }
            12 if random.below(4) == 0 => {
                server.send("customers", "DELETE", &format!("/v1/people/{JOHN}"), &Value::Null)
            }
            12 => server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})),
            13 => return self.wrong_clock(server, random, &call),
            _ => {
                let days = i64::try_from(random.below(6)).expect("a number");
                server.advance(days * DAY + 2 * HOUR);
                // After a week without an entry somebody has to confirm the time, sooner or later.
                if server.get("recorder", "/health")["ready"] == false && random.below(4) > 0 {
                    server.confirm_time();
                }
                return;
            }
        };
        if let Err((status, code)) = done {
            assert!(status < 500 || code == "not-ready", "{code}: {:?}", self.log);
        }
    }

    /// For a while the clock is months or years off, and in that time somebody can still stop.
    fn wrong_clock(&self, server: &Server, random: &mut Random, call: &str) {
        let days = i64::try_from(30 + random.below(800)).expect("a number");
        let days = if random.below(2) == 0 { days } else { -days };
        server.advance(days * DAY);
        let stop = json!({"session": call, "party": 0});
        let path = random.one_of(&["/v1/withdrawals", "/v1/objections", "/v1/disputes"]);
        // There can be no call yet.
        let done = server.post("website", path.expect("an address"), &stop);
        assert!(!matches!(done, Err((500.., _))), "a stop counts: {done:?}: {:?}", self.log);
        server.advance(-days * DAY);
    }

    /// A call of John, on a line that he confirms or not, or of somebody without a name.
    fn call(&mut self, server: &Server, random: &mut Random) {
        let is_john = random.below(3) > 0;
        let (name, number) =
            if is_john { (Some(JOHN), JOHNS_NUMBER) } else { (None, JANES_NUMBER) };
        let person = json!({"kind": "human", "taken_for": name, "number": number});
        let mut parties = vec![person, json!({"kind": "machine"})];
        if random.below(2) == 0 {
            parties.push(json!({"kind": "human"}));
        }
        let body = json!({"parties": parties});
        // After an erasure nobody knows John.
        let Ok(answer) = server.post("switchboard", "/v1/sessions", &body) else { return };
        let call = answer["session"].as_str().expect("a name").to_owned();
        if is_john
            && random.below(3) > 0
            && let Ok(code) = server.confirm(&call, &json!({"party": 0, "link": true}))
        {
            server.reply(JOHNS_NUMBER, &format!("{} {code}", server.word()));
        }
        self.calls.push(call);
    }

    /// Somebody says yes or no, to this call or to all.
    fn answer(&mut self, server: &Server, random: &mut Random, call: &str, party: usize) {
        let mut answers = json!({});
        for purpose in ["record", "transcribe"] {
            if random.below(4) > 0 {
                answers[purpose] = (random.below(4) > 0).into();
            }
        }
        let scope = random.one_of(&["this", "all"]);
        let body = json!({
            "party": party, "answers": answers, "by": "key-press", "at": server.time(),
            "prompt": {"id": "p", "version": 1, "language": "en"}, "scope": scope,
            "days": self.days,
        });
        let path = format!("/v1/sessions/{call}/evidence");
        if let Ok(answer) = server.post("switchboard", &path, &body)
            && let Some(reference) = answer["reference"].as_str()
        {
            self.references.push((reference.to_owned(), server.time()[..10].to_owned()));
        }
    }
}

/// What a server says of a call, and what it has of it.
#[derive(Debug)]
struct Seen {
    allowed: BTreeSet<&'static str>,
    bases: BTreeSet<String>,
    is_there: bool,
}

/// Looks at a server after its start, which removes what is too old or was to be deleted.
fn look(server: &mut Server, calls: &[String]) -> (Vec<Seen>, u64, BTreeSet<String>) {
    // If the last entry is more than a week ago, somebody has to confirm the time.
    if server.get("recorder", "/health")["ready"] == false {
        server.confirm_time();
    }
    let mut seen = Vec::new();
    for call in calls {
        let ask = |purpose: &str| {
            let body = json!({"purpose": purpose, "session": call, "used_by": "x"});
            server.post("recorder", "/v1/decisions", &body).unwrap_or_default()
        };
        let allowed = ["record", "transcribe"].into_iter().filter(|one| ask(one)["allow"] == true);
        let answer = ask("call-data");
        let bases = answer["other_basis"].as_array().into_iter().flatten();
        let bases = bases.map(|one| one["name"].as_str().expect("a name").to_owned());
        seen.push(Seen { allowed: allowed.collect(), bases: bases.collect(), is_there: false });
    }
    let mut found = (0, BTreeSet::new());
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let count = |sql: &str, value: &str| -> u64 {
            database.query_row(sql, [value], |row| row.get(0)).expect("a number")
        };
        for (call, seen) in calls.iter().zip(&mut seen) {
            let sql = "SELECT (SELECT count(*) FROM party WHERE session = ?1)
                + (SELECT count(*) FROM record WHERE session = ?1)
                + (SELECT count(*) FROM dispute WHERE session = ?1)
                + (SELECT count(*) FROM objection WHERE session = ?1)";
            seen.is_there = count(sql, call) > 0;
            let sql = "SELECT count(*) FROM session WHERE id = ?1 AND hold IS NOT NULL";
            if count(sql, call) > 0 {
                found.1.insert(call.clone());
            }
        }
        let sql = "SELECT (SELECT count(*) FROM person WHERE id = ?1)
            + (SELECT count(*) FROM contact WHERE person = ?1)
            + (SELECT count(*) FROM party WHERE person = ?1)
            + (SELECT count(*) FROM record WHERE person = ?1)
            + (SELECT count(*) FROM dispute WHERE person = ?1)
            + (SELECT count(*) FROM objection WHERE person = ?1)
            + (SELECT count(*) FROM asked WHERE person = ?1)";
        found.0 = count(sql, JOHN);
    });
    (seen, found.0, found.1)
}

#[test]
fn a_restore_allows_nothing_that_was_refused_and_keeps_nothing_that_was_deleted() {
    let sequences = std::env::var("CONSENT_SEQUENCES").ok().and_then(|text| text.parse().ok());
    for seed in 0..sequences.unwrap_or(SEQUENCES) {
        let mut random = Random(seed);
        // In each second one it is enough that one of them agrees.
        let one = RULES.replace("about = 'participant'", "about = 'participant'\nparties = 'one'");
        let rules = if seed % 2 == 0 { RULES } else { &one };
        let mut server = Server::plain("random", rules);
        server.john_is_known();
        server.confirm_time();
        let mut world = World { days: 1 + random.below(60), ..World::default() };
        let backup_at = random.below(STEPS);
        let mut backup = None;
        for step in 0..STEPS {
            if step == backup_at {
                server.stop();
                backup = Some((server.files.back_up(), world.calls.len()));
                server.restart(|_| ());
                world.log.push("backup".to_owned());
            }
            world.step(&server, &mut random);
        }
        let (backup, known) = backup.expect("a backup");
        // A call that runs is removed when its end is known, or after a day.
        server.advance(DAY + HOUR);
        server.restart(|_| ());
        let calls = &world.calls[..known];
        let (before, john_before, held) = look(&mut server, calls);
        server.restart(|files| files.restore(&backup));
        let (after, john_after, _) = look(&mut server, calls);
        for ((call, before), after) in calls.iter().zip(&before).zip(&after) {
            let what = format!("{seed}: {call}\n{before:?}\n{after:?}\n{:#?}", world.log);
            assert!(after.allowed.is_subset(&before.allowed), "allowed: {what}");
            assert!(after.bases.is_subset(&before.bases), "offered: {what}");
            assert!(before.is_there || !after.is_there, "deleted: {what}");
            assert!(!held.contains(call) || after.is_there, "on hold: {what}");
        }
        assert!(john_before > 0 || john_after == 0, "{seed}: erased\n{:#?}", world.log);
        server.stop();
        for place in [Some(server.files.place.as_path()), backup.parent()].into_iter().flatten() {
            std::fs::remove_dir_all(place).expect("removed");
        }
    }
}
