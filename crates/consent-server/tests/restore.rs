// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Whatever happened after a backup: with it in the place of the database, nothing is allowed that
//! was not, and nothing is there again that was deleted. The sequences are random, and the same in
//! each run. The witness of the server says for each yes whether it may go out.

mod common;
mod extended;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Mutex, PoisonError};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{DAY, Files, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, Outcome, Sent, Server, why};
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
[[prompt]]
id = 'p'
version = 1
purposes = ['record', 'transcribe', 'train', 'call-data']
[[prompt]]
id = 'p'
version = 2
purposes = ['record', 'train']
[[prompt]]
id = 'record-en'
version = 3
purposes = ['record', 'transcribe', 'train', 'call-data']
[keep]
call_days = 5
record_days = 10
";

/// The same for the witness: what each text asks for.
const TEXTS: &str = "p 1 record transcribe train call-data; p 2 record train; \
                     record-en 3 record transcribe train call-data";

/// How many sequences there are, and how many steps one has. `CONSENT_SEQUENCES` is another number
/// of sequences: after a change of what is kept, run some hundred with a release build. With more
/// steps in `CONSENT_STEPS` a sequence also has more copies, and puts back more of them.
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
const TEXT_MESSAGE: &str = "text-message";
const NEW_CALL: &str = "new-call";
const PURPOSES: [&str; 4] = ["record", "transcribe", "train", "call-data"];

/// Whoever is in a call.
#[derive(Default, Clone)]
struct Line {
    name: Option<&'static str>,
}

