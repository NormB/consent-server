// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Whatever happened after a backup: with it in the place of the database, nothing is allowed that
//! was not, and nothing is there again that was deleted. The sequences are random, and the same in
//! each run.

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{DAY, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, Outcome, Server};
use serde_json::{Value, json};

const RULES: &str = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.transcribe]
about = 'participant'
[purpose.train]
about = 'person'
level = 0
allow_weak = true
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
const STEPS: u64 = 40;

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

/// The people. Jane is on file only later, or never, and the clerk is staff.
const JANE: &str = "per_jane";
const CLERK: &str = "clerk";
const PURPOSES: [&str; 4] = ["record", "transcribe", "train", "call-data"];

/// When somebody last said no and yes to each purpose, as the number of a step. 0 is never.
#[derive(Default, Clone, Copy)]
struct Said {
    no: [u64; PURPOSES.len()],
    yes: [u64; PURPOSES.len()],
}

/// Whoever is in a call.
#[derive(Default, Clone)]
struct Line {
    name: Option<&'static str>,
    /// The name that was taken off it.
    had: Option<&'static str>,
    has_login: bool,
    said: Said,
}

/// What was done so far, and what has to be a no because of it.
#[derive(Default)]
struct World {
    /// Whether it is enough that one of them agrees.
    is_one: bool,
    calls: Vec<String>,
    lines: BTreeMap<String, Vec<Line>>,
    /// What people said for all of their calls.
    people: BTreeMap<&'static str, Said>,
    on_file: BTreeSet<&'static str>,
    /// Each with its call, its line and the day.
    references: Vec<(String, String, usize, String)>,
    /// Each with the line from which it came.
    disputes: Vec<(String, String, usize)>,
    /// When John last got a message to which he has not said NO.
    asked: Option<u64>,
    /// How many days each yes lasts. If they differed, a yes that ends sooner than the one whose
    /// place it took could be missing in the copy, and that is no stop.
    days: u64,
    now: u64,
    /// What was done, for the message of a test that fails.
    log: Vec<String>,
}

impl World {
    /// Does one random thing. What the server refuses is refused.
    fn step(&mut self, server: &mut Server, random: &mut Random) {
        self.now += 1;
        let what = random.below(23);
        let call = random.one_of(&self.calls).cloned().unwrap_or_default();
        let party = [0, 0, 2][usize::try_from(random.below(3)).expect("a place")];
        self.log.push(format!("{}: {what} {call} {party}", self.now));
        let done = match what {
            0 | 1 => return self.call(server, random),
            2 | 3 | 15 => return self.answer(server, random, &call, party),
            4 | 16 => {
                let purpose = random.one_of(&[None, Some("record"), Some("train")]);
                self.withdraw(server, &call, party, purpose.copied().flatten())
            }
            5 | 6 => self.with_reference(server, random, what == 5),
            7 => {
                let about = if random.below(2) == 0 { Some(&call) } else { None };
                let body = json!({"session": call, "party": party, "about": about});
                let answer = server.post("website", "/v1/disputes", &body);
                if let Ok(answer) = &answer {
                    let id = answer["dispute"].as_str().expect("a name").to_owned();
                    self.disputes.push((id, call, party));
                }
                answer
            }
            8 | 17 => self.close(server, random, &call),
            9 => {
                let body = json!({"by": "x", "reason": "billing"});
                server.post("staff", &format!("/v1/sessions/{call}/hold"), &body)
            }
            10 => {
                server.post("staff", &format!("/v1/sessions/{call}/hold/end"), &json!({"by": "x"}))
            }
            11 => {
                let body = json!({"session": call, "party": party});
                server.post("website", "/v1/objections", &body)
            }
            12 => match random.below(4) {
                0 => self.erase(server, JOHN),
                1 => self.stop_and_forget(server, random),
                _ => server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})),
            },
            13 => return self.wrong_clock(server, random, &call),
            18 => return self.join(server, random, &call),
            19 => self.name_line(server, random, &call, party),
            20 => return self.file_person(server, random),
            21 => return self.reply_no(server),
            22 => return self.misfit(server, random, &call),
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
            assert!(status < 500 || code == "not-ready", "{code}: {:#?}", self.log);
        }
    }

    fn line(&mut self, call: &str, party: usize) -> Option<&mut Line> {
        self.lines.get_mut(call)?.get_mut(party)
    }

    /// Somebody on a line said no to these purposes, and for all of their calls if that `reached`
    /// the person.
    fn said_no(&mut self, call: &str, party: usize, purposes: &[usize], reached: bool) {
        let now = self.now;
        let line = self.lines.get_mut(call).and_then(|lines| lines.get_mut(party));
        let Some(line) = line else { return };
        let name = line.name.filter(|_| reached);
        for purpose in purposes {
            line.said.no[*purpose] = now;
            if let Some(name) = name {
                self.people.entry(name).or_default().no[*purpose] = now;
            }
        }
    }

    fn withdraw(
        &mut self,
        server: &Server,
        call: &str,
        party: usize,
        purpose: Option<&str>,
    ) -> Outcome {
        let stop = json!({"session": call, "party": party, "purpose": purpose});
        let answer = server.post("website", "/v1/withdrawals", &stop)?;
        self.said_no(call, party, &numbers(purpose), answer["reached"] == "person");
        Ok(answer)
    }

    /// Whoever has the reference of a call takes it back, or wants it deleted.
    fn with_reference(&mut self, server: &Server, random: &mut Random, delete: bool) -> Outcome {
        let Some((reference, call, party, day)) = random.one_of(&self.references).cloned() else {
            return Ok(Value::Null);
        };
        let body = json!({"reference": reference, "call_date": day, "delete": delete});
        let answer = server.post("website", "/v1/withdrawals", &body)?;
        self.said_no(&call, party, &numbers(None), false);
        Ok(answer)
    }

    fn close(&mut self, server: &Server, random: &mut Random, call: &str) -> Outcome {
        let Some((dispute, from, party)) = random.one_of(&self.disputes).cloned() else {
            return Ok(Value::Null);
        };
        let path = format!("/v1/disputes/{dispute}");
        let found = server.send("staff", "GET", &path, &Value::Null)?;
        let is_other = random.below(3) > 0;
        let outcome = if is_other { "other-person" } else { "same-person" };
        // One that staff found there, or any one.
        let of_person = found["calls"].as_array().map_or(&[][..], Vec::as_slice);
        let named = random.one_of(of_person).and_then(|one| one["session"].as_str());
        let named = if random.below(4) == 0 { call } else { named.unwrap_or(call) };
        let body = json!({"by": "x", "reason": "x", "outcome": outcome, "calls": [named]});
        // Without a person it is about whomever the line is taken for, if that is somebody.
        let of_line = self.line(&from, party).and_then(|line| line.name);
        let whom = found["person"].as_str().or(of_line);
        let answer = server.post("staff", &format!("{path}/close"), &body)?;
        if is_other {
            for line in self.lines.get_mut(named).into_iter().flatten() {
                if line.name.is_some() && line.name == whom {
                    line.had = line.name.take();
                }
            }
        }
        self.check(server, "after a dispute was closed");
        Ok(answer)
    }

    /// The name goes. What was taken back in it still holds for each line that had it.
    fn erase(&mut self, server: &Server, person: &'static str) -> Outcome {
        let path = format!("/v1/people/{person}");
        let answer = server.send("customers", "DELETE", &path, &Value::Null)?;
        let said = self.people.remove(person).unwrap_or_default();
        for line in self.lines.values_mut().flatten().filter(|line| line.name == Some(person)) {
            line.had = line.name.take();
            for (own, theirs) in line.said.no.iter_mut().zip(said.no) {
                *own = theirs.max(*own);
            }
        }
        self.on_file.remove(person);
        if person == JOHN {
            self.asked = None;
        }
        self.check(server, "after an erasure");
        Ok(answer)
    }

    /// John agrees in one call, takes back everything in another one, and wants to be forgotten.
    /// Single random steps hardly ever come in this order.
    fn stop_and_forget(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let is_ready = server.get("recorder", "/health")["ready"] == true;
        if !is_ready || !self.on_file.contains(JOHN) {
            return self.erase(server, JOHN);
        }
        // Nothing may keep him on file.
        for call in names(server, "SELECT id FROM session WHERE hold IS NOT NULL") {
            server.post("staff", &format!("/v1/sessions/{call}/hold/end"), &json!({"by": "x"}))?;
        }
        let close = json!({"by": "x", "reason": "x", "outcome": "same-person"});
        for dispute in names(server, OPEN_DISPUTES) {
            server.post("staff", &format!("/v1/disputes/{dispute}/close"), &close)?;
        }
        let agreed = self.call_of(server, random, Some(JOHN))?;
        // There is not always a third line. If that one is enough, John can have said nothing here.
        // An old no of his would count: nothing has to show that this line is his.
        let is_silent = self.is_one
            && self.lines[&agreed].len() > 2
            && self.people.get(JOHN).is_none_or(|said| said.no[0] == 0)
            && random.below(2) == 0;
        let first = if is_silent { 2 } else { 0 };
        for place in first..3 {
            self.say(server, &agreed, place, &json!({"record": true}), "key-press", false);
        }
        assert!(is_allowed(server, &agreed, "record"), "{:#?}", self.log);
        self.now += 1;
        let other = self.call_of(server, random, Some(JOHN))?;
        self.withdraw(server, &other, 0, None)?;
        let done = self.erase(server, JOHN);
        assert!(done.is_ok(), "{done:?}: {:#?}", self.log);
        done
    }

    /// For a while the clock is months or years off, and in that time somebody can still stop.
    fn wrong_clock(&mut self, server: &Server, random: &mut Random, call: &str) {
        let days = i64::try_from(30 + random.below(800)).expect("a number");
        let days = if random.below(2) == 0 { days } else { -days };
        server.advance(days * DAY);
        let stop = json!({"session": call, "party": 0});
        let path = random.one_of(&["/v1/withdrawals", "/v1/objections", "/v1/disputes"]);
        let path = path.expect("an address");
        // There can be no call yet.
        let done = server.post("website", path, &stop);
        assert!(!matches!(done, Err((500.., _))), "a stop counts: {done:?}: {:#?}", self.log);
        if let (Ok(answer), true) = (done, path.ends_with("withdrawals")) {
            self.said_no(call, 0, &numbers(None), answer["reached"] == "person");
        }
        server.advance(-days * DAY);
    }

    /// The stop log is an older one, so the server is closed. Nothing but the word of a member of
    /// staff opens it, and until then somebody can stop and have data removed.
    fn misfit(&mut self, server: &mut Server, random: &mut Random, call: &str) {
        let path = server.files.place.join("stop-log").join("stops.log");
        let older = std::fs::read(&path).expect("the stop log");
        let _ = self.withdraw(server, call, 0, None);
        let now = std::fs::read(&path).expect("the stop log");
        if now.len() == older.len() {
            return;
        }
        server.restart(|_| std::fs::write(&path, older).expect("written"));
        let _ = if random.below(3) == 0 {
            self.erase(server, JOHN)
        } else {
            self.with_reference(server, random, true)
        };
        server.restart(|_| ());
        let is_ready = server.get("recorder", "/health")["ready"] == true;
        assert!(!is_ready, "nobody has looked at it: {:#?}", self.log);
        server.confirm_time();
    }

    /// A call of John, on a line that he confirms or not, of the clerk, or of somebody without a
    /// name.
    fn call(&mut self, server: &Server, random: &mut Random) {
        let first = random.one_of(&[Some(JOHN), Some(JOHN), None, None, Some(CLERK)]).copied();
        // After an erasure nobody knows John.
        let _ = self.call_of(server, random, first.flatten());
    }

    fn call_of(
        &mut self,
        server: &Server,
        random: &mut Random,
        name: Option<&'static str>,
    ) -> Result<String, (u16, String)> {
        let has_login = name == Some(CLERK) && random.below(3) > 0;
        let number = if name == Some(JOHN) { JOHNS_NUMBER } else { JANES_NUMBER };
        let person = json!({
            "kind": "human", "taken_for": name, "number": number, "staff_login": has_login,
        });
        let mut parties = vec![person, json!({"kind": "machine"})];
        let mut lines = vec![Line { name, has_login, ..Line::default() }, Line::default()];
        if random.below(2) == 0 {
            let name = random.one_of(&[None, Some(CLERK)]).copied().flatten();
            parties.push(json!({"kind": "human", "taken_for": name}));
            lines.push(Line { name, ..Line::default() });
        }
        let body = json!({"parties": parties});
        let answer = server.post("switchboard", "/v1/sessions", &body)?;
        let call = answer["session"].as_str().expect("a name").to_owned();
        if name == Some(JOHN)
            && random.below(3) > 0
            && let Ok(code) = server.confirm(&call, &json!({"party": 0, "link": true}))
        {
            self.asked = Some(server.now());
            if random.below(4) > 0 {
                server.reply(JOHNS_NUMBER, &format!("{} {code}", server.word()));
            }
        }
        self.lines.insert(call.clone(), lines);
        self.calls.push(call.clone());
        Ok(call)
    }

    /// Somebody joins, and something of the report can be wrong.
    fn join(&mut self, server: &Server, random: &mut Random, call: &str) {
        let name = random.one_of(&[None, Some(JOHN), Some(JANE), Some(CLERK)]).copied().flatten();
        let number = if random.below(3) == 0 { "anonymous" } else { JANES_NUMBER };
        let body = json!({"kind": "human", "taken_for": name, "number": number});
        let done = server.post("switchboard", &format!("/v1/sessions/{call}/parties"), &body);
        let is_there = match &done {
            Ok(_) => true,
            Err((_, code)) => ["bad-number", "unknown-person"].contains(&code.as_str()),
        };
        if let (true, Some(lines)) = (is_there, self.lines.get_mut(call)) {
            let name = name.filter(|name| self.on_file.contains(name));
            lines.push(Line { name, ..Line::default() });
        }
    }

    /// It is said later who is on a line, and something else of the report can be wrong.
    ///
    /// A line that had a name gets only that one again. `said_no` takes each repeated no for a new
    /// one, and the server does not file it in two cases (a limit in the changelog of 0.3.3):
    /// (a) a line with a name repeats its no after a yes of somebody else for all of their calls,
    /// and then gets the name of that person;
    /// (b) a person repeats a no for all calls after a line with another name agreed, and then that
    /// line gets the name of this person.
    fn name_line(
        &mut self,
        server: &Server,
        random: &mut Random,
        call: &str,
        party: usize,
    ) -> Outcome {
        let name = random.one_of(&[JOHN, JANE]).copied().expect("a name");
        if self.line(call, party).and_then(|line| line.had).is_some_and(|had| had != name) {
            return Ok(Value::Null);
        }
        let mut body = json!({"taken_for": name});
        if random.below(3) == 0 {
            body["kind"] = "human".into();
        }
        let path = format!("/v1/sessions/{call}/parties/{party}");
        let done = server.post("switchboard", &path, &body);
        let is_known = self.on_file.contains(name);
        if (done.is_ok() || matches!(done, Err((409, _))))
            && let Some(line) = self.line(call, party)
            && is_known
        {
            line.name = line.name.or(Some(name));
        }
        done
    }

    /// The customer system files Jane, or John again.
    fn file_person(&mut self, server: &Server, random: &mut Random) {
        let (name, number) =
            if random.below(3) == 0 { (JOHN, JOHNS_NUMBER) } else { (JANE, JANES_NUMBER) };
        let body = json!({"contacts": [{"kind": "personal-mobile", "value": number}]});
        if server.send("customers", "PUT", &format!("/v1/people/{name}"), &body).is_ok() {
            self.on_file.insert(name);
        }
    }

    /// John says that a message was not for him. For a day that opens a dispute, whatever became
    /// of the call.
    fn reply_no(&mut self, server: &Server) {
        let is_late = |at: u64| server.now().saturating_sub(at) > 23 * 60 * 60 * 1000;
        let result = server.reply(JOHNS_NUMBER, "NO");
        if self.asked.take().is_some_and(|at| !is_late(at)) {
            assert_eq!(result, "disputed", "{:#?}", self.log);
        }
        if result == "disputed" {
            for id in names(server, OPEN_DISPUTES) {
                if !self.disputes.iter().any(|one| one.0 == id) {
                    // It names John, so it does not matter from where it came.
                    self.disputes.push((id, String::new(), 0));
                }
            }
        }
    }

    /// Somebody says yes or no, to this call or to all.
    fn answer(&mut self, server: &Server, random: &mut Random, call: &str, party: usize) {
        let mut answers = json!({});
        for purpose in &PURPOSES[..3] {
            if random.below(4) > 0 {
                answers[*purpose] = (random.below(4) > 0).into();
            }
        }
        let is_all = random.below(2) == 0;
        let by = if random.below(6) == 0 { "nodding" } else { "key-press" };
        self.say(server, call, party, &answers, by, is_all);
    }

    /// What is wrong with the request keeps no no from counting.
    fn say(
        &mut self,
        server: &Server,
        call: &str,
        party: usize,
        answers: &Value,
        by: &str,
        is_all: bool,
    ) {
        let body = json!({
            "party": party, "answers": answers, "by": by, "at": server.time(),
            "prompt": {"id": "p", "version": 1, "language": "en"},
            "scope": if is_all { "all" } else { "this" }, "days": self.days,
        });
        let path = format!("/v1/sessions/{call}/evidence");
        let done = server.post("switchboard", &path, &body);
        if matches!(done, Err((404, _))) {
            return;
        }
        let of = |yes: bool| -> Vec<usize> {
            (0..PURPOSES.len()).filter(|one| answers[PURPOSES[*one]] == yes).collect()
        };
        let now = self.now;
        let Some(line) = self.line(call, party) else { return };
        let name = line.name;
        let is_reached = is_all && (name != Some(CLERK) || line.has_login);
        self.said_no(call, party, &of(false), is_reached);
        let Ok(answer) = done else { return };
        for purpose in of(true) {
            // A yes in a name counts for each line that has it.
            for line in self.lines.get_mut(call).into_iter().flatten() {
                if name.is_some() && line.name == name {
                    line.said.yes[purpose] = now;
                }
            }
            if let Some(line) = self.line(call, party) {
                line.said.yes[purpose] = now;
            }
            if let Some(name) = name.filter(|_| is_all) {
                self.people.entry(name).or_default().yes[purpose] = now;
            }
        }
        if let Some(reference) = answer["reference"].as_str() {
            let day = server.time()[..10].to_owned();
            self.references.push((reference.to_owned(), call.to_owned(), party, day));
        }
    }

    /// The purposes that are a no for this call, because somebody in it said no and has not said
    /// yes since. There can be other reasons.
    fn refused(&self, call: &str) -> BTreeSet<&'static str> {
        let lines = self.lines.get(call).into_iter().flatten();
        let refused = lines.flat_map(|line| {
            let person = line.name.and_then(|name| self.people.get(name));
            let person = person.copied().unwrap_or_default();
            (0..PURPOSES.len()).filter(move |one| {
                let no = line.said.no[*one].max(person.no[*one]);
                no > line.said.yes[*one].max(person.yes[*one])
            })
        });
        refused.map(|one| PURPOSES[one]).collect()
    }

    /// Whether the server says no wherever somebody did.
    fn check(&self, server: &Server, when: &str) {
        for call in &self.calls {
            for purpose in self.refused(call) {
                let what = || format!("{when}: {purpose} in {call}\n{:#?}", self.log);
                assert!(!is_allowed(server, call, purpose), "{}", what());
            }
        }
    }
}