/// What was done so far, as far as the next steps need it.
#[derive(Default)]
struct World {
    calls: Vec<String>,
    lines: BTreeMap<String, Vec<Line>>,
    on_file: BTreeSet<&'static str>,
    /// Each line whose name was refused because a release had taken the person off file.
    refused: Vec<(String, usize, &'static str)>,
    /// Each with its call and the day.
    references: Vec<(String, String, String)>,
    /// Each with the line from which it came.
    disputes: Vec<(String, String, usize)>,
    /// When John was last asked, on each channel.
    asked: BTreeMap<&'static str, u64>,
    /// What somebody could still answer, with the channel and their number.
    unsaid: Vec<(&'static str, &'static str, String)>,
    /// For each request that the server keeps back in this test, how many it had got before.
    held_at: Vec<usize>,
    /// Two calls of John that both copies have, and one that only the second one has.
    both: Vec<String>,
    /// One in which he took back everything, and does it again after the second copy.
    again: Option<String>,
    /// The same one, and another one that only the second copy has. In the end it was not him.
    not_him: Option<[String; 2]>,
    /// The last number of the journal when he said a no again before the second copy was made. When
    /// the same number is the last one of the other journal, he says it again there.
    number: u64,
    /// A call that both copies have. Only the second one has his yes for 60 days in it, and then he
    /// says yes for one day in the first one.
    cut_down: Option<(String, bool)>,
    /// A call with a no, and later a yes in the second copy alone. Beside the first copy it is said
    /// again, and the call goes for its age.
    aged: Option<String>,
    /// How many days the last yes was for, and for how much. After a restore an earlier one for more
    /// must not count again.
    days: u64,
    detail: &'static str,
    /// Whoever takes something back says yes again at once, which does not end that.
    is_hasty: bool,
    /// By how much the clock of one switchboard is ahead of ours, in milliseconds. That of the other
    /// one is as much behind. Each has every second call. And whether they send no time with a no.
    ahead: i64,
    is_untimed: bool,
    /// A closed server was released.
    has_new_log: bool,
    /// How often what each request did was missing in a copy that was put back, by what else was
    /// wrong then.
    lost: BTreeMap<String, u64>,
    /// What was done, for the message of a test that fails.
    log: Vec<String>,
    /// What there was before a copy was put back.
    before: Option<extended::Before>,
    /// Copies of a time at which the clock was ahead.
    ahead_copies: Vec<Copy>,
    /// The deleted calls that came back with a lost stop log and could not be deleted again, each with
    /// how many requests there were by then.
    let_go: BTreeMap<String, usize>,
    /// How far the recorder has read its list.
    read: std::cell::RefCell<Option<String>>,
}

impl World {
    /// Does one random thing. What the server refuses is refused.
    fn step(&mut self, server: &mut Server, random: &mut Random) {
        if extended::is_new() && random.below(5) == 0 {
            return self.new_step(server, random);
        }
        let what = random.below(46);
        self.is_hasty = random.below(3) == 0;
        self.is_untimed = random.below(3) == 0;
        let call = random.one_of(&self.calls).cloned().unwrap_or_default();
        let party = [0, 0, 2][usize::try_from(random.below(3)).expect("a place")];
        self.log.push(format!("{what} {call} {party}"));
        let done = match what {
            0 | 1 => return self.call(server, random),
            2 | 3 | 15 => return self.answer(server, random, &call, party),
            4 | 16 => {
                let purpose = random.one_of(&[None, Some("record"), Some("train")]);
                withdraw(server, &call, party, purpose.copied().flatten())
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
                let body = extended::hold(random, "billing");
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
            23 => {
                let path = format!("/v1/sessions/{call}/parties/{party}/left");
                let ago = if extended::is_new() { random.below(3) * 60_000 } else { 0 };
                let at = common::text(server.now() - ago);
                let body = if ago > 0 { json!({"at": at}) } else { json!({}) };
                server.post("switchboard", &path, &body)
            }
            18 => return self.join(server, random, &call),
            19 => self.name_line(server, random, &call, party),
            20 => return self.file_person(server, random),
            21 => {
                let channel = random.one_of(&[TEXT_MESSAGE, TEXT_MESSAGE, NEW_CALL]);
                return self.reply_no(server, channel.expect("a channel"));
            }
            22 => return self.misfit(server, random, &call),
            24 => return Self::say_twice(server, random, &call, party),
            25 => return self.say_badly(server, random, &call, party),
            26 => return crash(server, random),
            27 => self.say_no_again(server, random),
            28 => self.late_reply(server, random),
            30 => self.one_finding(server, random),
            31..=33 => return self.twice(server, random),
            34..=36 => return self.hold_back(server, random, &call, party),
            37 | 38 => return self.deliver_late(server, random),
            39 | 40 => return self.ask(server, random, &call, party),
            41 | 42 => self.two_findings(server, random),
            43 | 44 => self.two_switchboards(server, random),
            _ => {
                let days = i64::try_from(random.below(6)).expect("a number");
                server.advance(days * DAY + 2 * HOUR);
                // After a week without an entry somebody has to confirm the time, sooner or later.
                if !server.is_ready() && random.below(4) > 0 {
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

    /// Whoever has the reference of a call takes it back, or wants it deleted.
    fn with_reference(&mut self, server: &Server, random: &mut Random, delete: bool) -> Outcome {
        let Some((reference, _, day)) = random.one_of(&self.references).cloned() else {
            return Ok(Value::Null);
        };
        let body = json!({"reference": reference, "call_date": day, "delete": delete});
        server.post("website", "/v1/withdrawals", &body)
    }

    fn close(&mut self, server: &Server, random: &mut Random, call: &str) -> Outcome {
        let Some((dispute, from, party)) = random.one_of(&self.disputes).cloned() else {
            return Ok(Value::Null);
        };
        let path = format!("/v1/disputes/{dispute}");
        let found = server.send("staff", "GET", &path, &Value::Null)?;
        let is_other = random.below(3) > 0;
        let outcome = if is_other { "other-person" } else { "same-person" };
        // Some that staff found there, or any one.
        let of_person = found["calls"].as_array().map_or(&[][..], Vec::as_slice);
        let of_person: Vec<_> =
            of_person.iter().filter_map(|one| one["session"].as_str()).collect();
        let mut named = Vec::new();
        for _ in 0..=random.below(3) {
            named.extend(random.one_of(&of_person).copied());
        }
        if named.is_empty() || random.below(4) == 0 {
            named.push(call);
        }
        // Each once, in the order in which they were found.
        let mut known = BTreeSet::new();
        named.retain(|call| known.insert(*call));
        let mut body = json!({"by": "x", "reason": "x", "outcome": outcome, "calls": named});
        // Without a person it is about whomever the line is taken for, if that is somebody.
        let of_line = self.line(&from, party).and_then(|line| line.name);
        let whom = found["person"].as_str().or(of_line);
        let path = format!("{path}/close");
        let mut answer = server.post("staff", &path, &body);
        if matches!(&answer, Err((_, code)) if code == "which-lines") {
            let mut lines = Vec::new();
            for call in &named {
                let there: Vec<_> =
                    self.lines.get(*call).into_iter().flatten().enumerate().collect();
                let theirs = |(_, line): &(usize, &Line)| line.name.is_some() && line.name == whom;
                let theirs: Vec<_> = there.into_iter().filter(theirs).map(|(at, _)| at).collect();
                lines
                    .extend(random.one_of(&theirs).map(|at| json!({"session": call, "party": at})));
            }
            body["lines"] = lines.into();
            answer = server.post("staff", &path, &body);
        }
        let answer = answer?;
        for named in named.iter().filter(|_| is_other) {
            // In its own call one without a person is about its line alone.
            let alone = (found["person"].is_null() && *named == from).then_some(party);
            for (place, line) in self.lines.get_mut(*named).into_iter().flatten().enumerate() {
                let is_chosen = body["lines"].as_array().is_none_or(|lines| {
                    let line = json!({"session": named, "party": place});
                    lines.contains(&line) || !lines.iter().any(|one| one["session"] == *named)
                });
                let is_meant = is_chosen && alone.is_none_or(|party| party == place);
                if is_meant && line.name.is_some() && line.name == whom {
                    line.name = None;
                }
            }
        }
        self.ask_all(server);
        Ok(answer)
    }

    /// The name goes. What was taken back in it still holds for each line that had it.
    fn erase(&mut self, server: &Server, person: &'static str) -> Outcome {
        let path = format!("/v1/people/{person}");
        let answer = server.send("customers", "DELETE", &path, &Value::Null)?;
        for line in self.lines.values_mut().flatten().filter(|line| line.name == Some(person)) {
            line.name = None;
        }
        self.on_file.remove(person);
        if person == JOHN {
            self.asked.clear();
        }
        // The file is written anew before the answer, unless that says something else.
        let [ours, theirs] = acts_with(&server.files.place, person);
        let theirs = if answer["second_copy"] == true { theirs } else { 0 };
        assert_eq!([ours, theirs], [0, 0], "acts that name {person}: {:#?}", self.log);
        self.ask_all(server);
        Ok(answer)
    }

    /// John agrees in one call, takes back everything in another one, and wants to be forgotten.
    /// Single random steps hardly ever come in this order.
    fn stop_and_forget(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let is_ready = server.is_ready();
        if is_ready {
            // A release can have taken him off file.
            self.file_as(server, JOHN, JOHNS_NUMBER);
        }
        if !is_ready || !self.on_file.contains(JOHN) {
            return self.erase(server, JOHN);
        }
        // Nothing may keep him on file.
        for call in names(server, "SELECT id FROM session WHERE hold IS NOT NULL ORDER BY rowid") {
            server.post("staff", &format!("/v1/sessions/{call}/hold/end"), &json!({"by": "x"}))?;
        }
        let sql = "SELECT id FROM session WHERE stories IS NOT NULL ORDER BY rowid";
        for call in names(server, sql) {
            let end = json!({"by": "x", "reason": "two-stories"});
            server.post("staff", &format!("/v1/sessions/{call}/hold/end"), &end)?;
        }
        let close = json!({"by": "x", "reason": "x", "outcome": "same-person"});
        for dispute in names(server, OPEN_DISPUTES) {
            // Staff read whose it is before they close it.
            server.send("staff", "GET", &format!("/v1/disputes/{dispute}"), &Value::Null)?;
            server.post("staff", &format!("/v1/disputes/{dispute}/close"), &close)?;
        }
        self.is_hasty = false;
        let agreed = self.call_of(server, random, Some(JOHN))?;
        // Mostly he said nothing here, and with some rules the third line is enough. An old no of
        // his can count: nothing has to show that this line is his.
        let first = if random.below(2) == 0 { 2 } else { 0 };
        for first in [first, 0, 0] {
            // The second line is a program. If somebody agreed to more, its yes for less is a no.
            for place in (first..3).filter(|place| *place != 1) {
                self.say(server, &agreed, place, &json!({"record": true}), "key-press", false);
            }
            if is_allowed(server, &agreed, "record") {
                break;
            }
            // A no by a wrong clock has the time of the first yes when it is right again.
            server.advance(21 * common::SECOND);
        }
        assert!(is_allowed(server, &agreed, "record"), "{:#?}", self.log);
        let other = self.call_of(server, random, Some(JOHN))?;
        withdraw(server, &other, 0, None)?;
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
        server.advance(-days * DAY);
    }

    /// The stop log is an older one or lacks a file, so the server is closed. Nothing but the word of a member of
    /// staff opens it. Until then somebody can stop, and nothing is removed.
    fn misfit(&mut self, server: &mut Server, random: &mut Random, call: &str) {
        let path = server.files.place.join("stop-log").join("stops.log");
        let older = std::fs::read(&path).expect("the stop log");
        let _ = withdraw(server, call, 0, None);
        let now = std::fs::read(&path).expect("the stop log");
        if now.len() == older.len() {
            return;
        }
        let is_older = random.below(2) == 0;
        // Or the noes that were said again are missing, and the rest fits.
        let older = if is_older { older } else { now };
        server.restart(|_| {
            if is_older {
                std::fs::write(&path, &older).expect("written");
            } else {
                std::fs::remove_file(path.with_file_name("repeated.log")).expect("removed");
            }
        });
        let _ = withdraw(server, call, 0, None);
        self.ask_closed(server, random, call);
        assert!(std::fs::read(&path).expect("the stop log") == older, "{:#?}", self.log);
        server.restart(|_| ());
        let is_ready = server.is_ready();
        assert!(!is_ready, "nobody has looked at it: {:#?}", self.log);
        server.release("current");
    }

    /// What a closed server refuses, and what it takes.
    fn ask_closed(&mut self, server: &Server, random: &mut Random, call: &str) {
        let refused = Err((503, "not-ready".to_owned()));
        let john = format!("/v1/people/{JOHN}");
        assert_eq!(self.erase(server, JOHN), refused, "{:#?}", self.log);
        let changed = server.send("customers", "PUT", &john, &json!({"contacts": []}));
        assert_eq!(changed, refused, "{:#?}", self.log);
        for _ in 0..if extended::is_new() { 1 + random.below(3) } else { 0 } {
            self.ask_closed_more(server, random, call);
        }
        for _ in 0..=random.below(3) {
            if extended::is_new() && random.below(2) == 0 {
                self.ask_closed_more(server, random, call);
                continue;
            }
            let what = random.below(10);
            self.log.push(format!("  and to the closed server: {what}"));
            match what {
                0 | 1 => _ = self.with_reference(server, random, true),
                2 => {
                    let body = extended::hold(random, "legal-hold");
                    _ = server.post("staff", &format!("/v1/sessions/{call}/hold"), &body);
                }
                3 => self.join(server, random, call),
                4 => {
                    let left = format!("/v1/sessions/{call}/parties/0/left");
                    _ = server.post("switchboard", &left, &json!({}));
                }
                _ => self.say_no_closed(server, what, call),
            }
        }
    }

    /// John says no to a closed server that has him as he was before he was erased. Or it hears that
    /// his line is Jane's.
    fn say_no_anew(&mut self, server: &Server, random: &mut Random, call: &str) {
        let how = random.below(4);
        self.log.push(format!("  and John, who is on file anew, says no: {how}"));
        *self
            .lost
            .entry(format!("on file anew, and said to a closed server: {how}"))
            .or_default() += 1;
        if how == 0 {
            return self.say_no_closed(server, 6, call);
        }
        if how == 3 {
            // The lost part has his name for this line.
            let _ = self.name_as(server, call, 0, JANE, false);
            return;
        }
        self.join_as(server, call, Some(JOHN), JOHNS_NUMBER);
        let place = self.lines.get(call).map_or(0, |lines| lines.len().saturating_sub(1));
        let line = json!({"session": call, "party": place});
        let path = if how == 1 { "/v1/disputes" } else { "/v1/withdrawals" };
        let _ = server.post("website", path, &line);
        self.find_disputes(server);
    }

    /// A closed server takes each no, however it comes.
    fn say_no_closed(&mut self, server: &Server, what: u64, call: &str) {
        let line = json!({"session": call, "party": 0});
        let answer = match what {
            5 => reply(server, TEXT_MESSAGE, JOHNS_NUMBER, "STOP"),
            6 => reply(server, TEXT_MESSAGE, JOHNS_NUMBER, "NO"),
            7 => server.post("website", "/v1/objections", &line),
            8 => server.post("website", "/v1/disputes", &line),
            _ => {
                let path = format!("/v1/sessions/{call}/parties/0");
                server.post("switchboard", &path, &json!({"child": true}))
            }
        };
        // It says so if its copy lacks the line. Nothing is left of one whose data was removed.
        let is_taken = match &answer {
            Err((503, code)) => code == "not-ready" && !has_line(server, call),
            Err((status, _)) => *status < 500,
            Ok(_) => true,
        };
        assert!(is_taken, "{what}: {answer:?} {:#?}", self.log);
        if let Some(id) = answer.as_ref().ok().and_then(|answer| answer["dispute"].as_str()) {
            self.disputes.push((id.to_owned(), call.to_owned(), 0));
        }
        if answer.is_ok_and(|answer| answer["result"] == "disputed") {
            self.find_disputes(server);
        }
    }

    /// A call of John, on a line that he confirms or not, of the clerk, or of somebody without a
    /// name.
    fn call(&mut self, server: &Server, random: &mut Random) {
        let names = [Some(JOHN), Some(JOHN), None, None, Some(CLERK), Some(JANE)];
        let first = random.one_of(&names).copied();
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
        let mut lines = vec![Line { name }, Line::default()];
        if random.below(2) == 0 {
            let name = random.one_of(&[None, Some(CLERK)]).copied().flatten();
            parties.push(json!({"kind": "human", "taken_for": name}));
            lines.push(Line { name });
        }
        let body = json!({"parties": parties, "recorder": self.recorder()});
        let answer = server.post("switchboard", "/v1/sessions", &body)?;
        let call = answer["session"].as_str().expect("a name").to_owned();
        if [Some(JOHN), Some(JANE)].contains(&name)
            && random.below(3) > 0
            && let Ok(code) = server.confirm(&call, &json!({"party": 0, "link": true}))
        {
            if name == Some(JOHN) {
                self.was_asked(server, TEXT_MESSAGE);
            }
            let answer = (TEXT_MESSAGE, number, format!("{} {code}", server.word()));
            if random.below(4) > 0 {
                server.reply(answer.1, &answer.2);
            } else {
                self.unsaid.push(answer);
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
        self.join_as(server, call, name, number);
    }

    fn join_as(&mut self, server: &Server, call: &str, name: Option<&'static str>, number: &str) {
        let body = json!({"kind": "human", "taken_for": name, "number": number});
        let done = server.post("switchboard", &format!("/v1/sessions/{call}/parties"), &body);
        let is_there = match &done {
            Ok(_) => true,
            Err((_, code)) => ["bad-number", "bad-request", "unknown-person", "ask-again"]
                .contains(&code.as_str()),
        };
        if let (true, Some(lines)) = (is_there, self.lines.get_mut(call)) {
            if let (Err((_, code)), Some(name)) = (&done, name)
                && code == "ask-again"
            {
                self.refused.push((call.to_owned(), lines.len(), name));
            }
            let name = name.filter(|name| self.on_file.contains(name));
            lines.push(Line { name });
        }
    }

    /// It is said later who is on a line, and something else of the report can be wrong. A line that
    /// had a name gets only that one again, because `said_no` takes each repeated no for a new one.
    fn name_line(
        &mut self,
        server: &Server,
        random: &mut Random,
        call: &str,
        party: usize,
    ) -> Outcome {
        let name = random.one_of(&[JOHN, JANE]).copied().expect("a name");
        self.name_as(server, call, party, name, random.below(3) == 0)
    }

    fn name_as(
        &mut self,
        server: &Server,
        call: &str,
        party: usize,
        name: &'static str,
        has_kind: bool,
    ) -> Outcome {
        let mut body = json!({"taken_for": name});
        if has_kind {
            body["kind"] = "human".into();
        }
        let path = format!("/v1/sessions/{call}/parties/{party}");
        let done = server.post("switchboard", &path, &body);
        let is_known = self.on_file.contains(name);
        if matches!(&done, Err((_, code)) if code == "ask-again") {
            self.refused.push((call.to_owned(), party, name));
        }
        // Whoever has to be put on file first has no name on the line.
        if (done.is_ok() || matches!(&done, Err((409, code)) if code != "ask-again"))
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
        self.file_as(server, name, number);
    }

    fn file_as(&mut self, server: &Server, name: &'static str, number: &str) {
        let body = json!({"contacts": [{"kind": "personal-mobile", "value": number}]});
        if server.send("customers", "PUT", &format!("/v1/people/{name}"), &body).is_ok() {
            self.on_file.insert(name);
        }
    }

    /// Around the copy some things happen in an order in which single random steps hardly ever
    /// come. This is what comes before it: a call in which everybody agreed to a recording.
    fn before_copy(&mut self, server: &Server, random: &mut Random) -> Option<(Scene, String)> {
        // One alone can be asked for, if a fault needs it and is rare.
        let alone = std::env::var("CONSENT_SCENE").ok().and_then(|text| text.parse::<usize>().ok());
        let scene = *random.one_of(&SCENES)?;
        let scene = alone.and_then(|at| SCENES.get(at)).copied().unwrap_or(scene);
        let is_ready = server.is_ready();
        let is_left_out = random.below(2) == 0 && alone.is_none();
        if is_left_out || !is_ready || !self.on_file.contains(JOHN) {
            return None;
        }
        self.log.push(format!("before the copy: {scene:?}"));
        if scene == Scene::AgreesToLess {
            self.days = 60;
        }
        if scene == Scene::SaysNoAgain {
            self.stop_all(server, random, JOHN).ok()?;
        }
        // After a yes of John for all calls, the one for less is for this call alone.
        let is_johns = scene == Scene::AgreesToLess && random.below(2) == 0;
        let name = match scene {
            Scene::WasNotTheClerk => Some(CLERK),
            _ if is_johns => Some(JOHN),
            _ => None,
        };
        let call = self.call_of(server, random, name).ok()?;
        if is_johns {
            self.john_confirms(server, &call);
        }
        for party in [0, 2] {
            // The clerk is logged in, mostly, and says it for all calls. That counts for the name.
            let is_all = name.is_some() && party == 0;
            self.say(server, &call, party, &json!({"record": true}), "key-press", is_all);
        }
        Some((scene, call))
    }

    /// What comes after the copy, so only the stop log has it after a restore.
    fn after_copy(
        &mut self,
        server: &Server,
        random: &mut Random,
        scene: Scene,
        call: &str,
    ) -> Outcome {
        self.log.push(format!("after the copy: {scene:?} {call}"));
        match scene {
            Scene::JohnJoins => {
                self.join_as(server, call, Some(JOHN), JANES_NUMBER);
                self.stop_all(server, random, JOHN)
            }
            Scene::JaneIsFiledAndJoins => {
                let contact = json!({"kind": "personal-mobile", "value": JANES_NUMBER});
                let body = json!({"contacts": [contact]});
                server.send("customers", "PUT", &format!("/v1/people/{JANE}"), &body)?;
                self.on_file.insert(JANE);
                self.join_as(server, call, Some(JANE), JANES_NUMBER);
                self.stop_all(server, random, JANE)
            }
            Scene::SaysNoAgain => {
                self.stop_all(server, random, JOHN)?;
                self.name_as(server, call, 0, JOHN, false)
            }
            Scene::WasNotTheClerk => self.was_not_the_clerk(server, random, call),
            Scene::AgreesToLess => {
                self.days = 1;
                self.say(server, call, 0, &json!({"record": true}), "key-press", false);
                Ok(Value::Null)
            }
            Scene::JohnIsAnew => {
                self.erase(server, JOHN)?;
                self.file_as(server, JOHN, JOHNS_NUMBER);
                let done = self.name_as(server, call, 0, JOHN, false)?;
                *self.lost.entry("on file anew".to_owned()).or_default() += 1;
                if random.below(2) == 0 {
                    self.stop_all(server, random, JOHN)?;
                }
                Ok(done)
            }
            Scene::SaysNoToAMessage => {
                let his = self.call_of(server, random, Some(JOHN))?;
                self.say(server, &his, 0, &json!({"record": true}), "key-press", false);
                server.post("switchboard", &format!("/v1/sessions/{his}/end"), &json!({}))?;
                let last = self.references.last().filter(|one| one.1 == his).cloned();
                if let Some((reference, _, day)) = last {
                    let body = json!({"reference": reference, "call_date": day, "delete": true});
                    server.post("website", "/v1/withdrawals", &body)?;
                }
                self.reply_no(server, TEXT_MESSAGE);
                Ok(Value::Null)
            }
        }
    }

    /// In a new call somebody takes back everything that they agreed to in any call.
    fn stop_all(&mut self, server: &Server, random: &mut Random, person: &'static str) -> Outcome {
        let call = self.call_of(server, random, Some(person))?;
        withdraw(server, &call, 0, None)
    }

    /// Without a login the name was only said, so the dispute has a line and no person.
    /// Staff find that it was somebody else in the call of the copy.
    fn was_not_the_clerk(&mut self, server: &Server, random: &mut Random, call: &str) -> Outcome {
        let from = self.call_of(server, random, None)?;
        self.join_as(server, &from, Some(CLERK), JANES_NUMBER);
        let about = json!({"session": from, "party": self.lines[&from].len() - 1});
        let opened = server.post("website", "/v1/disputes", &about)?;
        let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
        let body = json!({"by": "x", "reason": "x", "outcome": "other-person", "calls": [call]});
        let closed = server.post("staff", &path, &body)?;
        for line in self.lines.get_mut(call).into_iter().flatten() {
            line.name = line.name.filter(|name| *name != CLERK);
        }
        Ok(closed)
    }

    /// The last question went to John, and to the number from which he answers.
    fn was_asked(&mut self, server: &Server, channel: &'static str) {
        if server.last_message().contact == JOHNS_NUMBER {
            self.asked.insert(channel, server.now());
        }
    }

    /// John says that a message was not for him. For a day that opens a dispute, whatever became
    /// of the call, and of the question in a restore, and also if he said it before.
    fn reply_no(&mut self, server: &Server, channel: &'static str) {
        let is_late = |at: u64| server.now().saturating_sub(at) > 23 * 60 * 60 * 1000;
        let result = reply(server, channel, JOHNS_NUMBER, "NO").unwrap_or_default();
        // Whatever way the question went out.
        if self.asked.values().any(|at| !is_late(*at)) {
            assert_eq!(result["result"], "disputed", "{channel}: {:#?}", self.log);
        }
        if result["result"] == "disputed" {
            self.find_disputes(server);
        }
    }

    /// The contact of whoever is on this line is asked for a yes, or whether it is their line, by a
    /// message or by another call. The answer comes at once, later or never.
    fn ask(&mut self, server: &Server, random: &mut Random, call: &str, party: usize) {
        let number = match self.line(call, party).and_then(|line| line.name) {
            Some(JOHN) => JOHNS_NUMBER,
            Some(JANE) => JANES_NUMBER,
            _ => return,
        };
        let channel = *random.one_of(&[TEXT_MESSAGE, NEW_CALL]).expect("a channel");
        let mut body = json!({"party": party, "link": random.below(2) == 0});
        if body["link"] == false || random.below(2) == 0 {
            let purpose = random.one_of(&["record", "record", "train"]);
            let scope = random.one_of(&["this", "all"]);
            body["items"] = json!([{"purpose": purpose, "scope": scope}]);
        }
        if channel == NEW_CALL {
            body["channel"] = NEW_CALL.into();
        }
        let Ok(code) = server.confirm(call, &body) else { return };
        if number == JOHNS_NUMBER {
            self.was_asked(server, channel);
        }
        let text = if channel == NEW_CALL { code } else { format!("{} {code}", server.word()) };
        match random.below(3) {
            0 => _ = reply(server, channel, number, &text),
            1 if number == JOHNS_NUMBER => self.reply_no(server, channel),
            _ => self.unsaid.push((channel, number, text)),
        }
    }

    /// Whoever got no answer sends the same request again, mostly soon.
    fn twice(&mut self, server: &Server, random: &mut Random) {
        let heard = server.heard();
        let is_repeated = |(sent, _): &&(Sent, Value)| is_said(sent) && sent.path != "/v1/release";
        let of_all: Vec<_> = heard.iter().enumerate().filter(|(_, one)| is_repeated(one)).collect();
        let last = if random.below(4) > 0 { 8 } else { 80 };
        let last = &of_all[of_all.len().saturating_sub(last)..];
        let Some((at, (sent, _))) = random.one_of(last) else { return };
        self.deliver(server, "twice", *at + 1, sent);
    }

    /// Somebody's request is on its way for some time.
    fn hold_back(&mut self, server: &Server, random: &mut Random, call: &str, party: usize) {
        let before = server.heard().len();
        server.is_slow.store(true, SeqCst);
        let line = json!({"session": call, "party": party});
        let _ = match random.below(18) {
            0..=3 => {
                self.answer(server, random, call, party);
                Ok(Value::Null)
            }
            4 => withdraw(server, call, party, None),
            5 => self.with_reference(server, random, true),
            6 => server.post("website", "/v1/disputes", &line),
            7 => self.close(server, random, call),
            8 => server.post("website", "/v1/objections", &line),
            9 => server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})),
            10 => {
                self.join(server, random, call);
                Ok(Value::Null)
            }
            11 | 12 => self.name_line(server, random, call, party),
            13 => {
                self.file_person(server, random);
                Ok(Value::Null)
            }
            14 => {
                let path = format!("/v1/sessions/{call}/parties/{party}/left");
                server.post("switchboard", &path, &json!({}))
            }
            15 => self.erase(server, JOHN),
            16 => self.call_of(server, random, Some(JOHN)).map(Value::String),
            _ => {
                let body = extended::hold(random, "billing");
                server.post("staff", &format!("/v1/sessions/{call}/hold"), &body)
            }
        };
        server.is_slow.store(false, SeqCst);
        if server.held.lock().expect("the requests").len() > self.held_at.len() {
            self.held_at.push(before);
        }
    }

    /// Any of those that are on their way arrives, or somebody's answer to a message.
    fn deliver_late(&mut self, server: &Server, random: &mut Random) {
        let count = u64::try_from(self.held_at.len()).expect("a number");
        if count == 0 {
            return;
        }
        let place = usize::try_from(random.below(count)).expect("a place");
        let sent = server.held.lock().expect("the requests").remove(place);
        let before = self.held_at.remove(place);
        self.deliver(server, "late", before, &sent);
    }

    /// Sends a request as it is. `before` is how many there were when it was first said.
    fn deliver(&mut self, server: &Server, how: &str, before: usize, sent: &Sent) {
        let is_after_no = server.heard()[before..].iter().any(|(sent, _)| is_stop(sent));
        let after = if is_after_no { " after a no" } else { "" };
        self.log.push(format!("{how}{after}: {} {}", sent.method, generic(&sent.path)));
        self.log.push(format!("  {} {}", sent.path, sent.body));
        let (status, answer) = server.send_text(sent.role(), &sent.method, &sent.path, &sent.body);
        let is_wrong = status >= 500 && answer["code"] != "not-ready";
        assert!(!is_wrong, "{status} {answer}: {:#?}", self.log);
        self.learn(server, sent, status, &answer);
        self.find_disputes(server);
        self.ask_all(server);
    }

    /// What the next steps have to know of such a request.
    fn learn(&mut self, server: &Server, sent: &Sent, status: u16, answer: &Value) {
        let body: Value = serde_json::from_str(&sent.body).unwrap_or_default();
        let name_of = |body: &Value| {
            let name = body["taken_for"].as_str();
            [JOHN, JANE, CLERK].into_iter().find(|one| name == Some(one))
        };
        let on_file = self.on_file.clone();
        let is_done = status == 200;
        let path: Vec<_> = sent.path.trim_start_matches("/v1/").split('/').collect();
        match (sent.method.as_str(), &path[..]) {
            ("PUT", ["people", id]) if is_done => {
                self.on_file.extend([JOHN, JANE, CLERK].into_iter().filter(|one| one == id));
            }
            ("DELETE", ["people", id]) if is_done => {
                self.on_file.retain(|one| one != id);
                for line in self.lines.values_mut().flatten() {
                    line.name = line.name.filter(|name| name != id);
                }
                if *id == JOHN {
                    self.asked.clear();
                }
            }
            ("POST", ["sessions"]) if is_done => {
                let call = answer["session"].as_str().expect("a name").to_owned();
                let parties = body["parties"].as_array().into_iter().flatten();
                let lines = parties.map(|one| Line { name: name_of(one) }).collect();
                self.lines.insert(call.clone(), lines);
                self.calls.push(call);
            }
            ("POST", ["sessions", call, "parties"]) if answer["party"].is_number() => {
                if let Some(lines) = self.lines.get_mut(*call) {
                    lines.push(Line { name: name_of(&body).filter(|one| on_file.contains(one)) });
                }
            }
            ("POST", ["sessions", call, "parties", place]) if is_done || status == 409 => {
                let line = self.lines.get_mut(*call).zip(place.parse::<usize>().ok());
                if let Some(line) = line.and_then(|(lines, place)| lines.get_mut(place)) {
                    line.name = line.name.or(name_of(&body).filter(|one| on_file.contains(one)));
                }
            }
            ("POST", ["sessions", call, "evidence"]) => {
                if let Some(reference) = answer["reference"].as_str() {
                    let day = server.time()[..10].to_owned();
                    self.references.push((reference.to_owned(), (*call).to_owned(), day));
                }
            }
            _ => {}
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
        self.days = 1 + random.below(60);
        self.detail = if random.below(8) == 0 { "summary" } else { "full" };
        self.say(server, call, party, &answers, by, is_all);
        // And then for less, for the same calls or for others.
        if random.below(3) == 0 {
            server.advance(common::SECOND * random.one_of(&[1, 30, 3600]).expect("a time"));
            (self.days, self.detail) =
                random.one_of(&[(60, "summary"), (1, "full")]).copied().expect("one");
            let less = json!({"record": true, "train": true});
            self.say(server, call, party, &less, by, random.below(2) == 0);
        }
        // What is said on purpose has to be enough for the questions.
        self.detail = "full";
    }

    /// What the clock of the switchboard of this call shows.
    fn time(&self, server: &Server, call: &str) -> String {
        let place = self.calls.iter().position(|one| one == call).unwrap_or(0);
        let ahead = if place % 2 == 0 { self.ahead } else { -self.ahead };
        common::text(server.now().saturating_add_signed(ahead))
    }

    fn say(
        &mut self,
        server: &Server,
        call: &str,
        party: usize,
        answers: &Value,
        by: &str,
        is_all: bool,
    ) {
        if !self.is_hasty {
            let before = server.now();
            server.wait_before(answers);
            // It takes longer with a clock that is behind that of the no.
            if server.now() > before + 10_000 {
                server.advance(2 * self.ahead.abs());
            }
        }
        let mut body = json!({
            "party": party, "answers": answers, "by": by, "at": self.time(server, call),
            "prompt": {"id": "p", "version": 1, "language": "en"},
            "scope": if is_all { "all" } else { "this" }, "days": self.days.max(1),
            "detail": if self.detail.is_empty() { "full" } else { self.detail },
        });
        let has_yes = answers.as_object().is_some_and(|all| all.values().any(|one| *one == true));
        if self.is_untimed && !has_yes {
            body.as_object_mut().expect("an object").remove("at");
        }
        let path = format!("/v1/sessions/{call}/evidence");
        let done = server.post("switchboard", &path, &body);
        let Ok(answer) = done else { return };
        if let Some(reference) = answer["reference"].as_str() {
            let day = server.time()[..10].to_owned();
            self.references.push((reference.to_owned(), call.to_owned(), day));
        }
    }

    /// One report says yes and no to the same purpose.
    fn say_twice(server: &Server, random: &mut Random, call: &str, party: usize) {
        let first = random.below(2) == 0;
        let (second, time) = (random.below(3) == 0, server.time());
        let scope = random.one_of(&["this", "all"]).expect("a scope");
        let body = format!(
            r#"{{"party": {party}, "answers": {{"record": {first}, "record": {second}}},
            "by": "key-press", "at": "{time}", "scope": "{scope}",
            "prompt": {{"id": "p", "version": 1, "language": "en"}}}}"#
        );
        let path = format!("/v1/sessions/{call}/evidence");
        let (status, answer) = server.post_text("switchboard", &path, &body);
        assert!(status < 500 || answer["error"] == "not-ready", "{answer}");
    }

    /// A stop, a report about who is there, or a dispute with something in it that is wrong.
    fn say_badly(&mut self, server: &Server, random: &mut Random, call: &str, party: usize) {
        let line = format!("/v1/sessions/{call}/parties/{party}");
        let evidence = format!("/v1/sessions/{call}/evidence");
        let joins = format!("/v1/sessions/{call}/parties");
        let of = json!({"session": call, "party": party});
        let no = json!({"party": party, "answers": {"record": false}, "scope": "all"});
        let name = random.one_of(&[JOHN, JANE, CLERK]).copied().expect("a name");
        let wrong = [
            ("website", "/v1/withdrawals", &of, json!({"recipient": "Acme Ltd."})),
            ("website", "/v1/withdrawals", &of, json!({"purpose": 7})),
            ("website", "/v1/withdrawals", &of, json!({"purposes": ["train"]})),
            ("website", "/v1/disputes", &of, json!({"why": "x"})),
            ("website", "/v1/objections", &of, json!({"why": "x"})),
            ("switchboard", &evidence, &no, json!({"by": 5})),
            ("switchboard", &evidence, &no, json!({"recipient": "Acme Ltd."})),
            ("switchboard", &joins, &json!({"taken_for": name}), json!({"kind": "robot"})),
            ("switchboard", &joins, &json!({"taken_for": name}), json!({"kind": "human", "x": 1})),
            ("switchboard", &line, &json!({"taken_for": name}), json!({"child": "no"})),
        ];
        let (role, path, body, more) = random.one_of(&wrong).expect("a request");
        let mut body = (*body).clone();
        body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
        self.log.push(format!("bad: {path} {body}"));
        let done = server.post(role, path, &body);
        assert!(!matches!(&done, Err((500.., code)) if code != "not-ready"), "{done:?}");
        let is_there = matches!(&done, Err((status, _)) if *status != 404 && *status != 503);
        let named = Some(name).filter(|name| self.on_file.contains(name));
        if is_there && *path == joins {
            if let Some(lines) = self.lines.get_mut(call) {
                lines.push(Line { name: named });
            }
        } else if is_there
            && *path == line
            && let Some(line) = self.line(call, party)
        {
            line.name = line.name.or(named);
        }
        self.find_disputes(server);
    }

    /// John takes everything back more than once, and between that somebody else agrees.
    fn say_no_again(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let call = self.call_of(server, random, Some(JOHN))?;
        for _ in 0..=random.below(3) {
            withdraw(server, &call, 0, None)?;
            let other = self.call_of(server, random, None)?;
            self.say(server, &other, 0, &json!({"record": true}), "key-press", false);
        }
        withdraw(server, &call, 0, None)
    }

    /// John is asked, and before he answers it is found that it was somebody else, and then that it
    /// is Jane. She agreed to everything in another call.
    fn late_reply(&mut self, server: &Server, random: &mut Random) -> Outcome {
        if random.below(2) == 0 {
            let nothing = (TEXT_MESSAGE, JANES_NUMBER, "?".to_owned());
            let (channel, number, text) = self.unsaid.pop().unwrap_or(nothing);
            self.log.push("late: POST /v1/replies".to_owned());
            return reply(server, channel, number, &text);
        }
        for (name, number) in [(JOHN, JOHNS_NUMBER), (JANE, JANES_NUMBER)] {
            self.file_as(server, name, number);
        }
        // Three messages in an hour are the most for one person.
        server.advance(2 * HOUR);
        let link = json!({"party": 0, "link": true});
        let hers = self.call_of(server, random, Some(JANE))?;
        if let Ok(code) = server.confirm(&hers, &link) {
            server.reply(JANES_NUMBER, &format!("{} {code}", server.word()));
        }
        self.say(server, &hers, 0, &json!({"record": true, "train": true}), "key-press", true);
        let call = self.call_of(server, random, Some(JOHN))?;
        for party in [0, 2] {
            self.say(server, &call, party, &json!({"train": false}), "key-press", false);
        }
        self.say(server, &call, 2, &json!({"record": true}), "key-press", false);
        let code = server.confirm(&call, &link)?;
        let about = json!({"session": call, "party": 0, "about": call});
        let opened = server.post("website", "/v1/disputes", &about)?;
        let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
        let body = json!({"by": "x", "reason": "x", "outcome": "other-person"});
        server.post("staff", &path, &body)?;
        if let Some(line) = self.line(&call, 0) {
            line.name = None;
        }
        self.name_as(server, &call, 0, JANE, false)?;
        server.reply(JOHNS_NUMBER, &format!("{} {code}", server.word()));
        ask_about(server, &call);
        Ok(Value::Null)
    }

    /// It was somebody else in two calls at once, and in one of them they took back everything.
    fn one_finding(&mut self, server: &Server, random: &mut Random) -> Outcome {
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let yes = json!({"record": true});
        if random.below(2) == 0 {
            // Or he said no to this call alone, on another line, and that one took it back.
            let call = self.call_of(server, random, None)?;
            for party in [0, 2] {
                self.say(server, &call, party, &yes, "key-press", false);
            }
            self.join_as(server, &call, Some(JOHN), JOHNS_NUMBER);
            let his = self.lines[&call].len() - 1;
            self.say(server, &call, his, &json!({"record": false}), "key-press", false);
            self.say(server, &call, his, &yes, "key-press", false);
            ask_about(server, &call);
            self.name_as(server, &call, 0, JOHN, false)?;
            ask_about(server, &call);
            return Ok(Value::Null);
        }
        let first = self.call_of(server, random, Some(JOHN))?;
        for party in [0, 2] {
            self.say(server, &first, party, &yes, "key-press", false);
        }
        let second = self.call_of(server, random, Some(JOHN))?;
        withdraw(server, &second, 0, None)?;
        self.was_somebody_else(server, &[&first, &second])
    }

    /// John takes back everything in one call, and the yes in the other one was on its way. The
    /// clocks of the two switchboards differ the most.
    fn two_switchboards(&mut self, server: &Server, random: &mut Random) -> Outcome {
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let first = self.call_of(server, random, Some(JOHN))?;
        let second = self.call_of(server, random, Some(JOHN))?;
        let calls = if random.below(2) == 0 { [&first, &second] } else { [&second, &first] };
        (self.is_hasty, self.is_untimed) = (true, false);
        self.say(server, calls[0], 0, &json!({"record": false}), "key-press", true);
        for party in [0, 2] {
            self.say(server, calls[1], party, &json!({"record": true}), "key-press", false);
        }
        ask_about(server, calls[1]);
        Ok(Value::Null)
    }

    /// One after the other it is found that it was somebody else in two calls. In the first one they
    /// took back everything, and perhaps John had done so too. Nobody can tell whether it was the
    /// same somebody, whatever the first line is called by then and whether its call is still there.
    fn two_findings(&mut self, server: &Server, random: &mut Random) -> Outcome {
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let first = self.call_of(server, random, Some(JOHN))?;
        self.say(server, &first, 0, &json!({"train": true}), "key-press", false);
        let has_said = random.below(3) > 0;
        if has_said {
            self.stop_all(server, random, JOHN)?;
        }
        withdraw(server, &first, 0, None)?;
        let second = self.call_of(server, random, Some(JOHN))?;
        let what = ["closed", "closed", "named again", "deleted"];
        let what = *random.one_of(&what).expect("a way");
        self.log.push(format!("findings {has_said}: {what}"));
        if what == "deleted" {
            server.post("switchboard", &format!("/v1/sessions/{first}/end"), &json!({}))?;
            let last = self.references.last().filter(|one| one.1 == first).cloned();
            if let Some((reference, _, day)) = last {
                let body = json!({"reference": reference, "call_date": day, "delete": true});
                server.post("website", "/v1/withdrawals", &body)?;
            }
        } else {
            self.was_somebody_else(server, &[&first])?;
        }
        if what == "named again" {
            self.name_as(server, &first, 0, JOHN, false)?;
        }
        if self.lines[&second].len() > 2 {
            self.say(server, &second, 2, &json!({"record": true}), "key-press", false);
        }
        self.was_somebody_else(server, &[&second])
    }

    /// Counts what was done since a copy was made that is put back now.
    fn lose(&mut self, server: &Server, copy: &Copy, how: &str) {
        let how = if how.is_empty() { "nothing else" } else { how };
        for (sent, said) in server.heard().into_iter().skip(copy.heard) {
            if sent.method != "GET" && said["status"] == 200 && !sent.path.ends_with("/decisions") {
                let what = format!("lost, {how}: {} {}", sent.method, generic(&sent.path));
                *self.lost.entry(what).or_default() += 1;
            }
        }
        if let Some((scene, _)) = &copy.scene {
            *self.lost.entry(format!("lost, {how}: {scene:?}")).or_default() += 1;
        }
    }

    fn say_no_and_age(&mut self, server: &Server, call: &str, at: usize) {
        if at == 1 {
            self.days = 60;
            self.is_hasty = false;
            for party in [0, 2] {
                self.say(server, call, party, &json!({"record": true}), "key-press", false);
            }
        }
        if at == 0 || at == 2 {
            let _ = (withdraw(server, call, 0, None), withdraw(server, call, 2, None));
        }
        if at != 2 {
            return;
        }
        let _ = server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({}));
        server.advance(12 * DAY);
        // This removes what is too old. The erasure of somebody with a contact has the file of what
        // was said again written anew.
        let body = json!({"by": "A. Clerk", "reason": "the clock is right"});
        let _ = server.post("staff", "/v1/release", &body);
        self.file_as(server, JANE, JANES_NUMBER);
        let _ = self.erase(server, JANE);
        let sql = format!("SELECT id FROM session WHERE id = '{call}'");
        let is_gone = if names(server, &sql).is_empty() { "gone" } else { "still there" };
        *self.lost.entry(format!("a no said again, and its call {is_gone}")).or_default() += 1;
        self.log.push(format!("split aged: the call is {is_gone}"));
    }

    /// Two journals go on from the first copy, and in both of them something happens to the same
    /// calls. `at` is 0 and 1 before each copy, and 2 and 3 after each restore.
    fn split(&mut self, server: &Server, random: &mut Random, at: usize) {
        self.log.push(format!("split {at}"));
        let yes = json!({"record": true});
        if at == 0 && random.below(2) == 0 {
            self.file_as(server, JOHN, JOHNS_NUMBER);
            let his = [(); 2].map(|()| self.call_of(server, random, Some(JOHN)));
            let [Ok(first), Ok(second)] = his else { return };
            let _ = withdraw(server, &first, 0, None);
            self.both = vec![first, second];
        } else if at == 0 {
            self.file_as(server, JOHN, JOHNS_NUMBER);
            let call = self.call_of(server, random, Some(JOHN)).ok();
            self.cut_down = call.map(|call| (call, random.below(2) == 0));
        }
        if at == 0 && random.below(4) == 0 {
            self.aged = self.call_of(server, random, None).ok();
        }
        if let Some(call) = self.aged.clone() {
            self.say_no_and_age(server, &call, at);
        }
        if let Some((call, is_all)) = self.cut_down.clone().filter(|_| at == 1 || at == 2) {
            (self.days, self.detail) = if at == 1 { (60, "full") } else { (1, "full") };
            self.say(server, &call, 0, &yes, "key-press", is_all);
            if at == 2 {
                self.log.push("split cut down".to_owned());
            }
        }
        let [first, second, others @ ..] = &self.both[..] else { return };
        let (first, second, others) = (first.clone(), second.clone(), others.to_vec());
        match at {
            0 => {}
            // Only the second copy has these.
            1 => {
                let again = self.call_of(server, random, Some(JOHN));
                let calls = [None, Some(JOHN)].map(|name| self.call_of(server, random, name));
                let (Ok(again), [Ok(other), Ok(theirs)]) = (again, calls) else { return };
                let _ = withdraw(server, &again, 0, None);
                if random.below(2) == 0 {
                    // Far enough that the acts which a restore does again do not reach it.
                    let more = 40 + random.below(40);
                    (0..more).for_each(|_| _ = server.call(None, JANES_NUMBER));
                    self.number = last_number(server);
                    let _ = withdraw(server, &first, 0, None);
                }
                // If he agrees himself, what he says again is a new no.
                let agree = [&other, &second, &theirs];
                for call in &agree[..if random.below(2) == 0 { 1 } else { 3 }] {
                    for party in [0, 2] {
                        self.say(server, call, party, &yes, "key-press", false);
                    }
                }
                self.not_him = Some([again.clone(), other.clone()]);
                self.both.push(other);
                self.again = (random.below(2) == 0).then_some(again);
            }
            2 => {
                let number = std::mem::take(&mut self.number);
                (last_number(server)..number).for_each(|_| _ = server.call(None, JANES_NUMBER));
                if last_number(server) == number {
                    self.log.push("split equal".to_owned());
                }
                let _ = withdraw(server, &first, 0, None);
                if let Ok(other) = self.call_of(server, random, None) {
                    self.say(server, &other, 0, &yes, "key-press", false);
                }
                let _ = match random.below(3) {
                    0 => self.erase(server, JOHN),
                    1 => self.was_somebody_else(server, &[&first, &second]),
                    // The file of what was said again is written anew.
                    _ => {
                        self.file_as(server, JANE, JANES_NUMBER);
                        self.erase(server, JANE)
                    }
                };
            }
            _ => {
                for call in others.iter().chain([&second]) {
                    self.file_as(server, JOHN, JOHNS_NUMBER);
                    let _ = self.name_as(server, call, 0, JOHN, false);
                    ask_about(server, call);
                }
                if let Some([again, other]) = self.not_him.take() {
                    let _ = self.was_somebody_else(server, &[&again, &other]);
                }
            }
        }
    }

    /// A dispute about all that John said finds that he was not in these calls.
    fn was_somebody_else(&mut self, server: &Server, calls: &[&String]) -> Outcome {
        let about = json!({"session": calls[0], "party": 0});
        let opened = server.post("website", "/v1/disputes", &about)?;
        let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
        let body = json!({"by": "x", "reason": "x", "outcome": "other-person", "calls": calls});
        let closed = server.post("staff", &path, &body)?;
        for call in calls {
            for line in self.lines.get_mut(*call).into_iter().flatten() {
                line.name = line.name.filter(|name| *name != JOHN);
            }
            ask_about(server, call);
        }
        Ok(closed)
    }

    /// The copy can lack whoever is named now, and what they said no to is only in the stop log.
    fn after_restore(&mut self, server: &Server, scene: Scene, call: &str) {
        if scene == Scene::JohnIsAnew {
            self.file_as(server, JOHN, JOHNS_NUMBER);
            self.john_calls(server);
        }
        let name = if scene == Scene::JaneIsFiledAndJoins { JANE } else { JOHN };
        for party in [0, 2] {
            let _ = self.name_as(server, call, party, name, false);
            ask_about(server, call);
        }
        self.join_as(server, call, Some(name), JANES_NUMBER);
        ask_about(server, call);
    }

    /// Somebody else agrees in a new call, and then he does.
    fn john_calls(&mut self, server: &Server) {
        let body = json!({"parties": [
            {"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER},
            {"kind": "machine"},
            {"kind": "human", "number": JANES_NUMBER},
        ]});
        let Ok(answer) = server.post("switchboard", "/v1/sessions", &body) else { return };
        let call = answer["session"].as_str().expect("a name").to_owned();
        for party in [2, 0] {
            self.say(server, &call, party, &json!({"record": true}), "key-press", false);
            ask_about(server, &call);
        }
        self.calls.push(call);
    }

    /// Asks about each call. The witness knows what must be a no.
    fn ask_all(&self, server: &Server) {
        for call in &self.calls {
            ask_about(server, call);
        }
        self.read_list(server);
    }

    /// The disputes that no answer named.
    fn find_disputes(&mut self, server: &Server) {
        for id in names(server, OPEN_DISPUTES) {
            if !self.disputes.iter().any(|one| one.0 == id) {
                self.disputes.push((id, String::new(), 0));
            }
        }
    }
}

fn ask_about(server: &Server, call: &str) {
    for purpose in &PURPOSES[..3] {
        is_allowed(server, call, purpose);
    }
    if extended::is_new() {
        extended::ask_for_a_summary(server, call);
        extended::ask_agreed(server, call);
    }
}

fn reply(server: &Server, channel: &str, from: &str, text: &str) -> Outcome {
    let body = json!({"channel": channel, "from": from, "text": text});
    server.post("messages", "/v1/replies", &body)
}

/// Whether it tells the server something, and asks nothing.
fn is_said(sent: &Sent) -> bool {
    let is_question = ["/decisions", "/agreed", "/confirmations"];
    sent.method != "GET" && !is_question.iter().any(|one| sent.path.contains(one))
}

/// Whether somebody takes something back with it, or says no.
fn is_stop(sent: &Sent) -> bool {
    match sent.path.as_str() {
        "/v1/withdrawals" | "/v1/disputes" => true,
        "/v1/replies" => sent.body.contains("NO"),
        path => path.ends_with("/evidence") && sent.body.contains(":false"),
    }
}

/// A path without what is different in each request.
fn generic(path: &str) -> String {
    let is_name = |part: &&str| {
        part.contains('_') || *part == CLERK || part.parse::<u64>().is_ok() || part.len() > 20
    };
    let parts = path.split('/').map(|part| if is_name(&part) { "ID" } else { part });
    parts.collect::<Vec<_>>().join("/")
}

/// Puts a copy back. With a good stop log it allows nothing that an open dispute or a deletion stopped
/// right before, whichever copy it is. What was refused for another reason can be allowed again: this
/// copy can have the later yes that an older one had lost.
fn put_back_and_look(server: &mut Server, random: &mut Random, world: &mut World, copy: &Copy) {
    let stops = |call: &String, purpose: &str| {
        let body = json!({"purpose": purpose, "session": call, "used_by": "x"});
        let answer = server.post("recorder", "/v1/decisions", &body).ok();
        let is_stop = |code: &String| code == "disputed" || code == "deleted";
        answer.is_some_and(|answer| answer["allow"] == false && why(&answer).iter().any(is_stop))
    };
    let stopped = |call: &String| {
        PURPOSES[..3].iter().copied().filter(|one| stops(call, one)).collect::<BTreeSet<_>>()
    };
    let before: Vec<_> = world.calls.iter().map(stopped).collect();
    let is_good = put_back(server, random, world, copy);
    let (after, ..) = look(server, &world.calls);
    for ((call, stopped), after) in world.calls.iter().zip(&before).zip(&after) {
        let is_kept = !is_good || after.allowed.is_disjoint(stopped);
        assert!(is_kept, "allowed: {call}\n{stopped:?}\n{after:?}\n{:#?}", world.log);
    }
}

/// Puts a copy in the place of the database. Sometimes something of the stop log is lost or damaged
/// too. Then the server is closed, until somebody has put a good file back, or without it. Nothing
/// that the files still have is lost. It says whether nothing was wrong with the stop log.
fn put_back(server: &mut Server, random: &mut Random, world: &mut World, copy: &Copy) -> bool {
    let log = server.files.place.join("stop-log");
    let (acts, repeated) = (log.join("stops.log"), log.join("repeated.log"));
    let anew = copy.scene.as_ref().filter(|(scene, _)| *scene == Scene::JohnIsAnew);
    let is_anew = anew.is_some() && random.below(3) > 0;
    // Only then both can have a story of their own.
    let is_closed = is_anew || (extended::is_new() && random.below(2) == 0);
    let what = if is_closed { 2 } else { random.below(7) };
    if what == 3 {
        make_checkpoint(server);
    }
    let good = std::fs::read(&acts).expect("the stop log");
    let has_repeated = repeated.metadata().is_ok_and(|file| file.len() > 10);
    let how = match what {
        0 => "repeated.log missing",
        1 if has_repeated => "repeated.log damaged",
        2 if good.len() > 10 => "stops.log damaged, and put back",
        3 => "stops.log shortened, and put back",
        6 => "stops.log replaced",
        _ => "",
    };
    world.lose(server, copy, how);
    if extended::is_new() {
        world.look_before(server, &copy.place);
    }
    let mut mark = None;
    server.restart(|files| {
        files.restore(&copy.place);
        mark = mark_beyond(&files.place);
        let known = acts_of(&files.place);
        match how.split(' ').next_back() {
            Some("missing") => _ = std::fs::remove_file(&repeated),
            Some("damaged") => damage(&repeated),
            Some("back") if what == 3 => shorten(&files.place, random),
            // Mostly nothing of what the copy lacks is before the damage, so nothing of it is done.
            Some("back") if extended::is_new() && random.below(4) > 0 => {
                files
                    .tell_witness(&json!({"whole": "before the damage is only what the copy has"}));
                damage_at(&acts, known);
            }
            Some("back") => damage(&acts),
            _ => {}
        }
    });
    if how.is_empty() {
        open_again(server, random, world, false);
        return true;
    }
    world.log.push(format!("restore beside: {how}"));
    if what == 6 {
        replace_under(server, random, world, &good);
        return false;
    }
    // Nobody knows yet that the end is missing. So the good one is there before anything is said.
    let mut is_back = false;
    if what == 3 && server.is_ready() {
        server.restart(|_| std::fs::write(&acts, &good).expect("written"));
        is_back = true;
    }
    if random.below(3) == 0
        && let Some(call) = random.one_of(&world.calls)
    {
        let _ = withdraw(server, call, 0, None);
        world.log.push("  and somebody stops before the release".to_owned());
    }
    // Without a checkpoint nobody knows that the end is missing, and then it is not closed.
    if what < 3
        && let Some(call) = random.one_of(&world.calls).cloned()
    {
        if extended::is_new() && random.below(3) > 0 {
            world.other_story(server, random, copy.heard);
        }
        world.ask_closed(server, random, &call);
    }
    if what == 2
        && let Some((_, call)) = anew
    {
        world.say_no_anew(server, random, call);
    }
    if what == 3 {
        let short = std::fs::read(&acts).expect("the stop log").len() < good.len();
        if short {
            let all = String::from_utf8_lossy(&good).lines().count();
            release_shortened(server, random, world, all);
        }
    }
    if let Some(mark) = mark {
        say_current(server, random, world, mark);
    }
    if !is_back && (what == 2 || what == 3) {
        std::fs::write(&acts, good).expect("written");
    }
    open_again(server, random, world, what == 2 || what == 3);
    false
}

/// Somebody puts an older stop log in the place of the one that a running server writes. What was
/// said in between is in the database alone, so there is no yes until somebody has released it.
fn replace_under(server: &mut Server, random: &mut Random, world: &mut World, older: &[u8]) {
    let is_ready = |server: &Server| server.is_ready();
    let path = server.files.place.join("stop-log").join("stops.log");
    if !is_ready(server) {
        return open_again(server, random, world, false);
    }
    let Some(call) = world.calls.iter().rev().find(|call| withdraw(server, call, 0, None).is_ok())
    else {
        return open_again(server, random, world, false);
    };
    ask_about(server, &call.clone());
    let has_more = !older.starts_with(&std::fs::read(&path).expect("the stop log"));
    std::fs::write(&path, older).expect("written");
    server.restart(|_| ());
    assert_eq!(is_ready(server), !has_more, "{:#?}", world.log);
    if has_more {
        *world.lost.entry("a stop log replaced under the server".to_owned()).or_default() += 1;
        for call in &world.calls {
            assert!(!PURPOSES.iter().any(|one| is_allowed(server, call, one)), "{:#?}", world.log);
        }
    }
    // Also if it was open all the time. What was there before the copy is compared only now, and not
    // after something else is lost.
    open_again(server, random, world, false);
}

/// The last checkpoint has all acts then.
fn make_checkpoint(server: &mut Server) {
    let path = server.files.place.join("stop-log").join("checkpoints.log");
    let count = || std::fs::read_to_string(&path).expect("the file").lines().count();
    server.checkpoints = std::time::Duration::from_millis(50);
    server.restart(|_| ());
    let (before, start) = (count(), std::time::Instant::now());
    // After a week without an entry somebody has to confirm the time first.
    if !server.is_ready() {
        server.confirm_time();
    }
    assert!(server.is_ready(), "it can make none");
    while count() == before {
        assert!(start.elapsed() < std::time::Duration::from_secs(30), "no checkpoint");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // It makes no other one that nobody waits for.
    server.checkpoints = std::time::Duration::from_secs(600);
    server.restart(|_| ());
}

/// How many acts this database has.
fn acts_of(place: &Path) -> usize {
    let database = rusqlite::Connection::open(place.join("data").join("consent.sqlite"));
    let sql = "SELECT count(*) FROM stop";
    let known = database.expect("the database").query_row(sql, [], |row| row.get::<_, u64>(0));
    usize::try_from(known.expect("a number")).expect("a number")
}

/// How many acts have this word when they are opened: those of the database, and those of the stop log.
fn acts_with(place: &Path, word: &str) -> [usize; 2] {
    opened(place).map(|acts| acts.iter().filter(|act| act.contains(word)).count())
}

/// A refused report for less takes back what is for more. Its entries say when that was said only if it
/// was before they were filed. Without it, that is the time of the entry.
#[test]
fn a_refused_report_has_a_time_of_its_own_only_if_it_came_later() {
    // Without what has an end, so that nobody has to confirm the time.
    let (rules, _) = RULES.split_once("[purpose.call-data]").expect("the purposes come first");
    for is_late in [false, true] {
        let server = Server::plain(&format!("refused-time-{is_late}"), rules);
        server.john_is_known();
        let call = server.call(Some(JOHN), JOHNS_NUMBER);
        server.john_confirms(&call, &json!({"party": 0, "link": true}));
        let path = format!("/v1/sessions/{call}/evidence");
        let mut report = json!({
            "party": 0, "answers": {"train": true}, "by": "key-press", "at": server.time(),
            "prompt": {"id": "record-en", "version": 3, "language": "en"},
        });
        server.post("switchboard", &path, &report).expect("filed");
        server.advance(HOUR);
        let place = &server.files.place;
        let count = || [acts_with(place, "refused-yes"), acts_with(place, "\"said\":")];
        let before = count();
        assert_eq!(before[0], [0, 0]);
        report["detail"] = "summary".into();
        report["at"] =
            if is_late { common::text(server.now() - 30_000).into() } else { Value::Null };
        let (_, code) = server.post("switchboard", &path, &report).expect_err("no yes");
        assert_eq!(code, if is_late { "late" } else { "bad-request" });
        // One in his name and one for the line, in the database and in the stop log.
        let with_time = before[1].map(|said| said + if is_late { 2 } else { 0 });
        assert_eq!(count(), [[2, 2], with_time]);
    }
}

/// The acts that must not name this person. If the last that the customer system said of them is their
/// erasure, that is each one. If they were put on file again since, it is each one of before the last
/// erasure, and it says nothing if the act of that is lost.
fn acts_of_erased(server: &Server, person: &str) -> [usize; 2] {
    let place = &server.files.place;
    let path = format!("/v1/people/{person}");
    let heard = server.heard();
    let mut own = heard
        .iter()
        .rev()
        .filter(|(sent, said)| sent.path == path && sent.method != "GET" && said["status"] == 200);
    if own.next().is_none_or(|(sent, _)| sent.method == "DELETE") {
        return acts_with(place, person);
    }
    let search = derived(&store_key(place), "consent-server search");
    let code = derived(search.as_ref(), &format!("person\0{person}"));
    let code = URL_SAFE_NO_PAD.encode(code.as_ref());
    opened(place).map(|acts| {
        let is_erasure = |act: &String| act.contains("\"act\":\"erase\"") && act.contains(&code);
        let last = acts.iter().rposition(is_erasure).unwrap_or_default();
        acts[..last].iter().filter(|act| act.contains(person)).count()
    })
}

fn store_key(place: &Path) -> Vec<u8> {
    let secret = std::fs::read_to_string(place.join("data").join("store-key")).expect("the key");
    URL_SAFE_NO_PAD.decode(secret.trim()).expect("a key")
}

fn derived(key: &[u8], what: &str) -> aws_lc_rs::hmac::Tag {
    use aws_lc_rs::hmac;
    hmac::sign(&hmac::Key::new(hmac::HMAC_SHA384, key), what.as_bytes())
}

/// The key that seals the acts.
fn act_key(place: &Path) -> aws_lc_rs::aead::LessSafeKey {
    use aws_lc_rs::aead;
    let key = derived(&store_key(place), "consent-server fields");
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, &key.as_ref()[..32]).expect("a key");
    aead::LessSafeKey::new(key)
}

/// The acts in their order, opened: those of the database, and those of the stop log.
fn opened(place: &Path) -> [Vec<String>; 2] {
    use aws_lc_rs::aead;
    let key = act_key(place);
    let open = |act: Vec<u8>| {
        let (nonce, sealed) = act.split_first_chunk().expect("an act");
        let nonce = aead::Nonce::assume_unique_for_key(*nonce);
        let mut sealed = sealed.to_vec();
        let text = key.open_in_place(nonce, aead::Aad::from("stop"), &mut sealed).expect("open");
        String::from_utf8_lossy(text).into_owned()
    };
    let database = rusqlite::Connection::open(place.join("data").join("consent.sqlite"));
    let database = database.expect("the database");
    let mut acts = database
        .prepare("SELECT act FROM stop WHERE act IS NOT NULL ORDER BY number")
        .expect("a query");
    let acts = acts.query_map([], |row| row.get(0)).expect("an answer");
    let acts: Vec<Vec<u8>> = acts.collect::<Result<_, _>>().expect("the acts");
    let log = std::fs::read_to_string(place.join("stop-log").join("stops.log"));
    let log = log.expect("the stop log");
    let lines = log.lines().filter_map(|line| line.split(' ').nth(1)).filter(|act| *act != "-");
    let lines: Vec<_> = lines.map(|act| URL_SAFE_NO_PAD.decode(act).expect("an act")).collect();
    [acts, lines].map(|acts| acts.into_iter().map(open).collect())
}

/// The stop log loses the last acts, but none that this database has. Often it is only a few: one
/// that was blanked by an act which is gone would close the server anyway.
fn shorten(place: &Path, random: &mut Random) {
    let known = acts_of(place);
    let path = place.join("stop-log").join("stops.log");
    let text = std::fs::read_to_string(&path).expect("the stop log");
    let few = usize::try_from(1 + random.below(3)).expect("a number");
    let kept = if random.below(4) == 0 { 0 } else { text.lines().count().saturating_sub(few) };
    let kept: String = text.split_inclusive('\n').take(kept.max(known)).collect();
    std::fs::write(&path, kept).expect("written");
}

/// A closed server does stops itself, and can have as many in the end as the file had. Nobody may
/// take them for those.
fn release_shortened(server: &mut Server, random: &mut Random, world: &mut World, all: usize) {
    if server.is_ready() {
        // Only if no checkpoint knows of what is gone.
        *world.lost.entry("a shortened stop log: not known".to_owned()).or_default() += 1;
        return;
    }
    let acts = |server: &Server| names(server, "SELECT number || '' FROM stop").len();
    if random.below(3) > 0
        && let Some(call) = random.one_of(&world.calls)
    {
        for _ in 0..200 {
            if acts(server) > all || withdraw(server, call, 0, None).is_err() {
                break;
            }
            if random.below(20) == 0 {
                server.restart(|_| ());
            }
        }
    }
    if random.below(3) == 0 {
        server.restart(|_| ());
    }
    let has_come = if acts(server) > all { "as many" } else { "fewer" };
    *world.lost.entry(format!("a shortened stop log: {has_come}")).or_default() += 1;
    world.log.push(format!("released beside a shortened stop log, {has_come} acts"));
    let body = json!({"by": "A. Clerk", "reason": "looked at it"});
    let answer = server.post("staff", "/v1/release", &body);
    assert_eq!(answer, Err((409, "which-database".to_owned())), "{:#?}", world.log);
}

/// Whether the database of this server has the first line of the call.
fn has_line(server: &Server, call: &str) -> bool {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql = "SELECT EXISTS (SELECT 1 FROM party WHERE session = ?1 AND place = 0)";
    database.query_row(sql, [call], |row| row.get(0)).expect("an answer")
}

/// The number in the mark of the stop log, if this database does not have that place.
fn mark_beyond(place: &Path) -> Option<u64> {
    let mark = std::fs::read_to_string(place.join("stop-log").join("position")).expect("a mark");
    let (epoch, number) = mark.trim_end().split_once(' ').expect("two words");
    let number = number.parse::<u64>().expect("a number");
    let path = place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let sql = "SELECT EXISTS (SELECT 1 FROM epoch WHERE id = ?1) AND ?2 <= (SELECT seq FROM head)";
    let is_here = database.query_row(sql, rusqlite::params![epoch, number], |row| row.get(0));
    (!is_here.unwrap_or(false)).then_some(number)
}

/// Somebody says of a backup that it was in use. A closed server files what it is told, and so its
/// journal can come as far as the lost one was.
fn say_current(server: &mut Server, random: &mut Random, world: &mut World, mark: u64) {
    if server.is_ready() {
        return;
    }
    if random.below(2) == 0
        && let Some(call) = random.one_of(&world.calls)
    {
        for _ in 0..200 {
            if last_number(server) >= mark || withdraw(server, call, 0, None).is_err() {
                break;
            }
        }
    }
    if random.below(3) == 0 {
        server.restart(|_| ());
    }
    let has_come = if last_number(server) >= mark { "as far" } else { "less far" };
    let what = format!("said to be the current one: {has_come}");
    *world.lost.entry(what.clone()).or_default() += 1;
    world.log.push(what);
    let body = json!({"by": "A. Clerk", "reason": "looked at it", "database": "current"});
    let answer = server.post("staff", "/v1/release", &body);
    assert_eq!(answer, Err((409, "older-database".to_owned())), "{:#?}", world.log);
}

/// If the server is closed, somebody opens it. With good files nobody has to say which database this
/// is. Without them, and with those of a server that did a stop while it was closed, it is a backup.
fn open_again(server: &mut Server, random: &mut Random, world: &mut World, is_whole: bool) {
    if server.is_ready() {
        let in_copy = world.people_in_copy();
        world.look_after(server);
        return world.look_who_is_there(server, &in_copy);
    }
    let body = json!({"by": "A. Clerk", "reason": "looked at it"});
    let answer = server.open(&body);
    // A release writes the stop log anew. Then a copy can have acts that are not in it.
    let is_first = !std::mem::replace(&mut world.has_new_log, true);
    let (status, code) = match answer {
        Ok((_, stories)) => return file_again(server, random, world, &stories),
        Err(refused) => refused,
    };
    assert!(!is_whole || !is_first, "all of it is there again: {code} {:#?}", world.log);
    assert_eq!((status, code.as_str()), (409, "which-database"), "{:#?}", world.log);
    world.log.push("restore and release: all that it allowed ends".to_owned());
    let body = json!({"by": "A. Clerk", "reason": "the disk broke", "database": "restored"});
    let (_, stories) = server.open(&body).expect("the server opens");
    // The contacts are put on file again.
    file_again(server, random, world, &json!({"again": true, "stories": stories}));
}

/// Everybody who was on file is put there again, if a release took somebody off.
fn file_again(server: &mut Server, random: &mut Random, world: &mut World, stories: &Value) {
    let in_copy = world.people_in_copy();
    world.look_after(server);
    if stories.is_null() {
        // Whoever an earlier release took off file since the copy is not back in it. A new call with
        // them says `ask_again`.
        return world.look_who_is_there(server, &in_copy);
    }
    if stories["calls"].is_u64() || stories["stories"].is_object() {
        *world.lost.entry("two stories".to_owned()).or_default() += 1;
        world.log.push(format!("two stories: {stories}"));
        if extended::is_new() {
            world.before_they_are_back(server, random);
        }
    }
    for person in [JOHN, JANE].into_iter().filter(|person| world.on_file.contains(*person)) {
        let number = if person == JOHN { JOHNS_NUMBER } else { JANES_NUMBER };
        server.put(person, &json!([{"kind": "personal-mobile", "value": number}]));
    }
    if extended::is_new() {
        world.name_again(server, random);
    }
    if extended::is_new() && random.below(3) == 0 {
        let name = if random.below(2) == 0 { JOHN } else { JANE };
        let done = world.asks_later(server, random, name);
        assert!(!matches!(&done, Err((500.., code)) if code != "not-ready"), "{done:?}");
    }
}

/// One letter of the act after the first `known` ones is another one, or of the last one that is
/// there.
fn damage_at(path: &Path, known: usize) {
    let text = std::fs::read_to_string(path).expect("the file");
    let mut lines: Vec<String> = text.split_inclusive('\n').map(ToOwned::to_owned).collect();
    let line = lines.get(known).map_or(lines.len() - 1, |_| known);
    let line = &mut lines[line];
    // The number of the act stays, and so do the spaces.
    let at = line.find(' ').expect("a number") + 1;
    let other = if line[at..].starts_with('A') { "B" } else { "A" };
    line.replace_range(at..=at, other);
    std::fs::write(path, lines.concat()).expect("written");
}

/// One letter in the middle is another one.
fn damage(path: &Path) {
    let mut text = std::fs::read(path).expect("the file");
    let middle = text.len() / 2;
    let at = (middle..text.len()).find(|at| text[*at].is_ascii_alphanumeric()).unwrap_or(0);
    text[at] = if text[at] == b'0' { b'1' } else { b'0' };
    std::fs::write(path, text).expect("written");
}

fn withdraw(server: &Server, call: &str, party: usize, purpose: Option<&str>) -> Outcome {
    let stop = json!({"session": call, "party": party, "purpose": purpose});
    server.post("website", "/v1/withdrawals", &stop)
}

/// The process ends after the stop log has the acts, and before the database knows that.
fn crash(server: &mut Server, random: &mut Random) {
    let count = random.below(4);
    server.restart(|files| {
        let path = files.place.join("data").join("consent.sqlite");
        let database = rusqlite::Connection::open(path).expect("the database");
        let sql = "UPDATE stop SET copied = 0 WHERE number > (SELECT max(number) FROM stop) - ?1";
        database.execute(sql, [count]).expect("written");
        let sql = "UPDATE record SET said_copied = 0 WHERE said IS NOT NULL";
        database.execute(sql, []).expect("written");
    });
}

/// What can happen around the copy, with a call that is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scene {
    /// He takes back everything after that.
    JohnJoins,
    /// The copy does not know her at all.
    JaneIsFiledAndJoins,
    /// John repeats a no, and then it is said that he was in the call.
    SaysNoAgain,
    /// A dispute is closed that the copy does not have.
    WasNotTheClerk,
    /// The call for which John got the message is deleted by then.
    SaysNoToAMessage,
    /// The copy has a yes for more days than the last one.
    AgreesToLess,
    /// John is erased and put on file again. The copy has him as he was before.
    JohnIsAnew,
}

const SCENES: [Scene; 7] = [
    Scene::JohnJoins,
    Scene::JaneIsFiledAndJoins,
    Scene::SaysNoAgain,
    Scene::WasNotTheClerk,
    Scene::SaysNoToAMessage,
    Scene::AgreesToLess,
    Scene::JohnIsAnew,
];

const OPEN_DISPUTES: &str = "SELECT id FROM dispute WHERE closed IS NULL ORDER BY rowid";

/// The names that a query finds in the database of a server that runs.
fn names(server: &Server, sql: &str) -> Vec<String> {
    let path = server.files.place.join("data").join("consent.sqlite");
    let database = rusqlite::Connection::open(path).expect("the database");
    let mut statement = database.prepare(sql).expect("a query");
    let found = statement.query_map([], |row| row.get(0)).expect("an answer");
    found.collect::<Result<_, _>>().expect("the names")
}

fn last_number(server: &Server) -> u64 {
    names(server, "SELECT CAST(seq AS TEXT) FROM head")[0].parse().expect("a number")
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

/// How often the database names somebody.
const ABOUT_PERSON: &str = "SELECT (SELECT count(*) FROM person WHERE id = ?1)
    + (SELECT count(*) FROM contact WHERE person = ?1)
    + (SELECT count(*) FROM party WHERE person = ?1)
    + (SELECT count(*) FROM record WHERE person = ?1)
    + (SELECT count(*) FROM dispute WHERE person = ?1)
    + (SELECT count(*) FROM objection WHERE person = ?1)
    + (SELECT count(*) FROM asked WHERE person = ?1)";

/// Looks at a server after its start, which removes what is too old or was to be deleted.
fn look(server: &mut Server, calls: &[String]) -> (Vec<Seen>, u64, BTreeSet<String>) {
    // If the last entry is more than a week ago, somebody has to confirm the time.
    if !server.is_ready() {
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
        found.0 = count(ABOUT_PERSON, JOHN);
    });
    (seen, found.0, found.1)
}

/// How often each thing was done, and how often it was refused.
type Counts = BTreeMap<String, [u64; 2]>;

/// Counts what the server was asked, from the list of its witness, and what the steps were.
fn count(server: &Server, world: &World, counts: &mut Counts) {
    for (what, count) in &world.lost {
        counts.entry(what.clone()).or_default()[0] += count;
    }
    let mut add = |what: String, is_refused: bool| {
        counts.entry(what).or_default()[usize::from(is_refused)] += 1;
    };
    // What became of the calls, and which call a reference is of.
    let (mut over, mut gone) = (BTreeSet::new(), BTreeSet::new());
    let mut references = BTreeMap::new();
    for (sent, said) in server.heard() {
        let what = format!("{} {}", sent.method, generic(&sent.path));
        let (is_refused, answer) = (said["status"] != 200, &said["answer"]);
        add(what.clone(), is_refused);
        // What is only there after a release that found two stories.
        let is_with = |word: &str| sent.body.contains(&format!(r#""text":"{word}"#));
        for (what, is_said) in [
            (
                "a call begins with somebody who is off file",
                sent.path == "/v1/sessions" && answer["ask_again"] == true,
            ),
            ("somebody who is off file is named", said["code"] == "ask-again"),
            (
                "somebody is on file again, and is asked again",
                sent.method == "PUT" && answer["ask_again"] == true,
            ),
            ("a STOP is kept for its number", answer["result"] == "kept" && is_with("STOP")),
            ("a NO is kept for its number", answer["result"] == "kept" && is_with("NO")),
            ("a number is on nobody's file", answer["result"] == "not-on-file"),
        ] {
            if is_said {
                add(format!("new: {what}"), false);
            }
        }
        if answer["intervals"].as_array().is_some_and(|all| !all.is_empty()) {
            add("answer: intervals".to_owned(), false);
        }
        // Where the witness has to take the word of the server.
        for (what, is_said) in [
            ("second_copy is false", answer["second_copy"] == false),
            ("own_data is removed", answer["own_data"]["state"] == "removed"),
            (
                "a line is there already",
                answer["already"] == true && sent.path.contains("/parties"),
            ),
            ("each yes has ended", answer["database"] == "restored"),
            (
                "there is nothing left to object to",
                sent.path == "/v1/objections"
                    && answer["done"] == true
                    && answer["objection"].is_null(),
            ),
            ("whose a dispute is", sent.method == "GET" && sent.path.starts_with("/v1/disputes/")),
            ("a STOP or a NO is kept", answer["result"] == "kept"),
        ] {
            if is_said {
                add(format!("taken from the server: {what}"), false);
            }
        }
        let body: Value = serde_json::from_str(&sent.body).unwrap_or_default();
        let of_path = sent.path.split('/').nth(3).filter(|part| part.starts_with("ses_"));
        let of_reference = body["reference"].as_str().and_then(|one| references.get(one).cloned());
        let call = of_path.or(body["session"].as_str()).map(ToOwned::to_owned).or(of_reference);
        let Some(call) = call else { continue };
        if gone.contains(&call) {
            add(format!("call gone: {what}"), is_refused);
        } else if over.contains(&call) {
            add(format!("call over: {what}"), is_refused);
        }
        if let Some(reference) = answer["reference"].as_str() {
            references.insert(reference.to_owned(), call.clone());
        }
        if sent.path.ends_with("/end") && !sent.path.contains("/hold/") {
            over.insert(call);
        } else if answer["own_data"]["state"] == "removed" {
            gone.insert(call);
        }
    }
    let kinds =
        ["before", "after", "split", "twice", "late", "late:", "twice:", "restore", "findings"];
    for line in &world.log {
        let first = line.split(' ').next().unwrap_or_default();
        if first.parse::<u64>().is_ok() {
            add(format!("step {first:0>2}"), false);
        } else if kinds.contains(&first) {
            add(line.split(" ses_").next().unwrap_or_default().to_owned(), false);
        }
    }
    count_releases(server, counts);
}

/// What the witness found at each release of a closed server.
fn count_releases(server: &Server, counts: &mut Counts) {
    let mut add = |what: &str, by: u64| {
        if by > 0 {
            counts.entry(what.to_owned()).or_default()[0] += by;
        }
    };
    let list = std::fs::read_to_string(server.files.place.join("witness")).expect("the list");
    // Courses that the witness lets pass and counts.
    for line in list.lines().filter(|line| line.starts_with(r#"{"known":"#)) {
        let line: Value = serde_json::from_str(line).expect("a line");
        add(&format!("known: {}", line["known"].as_str().expect("a text")), 1);
    }
    for line in list.lines().filter(|line| line.contains(r#""judged":"#)) {
        let line: Value = serde_json::from_str(line).expect("a line");
        let Some(is_judged) = line["judged"].as_bool() else { continue };
        let count = |name: &str| line[name].as_u64().unwrap_or_default();
        add("the witness finds two stories", u64::from(count("found") > 0));
        add("releases of a closed server: judged", u64::from(is_judged));
        add("releases of a closed server: not judged", u64::from(!is_judged));
        let is_blank = line["blank"] == true;
        add("taken from the server: it takes more people off file", u64::from(is_blank));
        add("calls in doubt: found by the witness", count("found"));
        add("calls in doubt: named by the server only", count("more"));
    }
}

/// A copy of the database.
#[derive(Clone)]
struct Copy {
    place: PathBuf,
    /// How many calls it has, and how many requests the server had got.
    calls: usize,
    heard: usize,
    /// What happens around it.
    scene: Option<(Scene, String)>,
}

impl Copy {
    fn make(server: &mut Server, world: &World, scene: Option<(Scene, String)>) -> Self {
        let heard = server.heard().len();
        server.stop();
        let place = server.files.back_up();
        server.restart(|_| ());
        Self { place, calls: world.calls.len(), heard, scene }
    }
}

/// Puts back any of the copies again, up to three times.
fn restore_more(
    server: &mut Server,
    random: &mut Random,
    world: &mut World,
    copies: &mut Vec<Copy>,
    steps: u64,
) {
    // Any of them again, right after each other or with something in between.
    for _ in 0..=random.below(3) {
        for _ in 0..random.one_of(&[0, 0, steps]).copied().unwrap_or_default() {
            world.step(server, random);
            world.ask_all(server);
        }
        copies.append(&mut world.ahead_copies);
        if random.below(3) == 0 {
            copies.push(Copy::make(server, world, None));
        }
        let copy = random.one_of(copies).cloned().expect("a copy");
        world.log.push("restored again".to_owned());
        put_back_and_look(server, random, world, &copy);
        if let Some((scene, call)) = &copy.scene {
            world.after_restore(server, *scene, call);
        }
        world.ask_all(server);
    }
}

/// It begins at an hour of its own: an answer has the day, and some days end in the middle of it.
fn new_server(seed: u64, rules: &str) -> Server {
    let hour = i64::try_from(seed % 24).expect("an hour");
    let files = Files::new("random", rules);
    extended::name_server(&files);
    Server::plain_at(files, 1_798_502_400_000 + hour * HOUR)
}

/// One sequence, from the first call to the last restore.
#[expect(clippy::too_many_lines, reason = "one sequence, in its order")]
fn run(seed: u64, steps: u64, counts: &mut Counts) {
    let mut random = Random(seed);
    // In each second one it is enough that one of them agrees.
    let one = RULES.replace("\nabout = ", "\nparties = 'one'\nabout = ");
    let rules = if seed % 2 == 1 { &one } else { RULES };
    // In some of them more is made from the recording than its text.
    let from = rules.replace("[purpose.train]", "[purpose.train]\nfrom = 'record'");
    let rules = if extended::is_new() && seed % 3 == 1 { &from } else { rules };
    // Some begin with what 0.3.3 wrote.
    let is_old = extended::is_new() && seed % 10 == 4;
    let mut server = if is_old { extended::server_of_0_3_3() } else { new_server(seed, rules) };
    server.files.tell_witness(&json!({"sequence": seed}));
    server.files.tell_witness(&json!({"all": "since the first request"}));
    if !is_old {
        server.files.tell_witness(&json!({"texts": TEXTS}));
        server.john_is_known();
        server.confirm_time();
    }
    let clerk = json!({"contacts": [], "staff": true});
    server.send("customers", "PUT", &format!("/v1/people/{CLERK}"), &clerk).expect("a person");
    let mut world = World { days: 1 + random.below(60), ..World::default() };
    world.ahead = *random.one_of(&[0, 0, 4_000, 9_000, -4_000, -9_000]).expect("a number");
    world.on_file.extend([JOHN, CLERK]);
    if is_old {
        world.goes_on(&server);
    }
    // At the beginning nothing that was said since keeps the sweep from it.
    if extended::is_new() && (seed % 5 == 2 || seed % 20 == 14) {
        let done = world.deleted_beside_an_old_no(&mut server, &mut random);
        assert!(!matches!(&done, Err((500.., code)) if code != "not-ready"), "{done:?}");
    }
    let mut copies_at = vec![random.below(steps), random.below(steps)];
    if steps > STEPS {
        copies_at.push(random.below(steps));
    }
    let mut copies = Vec::new();
    for step in 0..steps {
        for _ in copies_at.iter().filter(|at| **at == step) {
            let scene = world.before_copy(&server, &mut random);
            let past = (extended::is_new() && random.below(2) == 0)
                .then(|| world.past_before(&server, &mut random))
                .flatten();
            if copies.len() < 2 {
                world.split(&server, &mut random, copies.len());
            }
            copies.push(Copy::make(&mut server, &world, scene.clone()));
            world.log.push("backup".to_owned());
            if let Some(call) = world.again.take() {
                let _ = withdraw(&server, &call, 0, None);
                world.ask_all(&server);
            }
            if extended::is_new() && random.below(3) > 0 {
                world.one_story(&mut server, &mut random);
            }
            if let Some(call) = past {
                let done = world.past_after(&server, &mut random, &call);
                assert!(!matches!(&done, Err((500.., code)) if code != "not-ready"), "{done:?}");
            }
            if let Some((scene, call)) = scene
                && let Err((status, code)) = world.after_copy(&server, &mut random, scene, &call)
            {
                assert!(status < 500 || code == "not-ready", "{code}: {:#?}", world.log);
            }
        }
        world.step(&mut server, &mut random);
        if let Some(call) = random.one_of(&world.calls) {
            ask_about(&server, call);
        }
    }
    let first = copies[0].clone();
    // A call that runs is removed when its end is known, or after a day.
    server.advance(DAY + HOUR);
    server.restart(|_| ());
    let calls = world.calls[..first.calls].to_vec();
    let (before, john_before, held) = look(&mut server, &calls);
    world.lose(&server, &first, "");
    server.restart(|files| files.restore(&first.place));
    let (after, john_after, _) = look(&mut server, &calls);
    let old = extended::over_thirty_days(&server);
    for ((call, before), after) in calls.iter().zip(&before).zip(&after) {
        let what = format!("{seed}: {call}\n{before:?}\n{after:?}\n{:#?}", world.log);
        assert!(after.allowed.is_subset(&before.allowed), "allowed: {what}");
        // The contract is a basis for each call that the server knows, so without any it was too old
        // and gone. The copy brings back its name for a day, and nothing of it: see the next one.
        let mut offered = after.bases.difference(&before.bases);
        assert!(
            before.bases.is_empty() || offered.all(|one| one == "fraud" && old.contains(call)),
            "offered: {what}"
        );
        let is_gone = before.is_there || !after.is_there;
        assert!(is_gone || world.is_kept_by_dispute(&server, call, after), "deleted: {what}");
        assert!(!held.contains(call) || after.is_there, "on hold: {what}");
    }
    assert!(john_before > 0 || john_after == 0, "{seed}: erased\n{:#?}", world.log);

    // It goes on with the first copy, and then somebody finds the second one.
    world.log.push("restored".to_owned());
    if let Some((scene, call)) = &first.scene {
        world.after_restore(&server, *scene, call);
    }
    world.split(&server, &mut random, 2);
    for _ in 0..steps / 3 {
        world.step(&mut server, &mut random);
        world.ask_all(&server);
    }
    let second = &copies[1];
    put_back_and_look(&mut server, &mut random, &mut world, second);
    if let Some((scene, call)) = &second.scene {
        world.after_restore(&server, *scene, call);
    }
    world.split(&server, &mut random, 3);
    if steps > STEPS {
        restore_more(&mut server, &mut random, &mut world, &mut copies, steps / 4);
    }
    if extended::is_new() && steps > STEPS && random.below(3) > 0 {
        copies.append(&mut world.ahead_copies);
        world.lose_the_log(&mut server, &mut random, &copies);
    }
    if extended::is_new() {
        // What the witness finds wrong in an answer it says at the next question.
        world.ask_all(&server);
    }
    server.stop();
    count(&server, &world, counts);
    copies.append(&mut world.ahead_copies);
    let copies = copies.iter().filter_map(|copy| copy.place.parent());
    for place in copies.chain([server.files.place.as_path()]) {
        std::fs::remove_dir_all(place).expect("removed");
    }
}

#[test]
fn a_restore_allows_nothing_that_was_refused_and_keeps_nothing_that_was_deleted() {
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse::<u64>().ok());
    let first = number("CONSENT_FIRST").unwrap_or(0);
    let seeds = first..first + number("CONSENT_SEQUENCES").unwrap_or(SEQUENCES);
    let steps = number("CONSENT_STEPS").unwrap_or(STEPS);
    let counts = Mutex::new(Counts::new());
    let is_bad = |seed: &u64| {
        eprintln!("--- sequence {seed}");
        let run = || run(*seed, steps, &mut counts.lock().unwrap_or_else(PoisonError::into_inner));
        std::panic::catch_unwind(run).is_err()
    };
    let bad: Vec<_> = seeds.filter(is_bad).collect();
    for (what, [done, refused]) in &*counts.lock().unwrap_or_else(PoisonError::into_inner) {
        eprintln!("{done:>9} done {refused:>9} refused  {what}");
    }
    assert!(bad.is_empty(), "these sequences: {bad:?}");
}

/// What `acts_of_erased` finds: an act that names Jane after her erasure, unless she was put on file
/// again, and one of before it always.
#[test]
fn an_act_that_names_somebody_erased_is_found() {
    use aws_lc_rs::aead;
    // The first act has the number 1.
    for (number, is_back, expected) in
        [(1_000_000, false, 1), (1_000_000, true, 0), (0, false, 1), (0, true, 1)]
    {
        let server = Server::plain(&format!("names-{number}-{is_back}"), common::RULES);
        server.put(JANE, &json!([{"kind": "personal-mobile", "value": JANES_NUMBER}]));
        let path = format!("/v1/people/{JANE}");
        server.send("customers", "DELETE", &path, &Value::Null).expect("erased");
        if is_back {
            server.put(JANE, &json!([]));
        }
        assert_eq!(acts_of_erased(&server, JANE), [0, 0]);
        let place = &server.files.place;
        let nonce = [7; 12];
        let mut act = json!({"act": "contact-stopped", "id": "ctc_a", "person": JANE})
            .to_string()
            .into_bytes();
        let sealed = aead::Nonce::assume_unique_for_key(nonce);
        act_key(place)
            .seal_in_place_append_tag(sealed, aead::Aad::from("stop"), &mut act)
            .expect("sealed");
        let database = rusqlite::Connection::open(place.join("data").join("consent.sqlite"));
        let sql = "INSERT INTO stop (number, act, hash, mac, copied) VALUES (?1, ?2, x'', x'', 1)";
        let act = [&nonce[..], &act].concat();
        database.expect("the database").execute(sql, (number, act)).expect("filed");
        assert_eq!(acts_of_erased(&server, JANE), [expected, 0], "{number} {is_back}");
    }
}