/// The places of this purpose, or of all, in [`PURPOSES`].
fn numbers(purpose: Option<&str>) -> Vec<usize> {
    (0..PURPOSES.len()).filter(|one| purpose.is_none_or(|word| PURPOSES[*one] == word)).collect()
}

const OPEN_DISPUTES: &str = "SELECT id FROM dispute WHERE closed IS NULL";

/// The names that a query finds in the database of a server that runs.
fn names(server: &Server, sql: &str) -> Vec<String> {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let mut statement = database.prepare(sql).expect("a query");
    let found = statement.query_map([], |row| row.get(0)).expect("an answer");
    found.collect::<Result<_, _>>().expect("the names")
}

fn is_allowed(server: &Server, call: &str, purpose: &str) -> bool {
    let body = json!({"purpose": purpose, "session": call, "used_by": "x"});
    server.post("recorder", "/v1/decisions", &body).unwrap_or_default()["allow"] == true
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
        let allowed = PURPOSES[..3].iter().copied().filter(|one| is_allowed(server, call, one));
        let body = json!({"purpose": "call-data", "session": call, "used_by": "x"});
        let answer = server.post("recorder", "/v1/decisions", &body).unwrap_or_default();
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
        let one = RULES.replace("\nabout = ", "\nparties = 'one'\nabout = ");
        let rules = if seed % 2 == 1 { &one } else { RULES };
        let mut server = Server::plain("random", rules);
        server.john_is_known();
        server.confirm_time();
        let clerk = json!({"contacts": [], "staff": true});
        server.send("customers", "PUT", &format!("/v1/people/{CLERK}"), &clerk).expect("a person");
        let (is_one, days) = (seed % 2 == 1, 1 + random.below(60));
        let mut world = World { is_one, days, ..World::default() };
        world.on_file.extend([JOHN, CLERK]);
        let backup_at = random.below(STEPS);
        let mut backup = None;
        for step in 0..STEPS {
            if step == backup_at {
                server.stop();
                backup = Some((server.files.back_up(), world.calls.len()));
                server.restart(|_| ());
                world.log.push("backup".to_owned());
            }
            world.step(&mut server, &mut random);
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
            for seen in [before, after] {
                assert!(world.refused(call).is_disjoint(&seen.allowed), "refused: {what}");
            }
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
