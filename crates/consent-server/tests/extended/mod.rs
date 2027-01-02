// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the random sequences do since the release of a closed server has a rule of its own, and since
//! an interval ends when a no was said. `CONSENT_GENERATOR=old` leaves all of it out, and then each
//! seed gives the sequence that it gave before.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::LazyLock;

use serde_json::{Value, json};

use super::common::{
    DAY, Files, HOUR, JANES_NUMBER, JOHN, JOHNS_NUMBER, MINUTE, Outcome, SECOND, Server, text,
};
use super::{
    ABOUT_PERSON, CLERK, Copy, JANE, Line, NEW_CALL, Random, Seen, TEXT_MESSAGE, World, acts_of,
    acts_of_erased, ask_about, damage_at, file_again, look, make_checkpoint, names, put_back,
    reply, withdraw,
};

/// A number that is nobody's at first.
const OTHER_NUMBER: &str = "+12025550142";
/// How long the rules keep what somebody said.
const RECORD_DAYS: u64 = 10;
/// Each of them keeps the call.
const HOLDS: [&str; 3] = ["dispute", "legal-hold", "billing"];

static IS_OLD: LazyLock<bool> =
    LazyLock::new(|| std::env::var("CONSENT_GENERATOR").is_ok_and(|which| which == "old"));

pub(super) fn is_new() -> bool {
    !*IS_OLD
}

/// The calls for which an offer is over that somebody can object to, as it is for 30 days. Whoever
/// joined such a call since the copy and objected can be out of the stop log, and nothing of theirs
/// is kept.
pub(super) fn over_thirty_days(server: &Server) -> BTreeSet<String> {
    older_than(server, 30)
}

fn older_than(server: &Server, days: u64) -> BTreeSet<String> {
    let sql = format!(
        "SELECT id FROM session WHERE began < 1000 * (strftime('%s', '{}') - {days} * 86400)",
        &server.time()[..19]
    );
    names(server, &sql).into_iter().collect()
}

/// Why staff put a call on hold. The old generator has one reason for each step.
pub(super) fn hold(random: &mut Random, old: &'static str) -> Value {
    let reason = if is_new() { *random.one_of(&HOLDS).expect("a reason") } else { old };
    json!({"by": "x", "reason": reason})
}

/// Whether an open dispute is all that there is about this call. A closed server that did not know of a
/// deletion can have opened it. An older copy gets that alone, and it keeps the recording.
fn has_only_a_dispute(server: &Server, call: &str) -> bool {
    let open = "SELECT session FROM dispute WHERE closed IS NULL AND session IS NOT NULL
        EXCEPT SELECT session FROM party EXCEPT SELECT session FROM objection
        EXCEPT SELECT session FROM record";
    names(server, open).iter().any(|one| one == call)
}

/// Whether a dispute is open that keeps this call: one that was opened before the call was too old, or
/// with `is_any` at any time, as for one that waits for its deletion.
fn has_dispute(server: &Server, call: &str, is_any: bool) -> bool {
    let sql = format!(
        "SELECT s.id FROM session s WHERE s.id = '{call}' AND EXISTS (SELECT 1 FROM dispute x
            WHERE x.closed IS NULL
            AND ({is_any} OR x.time < {RECORD_DAYS} * {DAY} + max(s.began, coalesce(s.ended, 0),
                coalesce((SELECT max(max(e.time, coalesce(e.body ->> '$.record.time', 0),
                        coalesce(e.body ->> '$.record.until', 0)))
                    FROM record y JOIN event e USING (seq) WHERE y.session = s.id
                        AND e.body ->> '$.record.by' IS NOT 'name-removed'), 0)))
            AND (x.session = s.id
                OR x.person IN (SELECT p.person FROM party p WHERE p.session = s.id)
                OR EXISTS (SELECT 1 FROM disputed d JOIN record r ON r.seq = d.record
                    WHERE d.dispute = x.id AND s.id IN (r.session, r.origin))))"
    );
    !names(server, &sql).is_empty()
}

/// Whether the server took a hold of this call, or its end, after it last said that the data is gone.
/// A release makes a hold for two stories itself, and then only its end is asked for.
fn was_held_since(server: &Server, call: &str) -> bool {
    let of_call = format!("/v1/sessions/{call}/");
    let (mut references, mut was_held) = (BTreeSet::new(), false);
    for (sent, said) in server.heard() {
        let answer = &said["answer"];
        if let Some(what) = sent.path.strip_prefix(&of_call) {
            references.extend(answer["reference"].as_str().map(ToOwned::to_owned));
            was_held |= what.starts_with("hold") && said["status"] == 200;
        } else if answer["own_data"]["state"] == "removed" {
            let body: Value = serde_json::from_str(&sent.body).unwrap_or_default();
            let is_this = body["reference"].as_str().is_some_and(|one| references.contains(one));
            was_held &= !is_this;
        }
    }
    was_held
}

/// The same questions for a summary of the call: whoever agreed to that alone did not agree to the
/// whole, and whoever agreed to the whole agreed to that.
pub(super) fn ask_for_a_summary(server: &Server, call: &str) {
    let mut body =
        json!({"purpose": "record", "session": call, "detail": "summary", "used_by": "x"});
    let _ = server.post("recorder", "/v1/decisions", &body);
    body.as_object_mut()
        .expect("an object")
        .retain(|name, _| name == "purpose" || name == "detail");
    let _ = server.post("recorder", &format!("/v1/sessions/{call}/agreed"), &body);
}

/// The recorder asks what it may keep. The witness knows what nobody agreed to.
pub(super) fn ask_agreed(server: &Server, call: &str) {
    for purpose in ["record", "transcribe"] {
        let path = format!("/v1/sessions/{call}/agreed");
        let _ = server.post("recorder", &path, &json!({"purpose": purpose}));
    }
}

/// The same questions, and those for one recipient.
fn ask_for(server: &Server, call: &str, recipient: Option<&str>) {
    ask_about(server, call);
    let Some(recipient) = recipient else { return };
    for (purpose, detail) in [("record", "full"), ("record", "summary"), ("transcribe", "full")] {
        let mut body = json!({"purpose": purpose, "detail": detail, "recipient": recipient});
        let _ = server.post("recorder", &format!("/v1/sessions/{call}/agreed"), &body);
        (body["session"], body["used_by"]) = (call.into(), "x".into());
        let _ = server.post("recorder", "/v1/decisions", &body);
    }
}

/// The server as it was before a copy was put in the place of its database.
pub(super) struct Before {
    calls: Vec<String>,
    seen: Vec<Seen>,
    /// How much there was in John's name.
    john: u64,
    held: BTreeSet<String>,
    /// The calls that the copy has, and the persons.
    in_copy: BTreeSet<String>,
    people: BTreeSet<String>,
    /// Those that staff put on hold since then, while the server was closed.
    on_hold: BTreeSet<String>,
}

/// The calls whose hold staff ended before this copy was made, and that nobody put on hold since. In
/// the copy that end stands, also if the server has the hold again from an older one.
fn free_in(server: &Server, copy: &Path) -> BTreeSet<String> {
    let list = std::fs::read_to_string(server.files.place.join("witness")).expect("the list");
    let mut entries = list.lines().map(|line| {
        let entry: Value = serde_json::from_str(line).expect("a line");
        entry
    });
    let (mut free, mut is_in_copy) = (BTreeSet::new(), true);
    while let Some(entry) = entries.next() {
        is_in_copy &= entry["copy"].as_str().map(Path::new) != Some(copy);
        let path = entry["path"].as_str().unwrap_or_default();
        let Some((call, what)) =
            path.strip_prefix("/v1/sessions/").and_then(|path| path.split_once('/'))
        else {
            continue;
        };
        if !matches!(what, "hold" | "hold/end") || entries.next().is_none_or(|a| a["status"] != 200)
        {
            continue;
        }
        if what == "hold" {
            free.remove(call);
        } else if is_in_copy {
            free.insert(call.to_owned());
        }
    }
    free
}

/// The names that a query finds in a copy.
fn names_in(place: &Path, sql: &str) -> BTreeSet<String> {
    let database = rusqlite::Connection::open(place.join("consent.sqlite")).expect("the copy");
    let mut statement = database.prepare(sql).expect("a query");
    let found = statement.query_map([], |row| row.get(0)).expect("an answer");
    found.collect::<Result<_, _>>().expect("the names")
}

/// A server of today on files that the released 0.3.3 wrote. With them is the list of what was said to
/// it, as the witness writes it. It is a minute later.
pub(super) fn server_of_0_3_3() -> Server {
    let files = Files::made_by("random", "0.3.3");
    let list = std::fs::read_to_string(files.place.join("witness")).expect("the list");
    let mut times = list
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).expect("a line")["now"].as_i64());
    let end = times.next().expect("a time");
    files.tell_witness(&json!({"old": "0.3.3"}));
    name_server(&files);
    Server::plain_at(files, end + MINUTE)
}

/// Without a name a server gives no recorder its list.
pub(super) fn name_server(files: &Files) {
    std::fs::write(files.place.join("server-name"), "main").expect("named");
}

/// Calls that begin by the right clock and go on by a wrong one.
struct OverBoth {
    /// Everybody agreed in it.
    agreed: Option<String>,
    johns: Option<String>,
    /// Its Call-ID comes again by the wrong clock.
    twin: Option<(String, String)>,
}

impl World {
    /// Takes up the calls that are there at the start.
    pub(super) fn goes_on(&mut self, server: &Server) {
        for (sent, said) in server.heard() {
            let body: Value = serde_json::from_str(&sent.body).unwrap_or_default();
            let (Some(call), "/v1/sessions") = (said["answer"]["session"].as_str(), &*sent.path)
            else {
                continue;
            };
            let name = |party: &Value| match party["taken_for"].as_str() {
                Some(JOHN) => Some(JOHN),
                Some(CLERK) => Some(CLERK),
                _ => None,
            };
            let parties = body["parties"].as_array().into_iter().flatten();
            let lines = parties.map(|party| super::Line { name: name(party) }).collect();
            self.lines.insert(call.to_owned(), lines);
            self.calls.push(call.to_owned());
        }
        self.find_disputes(server);
        self.made("a start with the data of 0.3.3");
        self.ask_all(server);
    }

    /// Counts one thing that only these sequences do.
    pub(super) fn made(&mut self, what: &str) {
        *self.lost.entry(format!("new: {what}")).or_default() += 1;
        self.log.push(format!("  new: {what}"));
    }

    /// One of the steps that the old generator does not have.
    pub(super) fn new_step(&mut self, server: &mut Server, random: &mut Random) {
        let what = random.below(44);
        self.log.push(format!("new step {what}"));
        let done = match what {
            0..=5 => self.intervals(server, random),
            6 | 7 => self.number_moves(server, random),
            8 => self.number_of_two(server, random),
            9 => self.stop_messages(server, random),
            10 => self.message_later(server, random),
            11 | 12 => self.weeks(server, random),
            13 => {
                self.clock_ahead(server, random);
                Ok(Value::Null)
            }
            14 => self.a_year(server, random),
            15 => self.old_number(server, random),
            16 if random.below(2) == 0 => self.beside_a_no(server, random),
            16 => self.same_time(server, random),
            17 => self.of_a_summary(server, random),
            18..=23 => self.for_less(server, random),
            24 | 25 => self.refused_less(server, random),
            26 => self.less_to_closed(server, random),
            27 => self.report_twice(server, random),
            28 => self.staff_delete(server, random),
            29 => self.starts_again(server, random),
            30..=34 => self.recorder_works(server, random),
            36 | 37 => self.name_to_closed(server, random),
            38 | 39 => self.less_of_a_source(server, random),
            40 | 41 => self.less_while_ahead(server, random),
            42 | 43 => self.not_their_line(server, random),
            _ => self.clerk_agrees(server, random),
        };
        if let Err((status, code)) = done {
            assert!(status < 500 || code == "not-ready", "{code}: {:#?}", self.log);
        }
    }

    /// Somebody agreed to all of it, and says then "only a summary" or "only for a day" in a way that is
    /// refused. They can say more again later.
    fn refused_less(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        if random.below(4) == 0 {
            return self.less_of_a_program(server, random);
        }
        (self.is_hasty, self.is_untimed, self.days) = (false, false, 60);
        let call = self.call_of(server, random, None)?;
        let yes = json!({"record": true, "transcribe": true});
        for party in [0, 2] {
            self.say(server, &call, party, &yes, "key-press", false);
        }
        ask_about(server, &call);
        let party = if self.lines[&call].len() > 2 && random.below(2) == 0 { 2 } else { 0 };
        server.advance(SECOND * random.one_of(&[1, 30, 3600]).expect("a time"));
        let ago = SECOND * random.one_of(&[0, 60]).expect("a time");
        let at = text(server.now().saturating_add_signed(-ago));
        let mut body = json!({
            "party": party, "answers": {"record": true}, "by": "key-press", "at": at, "days": 60,
            "prompt": {"id": "p", "version": 1, "language": "en"}, "detail": "summary",
            "scope": random.one_of(&["this", "all"]).expect("a scope"),
        });
        match random.below(10) {
            // The text asks for the recording alone, and then only that yes is over.
            7 | 8 => {
                body["prompt"]["version"] = 2.into();
                body["answers"]["transcribe"] = true.into();
            }
            0 => (body["detail"], body["days"]) = ("full".into(), 1.into()),
            1 => body["detail"] = "sumary".into(),
            2 => body["party"] = 1.into(),
            3 => (body["detail"], body["days"]) = ("full".into(), "one".into()),
            4 => body["by"] = "staff-login".into(),
            5 => body["prompt"] = Value::Null,
            6 => _ = server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({})),
            _ => {}
        }
        let path = format!("/v1/sessions/{call}/evidence");
        let done = server.post("switchboard", &path, &body);
        let word = done.map_or_else(|error| error.1, |_| "taken".to_owned());
        self.made(&format!("a yes for less: {word}"));
        ask_about(server, &call);
        // One of a later call, for which it can count too.
        if random.below(2) == 0 {
            let later = self.call_of(server, random, Some(JOHN))?;
            ask_about(server, &later);
        }
        if random.below(2) == 0 {
            self.say(server, &call, party, &yes, "key-press", false);
            ask_about(server, &call);
            // The same report once more is not said once more.
            if random.below(2) == 0 {
                let _ = server.post("switchboard", &path, &body);
                self.made("a refused yes for less came twice");
                ask_about(server, &call);
            }
        }
        if random.below(3) == 0 {
            server.restart(|_| ());
            ask_about(server, &call);
        }
        Ok(Value::Null)
    }

    /// John agreed to all of it for all calls. In a later one nobody has a name yet, and "only a summary"
    /// is reported for the line of the program. Then the other line turns out to be his.
    fn less_of_a_program(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        (self.is_hasty, self.days) = (false, 60);
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let first = self.call_of(server, random, Some(JOHN))?;
        self.john_confirms(server, &first);
        self.says_for(server, &first, (60, "full"), true, None, 0)?;
        server.advance(MINUTE);
        let call = self.call_of(server, random, None)?;
        let body = json!({
            "party": 1, "answers": {"record": true, "transcribe": true}, "by": "key-press",
            "at": self.time(server, &call), "days": 60, "scope": "this", "detail": "summary",
            "prompt": {"id": "p", "version": 1, "language": "en"},
        });
        let path = format!("/v1/sessions/{call}/evidence");
        for _ in 0..=random.below(2) {
            let _ = server.post("switchboard", &path, &body);
        }
        if random.below(3) == 0 {
            server.restart(|_| ());
        }
        server.advance(MINUTE);
        self.name_as(server, &call, 0, JOHN, false)?;
        self.john_confirms(server, &call);
        self.others_agree(server, &call, None);
        ask_about(server, &call);
        self.made("a yes for less on the line of a program");
        Ok(Value::Null)
    }

    /// John agreed to all of it, and a closed server hears that he wants less: in the call, or by a code
    /// that was asked for before. After that he can have said more again.
    fn less_to_closed(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        if !server.is_ready() {
            return Ok(Value::Null);
        }
        (self.is_hasty, self.is_untimed, self.days, self.detail) = (false, false, 60, "full");
        self.file_as(server, JOHN, JOHNS_NUMBER);
        server.advance(2 * HOUR);
        let call = self.call_of(server, random, Some(JOHN))?;
        let yes = json!({"record": true});
        for party in [0, 2] {
            self.say(server, &call, party, &yes, "key-press", false);
        }
        server.advance(MINUTE);
        let scope = random.one_of(&["this", "all"]).expect("a scope");
        let by_code = random.below(2) == 0;
        let text = if by_code {
            let items = json!([{"purpose": "record", "scope": scope, "detail": "summary"}]);
            let code = server.confirm(&call, &json!({"party": 0, "items": items}))?;
            self.was_asked(server, TEXT_MESSAGE);
            format!("{} {code}", server.word())
        } else {
            String::new()
        };
        server.advance(MINUTE);
        let is_overtaken = random.below(3) == 0;
        if is_overtaken {
            self.say(server, &call, 0, &yes, "key-press", false);
        }
        ask_about(server, &call);
        let path = format!("/v1/sessions/{call}/evidence");
        let done = self.tell_closed(server, random, None, |server| {
            if by_code {
                return reply(server, TEXT_MESSAGE, JOHNS_NUMBER, &text);
            }
            let body = json!({
                "party": 0, "answers": yes, "by": "key-press", "at": server.time(), "days": 60,
                "prompt": {"id": "p", "version": 1, "language": "en"}, "detail": "summary",
                "scope": scope,
            });
            server.post("switchboard", &path, &body)
        });
        let word = done.map_or_else(|error| error.1, |_| "taken".to_owned());
        let how = if by_code { "a code" } else { "a yes" };
        let since = if is_overtaken { ", and more was said before" } else { "" };
        self.made(&format!("to a closed server: {how} for less: {word}{since}"));
        ask_about(server, &call);
        Ok(Value::Null)
    }

    /// The same report of a call comes twice, and it is one call. If somebody said something in between, it
    /// is none any more.
    fn report_twice(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let mut word = || format!("{:016x}", random.below(u64::MAX));
        let (key, id) = (word() + &word(), word() + "@pbx");
        let body = json!({
            "key": key, "call_ids": [id], "recorder": self.recorder(),
            "parties": [{"kind": "human", "number": JANES_NUMBER}, {"kind": "machine"}],
        });
        let first = server.post("switchboard", "/v1/sessions", &body)?;
        server.advance(SECOND * random.one_of(&[0, 1, 30]).expect("a time"));
        let call = first["session"].as_str().expect("a name").to_owned();
        self.lines.insert(call.clone(), vec![Line::default(), Line::default()]);
        self.calls.push(call.clone());
        let is_late = random.below(2) == 0;
        if is_late {
            let yes = json!({"record": true});
            self.say(server, &call, 0, &yes, "key-press", false);
        }
        let second = server.post("switchboard", "/v1/sessions", &body);
        if !is_late {
            let second = second?;
            assert_eq!((&first["session"], &second["already"]), (&second["session"], &json!(true)));
        }
        self.answer(server, random, &call, 0);
        ask_about(server, &call);
        self.made(if is_late { "a report twice, with a word between" } else { "a report twice" });
        Ok(Value::Null)
    }

    /// Staff delete a call by its name.
    fn staff_delete(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let Some(call) = random.one_of(&self.calls).cloned() else { return Ok(Value::Null) };
        let path = format!("/v1/sessions/{call}/delete");
        let answer = server.post("staff", &path, &json!({"by": "x", "reason": "x"}))?;
        self.made("a deletion by staff");
        ask_about(server, &call);
        Ok(answer)
    }

    /// John says no for all calls. More than a year later a call is deleted, and right after that he goes
    /// off file, which leaves his old no on the line of another call. That one has its time of before, and
    /// the deletion none. So the sweep must not take it for as old (SRV-444): a copy of before has the call.
    pub(super) fn deleted_beside_an_old_no(
        &mut self,
        server: &mut Server,
        random: &mut Random,
    ) -> Outcome {
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let old = self.call_of(server, random, Some(JOHN))?;
        withdraw(server, &old, 0, None)?;
        server.advance(DAY * i64::try_from(390 + random.below(50)).expect("a number"));
        server.restart(|_| ());
        Self::is_confirmed(server);
        (self.is_hasty, self.is_untimed, self.days) = (false, false, 60);
        let call = self.call_of(server, random, None)?;
        for party in 0..self.lines[&call].len() {
            if party != 1 {
                self.say(server, &call, party, &json!({"record": true}), "key-press", false);
            }
        }
        ask_about(server, &call);
        server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({}))?;
        let johns = self.call_of(server, random, Some(JOHN))?;
        let copy = Copy::make(server, self, None);
        let path = format!("/v1/sessions/{call}/delete");
        server.post("staff", &path, &json!({"by": "x", "reason": "x"}))?;
        self.erase(server, JOHN)?;
        for _ in 0..=random.below(3) {
            server.advance(DAY + HOUR);
            server.restart(|_| ());
        }
        ask_about(server, &johns);
        self.lose(server, &copy, "");
        server.restart(|files| files.restore(&copy.place));
        Self::is_confirmed(server);
        self.log.push("a copy of before the deletion beside an old no".to_owned());
        let there = names(server, "SELECT id FROM session WHERE NOT removed AND NOT deleted");
        assert!(!there.contains(&call), "deleted, and there again: {call}: {:#?}", self.log);
        ask_about(server, &call);
        self.read_list(server);
        self.made("a deletion, an old no after it, and the sweep");
        self.file_as(server, JOHN, JOHNS_NUMBER);
        Ok(Value::Null)
    }

    /// STOP and then START, from the number itself.
    fn starts_again(&mut self, server: &Server, random: &mut Random) -> Outcome {
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let ways: [&[&str]; 3] = [&["STOP", "START"], &["START"], &["STOP", "START", "STOP"]];
        for word in *random.one_of(&ways).expect("some words") {
            reply(server, TEXT_MESSAGE, JOHNS_NUMBER, word)?;
        }
        self.made("STOP and START");
        self.asks_later(server, random, JOHN)
    }

    /// Who records the next call. Of each fourth one nobody knows it.
    pub(super) fn recorder(&self) -> Option<&'static str> {
        (is_new() && self.calls.len() % 4 < 3).then_some("relay-1")
    }

    /// The recorder reads its list from the beginning, and what is new. The witness knows what has to be
    /// in both. A closed server has none.
    pub(super) fn read_list(&self, server: &Server) {
        if !is_new() {
            return;
        }
        let path = "/v1/recordings/changes?recorder=relay-1";
        let _ = server.send("files", "GET", path, &Value::Null);
        let after = self.read.borrow().as_ref().map(|after| format!("{path}&after={after}"));
        let path = after.as_deref().unwrap_or(path);
        if let Ok(list) = server.send("files", "GET", path, &Value::Null) {
            let next = list["next"].as_str().expect("a place").to_owned();
            self.read.replace(Some(next));
        }
        // And staff read what waits for them.
        let _ = server.send("staff", "GET", "/v1/holds", &Value::Null);
    }

    /// The entries of the list that ask for something, or those of one call.
    fn entries(server: &Server, call: Option<&str>) -> Vec<Value> {
        let path = "/v1/recordings/changes?recorder=relay-1";
        let mut list = server.send("files", "GET", path, &Value::Null).unwrap_or_default();
        let mut changes: Vec<Value> =
            list["changes"].as_array_mut().map(std::mem::take).unwrap_or_default();
        changes.retain(|one| {
            call.map_or(one["state"] == "deleted" || one["state"] == "erased", |call| {
                one["session"] == call
            })
        });
        changes
    }

    /// The recorder says that it did what this entry asks for, or something else.
    fn says_done(&mut self, server: &Server, entry: &Value, what: &str) {
        let call = entry["session"].as_str().expect("a call");
        let body = json!({"what": what, "place": entry["place"]});
        let done = server.post("files", &format!("/v1/recordings/{call}/done"), &body);
        let word = done.as_ref().map_or_else(|error| error.1.as_str(), |_| "taken");
        self.made(&format!("a recorder says {what} of one that is {}: {word}", entry["state"]));
    }

    /// Something happens to the recording of a call, the recorder hears of it and does it. Its word can
    /// come late, when something else came in between.
    fn recorder_works(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        if !server.is_ready() {
            return Ok(Value::Null);
        }
        if random.below(4) == 0 {
            // It does all that waits.
            for entry in Self::entries(server, None) {
                let what = entry["state"].as_str().expect("a word").to_owned();
                self.says_done(server, &entry, &what);
            }
            self.read_list(server);
            return Ok(Value::Null);
        }
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let call = self.call_of(server, random, Some(JOHN))?;
        self.is_hasty = false;
        self.say(server, &call, 0, &json!({"record": true}), "key-press", false);
        self.read_list(server);
        let by = json!({"by": "x", "reason": "x"});
        let hold = json!({"by": "x", "reason": "billing"});
        let of_call = |what: &str| format!("/v1/sessions/{call}/{what}");
        let whose = json!({"session": call, "party": 0, "about": call});
        let mut first = None;
        for _ in 0..2 + random.below(4) {
            let what = random.below(7);
            self.log.push(format!("  of its recording: {what}"));
            let _ = match what {
                0 | 1 => server.post("staff", &of_call("delete"), &by),
                2 => server.post("staff", &of_call("hold"), &hold),
                3 => server.post("staff", &of_call("hold/end"), &json!({"by": "x"})),
                4 => self.erase(server, JOHN),
                5 => {
                    server.post("website", "/v1/withdrawals", &json!({"session": call, "party": 0}))
                }
                _ => {
                    let answer = server.post("website", "/v1/disputes", &whose);
                    if let Ok(answer) = &answer {
                        let id = answer["dispute"].as_str().expect("a name").to_owned();
                        self.disputes.push((id, call.clone(), 0));
                    }
                    answer
                }
            };
            self.read_list(server);
            ask_about(server, &call);
            // The first entry is an old one later.
            let last = Self::entries(server, Some(&call)).pop();
            first = first.or_else(|| last.clone());
            let entry = if random.below(3) == 0 { &first } else { &last };
            if let Some(entry) = entry.clone()
                && random.below(2) == 0
            {
                let what = if entry["state"] == "erased" { "erased" } else { "deleted" };
                self.says_done(server, &entry, what);
                self.read_list(server);
            }
        }
        if random.below(3) == 0 {
            server.restart(|_| ());
        }
        self.read_list(server);
        ask_about(server, &call);
        Ok(Value::Null)
    }

    /// Everybody agrees, and later it is reported what happened in between: a no, somebody who left or
    /// somebody who joined. The recorder asks before and after that, and once more after a new yes.
    fn intervals(&mut self, server: &Server, random: &mut Random) -> Outcome {
        self.is_hasty = false;
        self.days = 60;
        let call = self.call_of(server, random, None)?;
        let yes = json!({"record": true, "transcribe": true});
        let seconds = |random: &mut Random| i64::try_from(random.below(900)).expect("a number");
        if random.below(2) == 0 {
            // They are asked a while after the call began.
            server.advance((15 + seconds(random)) * SECOND);
        }
        // One of them can say nothing, and with some rules that is enough.
        let is_alone = random.below(4) == 0;
        for party in if is_alone { vec![0] } else { vec![0, 2] } {
            self.say(server, &call, party, &yes, "key-press", false);
        }
        ask_agreed(server, &call);
        for _ in 0..=random.below(3) {
            server.advance((20 + seconds(random)) * SECOND);
            let ago = u64::try_from((3 + seconds(random)) * SECOND).expect("a number");
            // It can be from before the call began, and then nothing is left.
            let at = text(server.now().saturating_sub(ago));
            let party = if self.lines[&call].len() > 2 && random.below(2) == 0 { 2 } else { 0 };
            // Often the only one who agreed leaves.
            let is_last = is_alone && random.below(2) == 0;
            let party = if is_last { 0 } else { party };
            match if is_last { 3 } else { random.below(6) } {
                0..=2 => {
                    let mut body = json!({
                        "party": party, "answers": {"record": false}, "by": "key-press", "at": at,
                    });
                    if random.below(4) == 0 {
                        body["scope"] = "all".into();
                    }
                    let path = format!("/v1/sessions/{call}/evidence");
                    server.post("switchboard", &path, &body)?;
                    self.made("a no that comes late, with its time");
                }
                3 => {
                    let path = format!("/v1/sessions/{call}/parties/{party}/left");
                    server.post("switchboard", &path, &json!({"at": at}))?;
                    self.made("a leaving that comes late, with its time");
                }
                4 => {
                    self.join(server, random, &call);
                    self.made("somebody joins between two intervals");
                }
                _ => _ = withdraw(server, &call, party, None)?,
            }
            ask_agreed(server, &call);
            if random.below(2) == 0 {
                self.say(server, &call, party, &yes, "key-press", false);
                ask_agreed(server, &call);
            }
        }
        ask_about(server, &call);
        Ok(Value::Null)
    }

    /// John agrees for all calls, with ends of different lengths. The last one counts, also when it is
    /// over and its data was removed. He is asked nothing in the calls some weeks later.
    fn weeks(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        self.is_hasty = false;
        self.file_as(server, JOHN, JOHNS_NUMBER);
        if server.count_messages() == 0 || random.below(3) == 0 {
            // A contact is asked only when it is old enough.
            server.advance(8 * DAY);
            Self::is_confirmed(server);
        }
        let call = self.call_of(server, random, Some(JOHN))?;
        self.john_confirms(server, &call);
        for _ in 0..=random.below(5) {
            let what = *random.one_of(&["record", "transcribe", "train"]).expect("a purpose");
            self.days = *random.one_of(&[1, 3, 8, 20, 45, 90, 365]).expect("a number");
            self.say(server, &call, 0, &json!({what: true}), "key-press", true);
            server.advance(HOUR * i64::try_from(random.below(40)).expect("a number"));
        }
        self.made("yeses for all calls with ends of different lengths");
        for _ in 0..=random.below(2) {
            server.advance(DAY * i64::try_from(3 + random.below(25)).expect("a number"));
            // Whatever is too old goes now.
            server.restart(|_| ());
            Self::is_confirmed(server);
            self.made("a jump of up to four weeks, and a sweep");
            let later = self.call_of(server, random, Some(JOHN))?;
            self.john_confirms(server, &later);
            self.say(server, &later, 2, &json!({"record": true}), "key-press", false);
            ask_about(server, &later);
            ask_about(server, &call);
        }
        Ok(Value::Null)
    }

    /// Yeses with one time and other terms: they hold only for what each of them allows, in any order.
    /// One that is sent again changes nothing.
    fn same_time(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        self.is_hasty = false;
        self.days = 60;
        let name =
            if random.below(2) == 0 && self.on_file.contains(JOHN) { Some(JOHN) } else { None };
        let call = self.call_of(server, random, name)?;
        self.say(server, &call, 2, &json!({"record": true}), "key-press", false);
        let scope = if name.is_some() && random.below(2) == 0 { "all" } else { "this" };
        let answers = json!({"record": true});
        server.wait_before(&answers);
        let mut terms = vec![(60, "full"), (1, "full"), (60, "summary"), (1, "summary")];
        let mut body = json!({
            "party": 0, "answers": answers, "by": "key-press", "at": self.time(server, &call),
            "scope": scope, "prompt": {"id": "p", "version": 1, "language": "en"},
        });
        let mut sent = Vec::new();
        for _ in 0..2 + random.below(2) {
            let one = *random.one_of(&terms).expect("the terms");
            terms.retain(|other| *other != one);
            sent.push(one);
        }
        if random.below(2) == 0 {
            sent.push(sent[0]);
            self.made("an answer again, after another one with its time");
        }
        let path = format!("/v1/sessions/{call}/evidence");
        for (days, detail) in sent {
            (body["days"], body["detail"]) = (days.into(), detail.into());
            // It can be refused, and then what was said before holds.
            let _ = server.post("switchboard", &path, &body);
            ask_about(server, &call);
        }
        self.made("yeses with one time and other terms");
        ask_agreed(server, &call);
        server.advance(DAY + MINUTE);
        ask_about(server, &call);
        ask_agreed(server, &call);
        Ok(Value::Null)
    }

    /// John says no for all calls. Later he says it in another call, and a line without a name agrees
    /// within seconds of that. He says it in a third one, and only then that line gets his name. When the
    /// name goes, the no from beside the yes has to stay with the line: no time was agreed to.
    fn beside_a_no(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        (self.is_hasty, self.days) = (false, 60);
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let before = self.call_of(server, random, Some(JOHN))?;
        let other = self.call_of(server, random, None)?;
        self.others_agree(server, &other, None);
        if random.below(4) > 0 {
            // Then the first no ends something too.
            let yes = json!({"record": true, "transcribe": true});
            self.say(server, &other, 0, &yes, "key-press", false);
        }
        server.advance(MINUTE);
        withdraw(server, &before, 0, None)?;
        server.advance(MINUTE * i64::try_from(1 + random.below(60)).expect("a number"));
        // The same no in the same call is one no with two times. The finding takes the calls in the
        // order of their names, and his own one has to be before the other.
        let mut one = self.call_of(server, random, Some(JOHN))?;
        for _ in 0..6 {
            if one < other {
                break;
            }
            one = self.call_of(server, random, Some(JOHN))?;
        }
        let last = self.call_of(server, random, Some(JOHN))?;
        withdraw(server, &one, 0, None)?;
        server.advance(SECOND * i64::try_from(random.below(9)).expect("a number"));
        let body = json!({
            "party": 0, "answers": {"record": true, "transcribe": true}, "by": "key-press",
            "at": text(server.now()), "days": 60,
            "prompt": {"id": "p", "version": 1, "language": "en"},
        });
        let path = format!("/v1/sessions/{other}/evidence");
        server.post("switchboard", &path, &body)?;
        ask_agreed(server, &other);
        server.advance(MINUTE * i64::try_from(1 + random.below(60)).expect("a number"));
        withdraw(server, &last, 0, None)?;
        let path = format!("/v1/sessions/{other}/parties/0");
        server.post("switchboard", &path, &json!({"taken_for": JOHN}))?;
        if let Some(line) = self.line(&other, 0) {
            line.name = Some(JOHN);
        }
        ask_agreed(server, &other);
        if random.below(2) == 0 {
            let about = json!({"session": one, "party": 0});
            let opened = server.post("website", "/v1/disputes", &about)?;
            let id = opened["dispute"].as_str().expect("a name");
            // Only what was said on a line of the finding stays with each of them.
            let all = [&before, &one, &last, &other];
            let lines = all.map(|call| json!({"session": call, "party": 0}));
            let body = json!({
                "by": "x", "reason": "x", "outcome": "other-person", "calls": all, "lines": lines,
            });
            server.post("staff", &format!("/v1/disputes/{id}/close"), &body)?;
            for call in all {
                if let Some(line) = self.line(call, 0) {
                    line.name = None;
                }
            }
            self.made("a no beside a yes of another line, and the name was wrong");
        } else {
            self.erase(server, JOHN)?;
            self.made("a no beside a yes of another line, and the name is erased");
        }
        ask_about(server, &other);
        ask_agreed(server, &other);
        Ok(Value::Null)
    }

    /// Somebody agrees to a recording for a summary only, and to its text for the whole. That says
    /// nothing about the whole until they agree to the whole recording too.
    fn of_a_summary(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        (self.is_hasty, self.days) = (false, 60);
        let call = self.call_of(server, random, None)?;
        let both = json!({"record": true, "transcribe": true});
        self.say(server, &call, 2, &both, "key-press", false);
        let mut order = [("record", "summary"), ("transcribe", "full")];
        if random.below(2) == 0 {
            order.reverse();
        }
        let path = format!("/v1/sessions/{call}/evidence");
        for (purpose, detail) in order.into_iter().chain([("record", "full")]) {
            server.advance(MINUTE);
            let body = json!({
                "party": 0, "answers": {purpose: true}, "by": "key-press", "scope": "this",
                "at": self.time(server, &call), "days": 60, "detail": detail,
                "prompt": {"id": "p", "version": 1, "language": "en"},
            });
            server.post("switchboard", &path, &body)?;
            ask_about(server, &call);
        }
        self.made("a yes to a recording for a summary, and to its text for the whole");
        Ok(Value::Null)
    }

    /// Somebody agreed to what is made from the recording. A copy is made, and then they agree to less of
    /// the recording itself: the server takes it or refuses it, or it comes by a message. The copy is put
    /// back, and nothing may be allowed again that was not allowed before.
    fn less_of_a_source(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        if !server.is_ready() {
            return Ok(Value::Null);
        }
        (self.is_hasty, self.days) = (false, 60);
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let name = *random.one_of(&[JOHN, JOHN, CLERK]).expect("a name");
        let first = self.call_of(server, random, Some(name))?;
        let is_linked = name == JOHN && random.below(4) > 0;
        if is_linked {
            self.john_confirms(server, &first);
        }
        let to = random.one_of(&[None, None, Some("acme")]).copied().flatten();
        self.others_agree(server, &first, to);
        let made = [
            json!({"transcribe": true}),
            json!({"train": true}),
            json!({"transcribe": true, "train": true}),
        ];
        let made = random.one_of(&made).expect("the purposes").clone();
        let source = json!({"record": true});
        let mut said = vec![(made, to)];
        if random.below(3) > 0 {
            said.push((source.clone(), None));
        }
        let yes = |world: &Self, server: &Server, call: &str, answers: &Value, scope: &str| {
            json!({
                "party": 0, "answers": answers, "by": "key-press", "at": world.time(server, call),
                "days": 60, "scope": scope, "prompt": {"id": "p", "version": 1, "language": "en"},
            })
        };
        let scopes = ["this", "all"];
        let path = format!("/v1/sessions/{first}/evidence");
        for (answers, recipient) in said {
            server.wait_before(&answers);
            let scope = random.one_of(&scopes).expect("a scope");
            let mut body = yes(self, server, &first, &answers, scope);
            if let Some(recipient) = recipient {
                body["recipient"] = recipient.into();
            }
            // For all calls it is refused on a line that is not surely theirs.
            let _ = server.post("switchboard", &path, &body);
        }
        ask_for(server, &first, to);
        let copy = Copy::make(server, self, None);

        server.advance(MINUTE);
        let call = if random.below(2) == 0 {
            first.clone()
        } else {
            let call = self.call_of(server, random, Some(name))?;
            if is_linked {
                self.john_confirms(server, &call);
            }
            call
        };
        let scope = *random.one_of(&scopes).expect("a scope");
        let mut body = yes(self, server, &call, &source, scope);
        if random.below(3) == 0 {
            body["days"] = 1.into();
        } else {
            body["detail"] = "summary".into();
        }
        let path = format!("/v1/sessions/{call}/evidence");
        let (way, done) = match random.below(4) {
            0 if name == JOHN => {
                let items = json!([{"purpose": "record", "scope": scope, "detail": "summary"}]);
                let code = server.confirm(&call, &json!({"party": 0, "items": items}))?;
                self.was_asked(server, TEXT_MESSAGE);
                server.advance(MINUTE);
                let text = format!("{} {code}", server.word());
                ("by a message", reply(server, TEXT_MESSAGE, JOHNS_NUMBER, &text))
            }
            1 => {
                body["prompt"] = Value::Null;
                ("refused", server.post("switchboard", &path, &body))
            }
            _ => ("in a call", server.post("switchboard", &path, &body)),
        };
        let word = done.map_or_else(|error| error.1, |_| "taken".to_owned());
        self.made(&format!("a yes for less to a source, {way}: {word}"));
        server.advance(if random.below(3) == 0 { DAY + MINUTE } else { MINUTE });
        ask_for(server, &first, to);

        // The first ones can be of an earlier version, with its rules.
        let calls = self.calls[..copy.calls].iter().take(12).chain([&first]);
        let calls: BTreeSet<String> = calls.cloned().collect();
        let allowed = |server: &Server| -> BTreeSet<(String, &str)> {
            let all = calls.iter().flat_map(|call| {
                super::PURPOSES[..3].iter().map(move |purpose| (call.clone(), *purpose))
            });
            all.filter(|(call, purpose)| super::is_allowed(server, call, purpose)).collect()
        };
        let is_open = server.is_ready();
        let before = allowed(server);
        self.lose(server, &copy, "");
        self.look_before(server, &copy.place);
        server.restart(|files| files.restore(&copy.place));
        super::open_again(server, random, self, false);
        let more: Vec<_> = allowed(server).difference(&before).cloned().collect();
        assert!(!is_open || more.is_empty(), "after a yes for less: {more:?} {:#?}", self.log);
        ask_for(server, &first, to);
        self.ahead_copies.push(copy);
        Ok(Value::Null)
    }

    /// John calls a program, and shows that it is him.
    fn johns_call(&mut self, server: &Server) -> Result<String, (u16, String)> {
        let parties = json!([
            {"kind": "human", "taken_for": JOHN, "number": JOHNS_NUMBER}, {"kind": "machine"},
        ]);
        let answer = server.post("switchboard", "/v1/sessions", &json!({"parties": parties}))?;
        let call = answer["session"].as_str().expect("a name").to_owned();
        self.lines
            .insert(call.clone(), vec![super::Line { name: Some(JOHN) }, super::Line::default()]);
        self.calls.push(call.clone());
        self.john_confirms(server, &call);
        Ok(call)
    }

    /// John agrees for all calls, and then to less, while the clock is ahead. Staff say that the clock is
    /// right again, and he calls soon after that, and once more when a copy of before it is back. In no
    /// such call his yes to all of it goes on: not for one recipient, and not for what is made from it.
    fn less_while_ahead(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        if !server.is_ready() {
            return Ok(Value::Null);
        }
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let rules = std::fs::read_to_string(server.files.place.join("rules.toml"));
        let is_made = rules.expect("the rules").contains("[purpose.train]\nfrom = 'record'");
        let (less, more, to) = *random
            .one_of(&[
                ("record", "record", Some("acme")),
                ("record", "transcribe", None),
                ("record", "transcribe", Some("acme")),
                ("transcribe", "transcribe", Some("acme")),
                ("record", "train", None),
                ("record", "train", Some("acme")),
            ])
            .expect("what he says");
        let more = if more == "train" && !is_made { "transcribe" } else { more };
        let says = |world: &Self, server: &Server, call: &str, what: &str, to: Option<&str>| {
            let answers = json!({what: true});
            server.wait_before(&answers);
            let mut body = json!({
                "party": 0, "answers": answers, "by": "key-press", "at": world.time(server, call),
                "days": 60, "scope": "all", "prompt": {"id": "p", "version": 1, "language": "en"},
            });
            if let Some(to) = to {
                body["recipient"] = to.into();
            }
            body
        };
        (self.is_hasty, self.is_untimed) = (false, false);
        // He can get three messages in an hour.
        server.advance(HOUR + MINUTE);
        let first = self.johns_call(server)?;
        let body = says(self, server, &first, more, to);
        server.post("switchboard", &format!("/v1/sessions/{first}/evidence"), &body)?;

        let ahead = HOUR * i64::try_from(2 + random.below(20)).expect("a number");
        server.advance(ahead);
        Self::is_confirmed(server);
        let call = self.johns_call(server)?;
        let copy = Copy::make(server, self, None);
        let mut body = says(self, server, &call, less, None);
        body["detail"] = "summary".into();
        let path = format!("/v1/sessions/{call}/evidence");
        let done = server.post("switchboard", &path, &body);
        let word = done.as_ref().map_or_else(|error| error.1.clone(), |_| "taken".to_owned());
        self.made(&format!("a yes for less while the clock is ahead: {word}"));
        server.advance(MINUTE - ahead);
        Self::is_confirmed(server);
        // Whoever was asked by the wrong clock counts as asked now.
        self.asked.values_mut().for_each(|at| *at = server.now().min(*at));
        if done.is_err() {
            return Ok(Value::Null);
        }

        for is_restored in [false, true] {
            if is_restored {
                server.advance(ahead + HOUR);
                self.lose(server, &copy, "");
                self.look_before(server, &copy.place);
                server.restart(|files| files.restore(&copy.place));
                super::open_again(server, random, self, false);
            } else {
                server.advance(MINUTE);
            }
            let Ok(next) = self.johns_call(server) else { break };
            let mut body = json!({"purpose": more, "session": next, "used_by": "x"});
            if let Some(to) = to {
                body["recipient"] = to.into();
            }
            let said = server.post("recorder", "/v1/decisions", &body).unwrap_or_default();
            assert!(
                said["allow"] != true,
                "after a yes for less to {less} by a clock that was ahead, restored: {is_restored}: \
                 {more} to {to:?}, {said} {:#?}",
                self.log
            );
            ask_for(server, &next, to);
        }
        self.ahead_copies.push(copy);
        Ok(Value::Null)
    }

    /// John agrees to the whole for some weeks, and then to less: in the same call or in a later one, for
    /// that call or for all, for the same recipient or for another one. In the later one his name can
    /// come after it, and also after that of somebody else.
    fn for_less(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        (self.is_hasty, self.days) = (false, 60);
        if random.below(3) > 0 && self.on_file.contains(JOHN) {
            // Mostly nothing that he said before is about these calls.
            let _ = self.erase(server, JOHN);
        }
        self.file_as(server, JOHN, JOHNS_NUMBER);
        if random.below(3) == 0 {
            self.stop_all(server, random, JOHN)?;
            self.made("a yes for less, and a no for all calls before it");
        }
        let first = self.call_of(server, random, Some(JOHN))?;
        self.john_confirms(server, &first);
        let is_same = random.below(3) == 0;
        let is_all = !is_same || random.below(2) == 0;
        let to = random.one_of(&[None, None, Some("acme")]).copied().flatten();
        self.others_agree(server, &first, to);
        self.says_for(server, &first, (60, "full"), is_all, to, 0)?;
        ask_for(server, &first, to);

        let name = random.one_of(&[Some(JOHN), Some(JOHN), None, Some(JANE)]).copied().flatten();
        let call = if is_same {
            first.clone()
        } else {
            server.advance(MINUTE);
            self.file_as(server, JANE, JANES_NUMBER);
            let call = self.call_of(server, random, name)?;
            self.others_agree(server, &call, to);
            call
        };
        server.advance(SECOND * random.one_of(&[1, 30, 3600]).expect("a time"));
        let less = *random.one_of(&[(60, "summary"), (1, "full")]).expect("the terms");
        let about = random.one_of(&[to, to, None, Some("other")]).copied().flatten();
        // Sometimes the switchboard says that it was some seconds before.
        let ago = *random.one_of(&[0, 0, 0, 8]).expect("a time");
        let is_wide = if is_same { !is_all } else { random.below(2) == 0 };
        let copy_at = random.below(4);
        let mut copy = (copy_at == 0).then(|| Copy::make(server, self, None));
        self.says_for(server, &call, less, is_wide, about, ago * SECOND)?;
        self.made("a yes for less than another one");
        if !is_same && name != Some(JOHN) {
            if name.is_some() {
                self.was_not_them(server, &call)?;
            }
            server.advance(MINUTE);
            self.name_as(server, &call, 0, JOHN, false)?;
            self.made("a yes for less, and the name after it");
        }
        if !is_same && random.below(3) > 0 {
            self.john_confirms(server, &call);
        }
        for one in [&first, &call] {
            ask_for(server, one, to);
        }
        if random.below(2) == 0 {
            // Nobody can tell whether more is said after that, or it is said before it.
            server.advance(SECOND * random.one_of(&[1, 1, 5, 15]).expect("a time"));
            let ago = SECOND * random.one_of(&[0, 5, 9]).expect("a time");
            self.is_hasty = true;
            // With the same scope in the same call the earlier one is refused.
            let (from, is_all) = match random.below(4) {
                0 => (first.clone(), random.below(2) == 0),
                1 => {
                    let later = self.call_of(server, random, Some(JOHN))?;
                    self.john_confirms(server, &later);
                    self.others_agree(server, &later, to);
                    (later, false)
                }
                _ => (call.clone(), !is_wide),
            };
            let _ = self.says_for(server, &from, (60, "full"), is_all, to, ago);
            self.is_hasty = false;
            self.made("a yes for less, and one for more that may be the earlier one");
            server.advance(MINUTE);
            for one in [&first, &call, &from] {
                ask_for(server, one, to);
            }
        }
        if copy_at == 1 {
            copy = Some(Copy::make(server, self, None));
        }
        self.after_less(server, random, [&first, &call], to, copy)?;
        if random.below(3) == 0 {
            server.advance(MINUTE);
            // After a restore it can be gone.
            let _ = self.says_for(server, &call, (60, "full"), random.below(2) == 0, to, 0);
            ask_for(server, &call, to);
        }
        server.advance(DAY + MINUTE);
        let later = self.call_of(server, random, Some(JOHN))?;
        self.john_confirms(server, &later);
        self.others_agree(server, &later, to);
        for one in [&first, &call, &later] {
            ask_for(server, one, to);
        }
        Ok(Value::Null)
    }

    /// After a yes for less John is erased, or it was somebody else, and a copy from before is put back.
    fn after_less(
        &mut self,
        server: &mut Server,
        random: &mut Random,
        [first, call]: [&String; 2],
        to: Option<&str>,
        copy: Option<Copy>,
    ) -> Outcome {
        let what = random.below(4);
        if what < 2 {
            let of = if random.below(2) == 0 { first } else { call };
            if what == 0 {
                self.erase(server, JOHN)?;
                self.made("a yes for less, and the erasure after it");
                self.file_as(server, JOHN, JOHNS_NUMBER);
            } else if self.was_not_them(server, of).is_ok() {
                self.made("a yes for less, and it was somebody else");
            }
            for one in [first, call] {
                ask_for(server, one, to);
            }
            if random.below(3) > 0 {
                server.advance(MINUTE);
                let _ = self.name_as(server, of, 0, JOHN, false);
                self.john_confirms(server, of);
            }
            for one in [first, call] {
                ask_for(server, one, to);
            }
        }
        if let Some(copy) = copy {
            put_back(server, random, self, &copy);
            // It can be found again later, and is removed in the end.
            self.ahead_copies.push(copy);
            Self::is_confirmed(server);
            self.made("a yes for less, and a restore after it");
            for one in [first, call] {
                ask_for(server, one, to);
            }
            self.file_as(server, JOHN, JOHNS_NUMBER);
            for one in [first, call] {
                let _ = self.name_as(server, one, 0, JOHN, false);
                self.john_confirms(server, one);
                ask_for(server, one, to);
            }
        }
        Ok(Value::Null)
    }

    /// The first line says yes to the recording and its text, for so many days and for so much. The
    /// report of it can come later than it was said.
    fn says_for(
        &self,
        server: &Server,
        call: &str,
        (days, detail): (u64, &str),
        is_all: bool,
        recipient: Option<&str>,
        ago: i64,
    ) -> Outcome {
        let answers = json!({"record": true, "transcribe": true});
        if !self.is_hasty {
            server.wait_before(&answers);
        }
        let at = text(server.now() - u64::try_from(ago).expect("a time"));
        let mut body = json!({
            "party": 0, "answers": answers, "by": "key-press", "days": days, "detail": detail,
            "at": if ago == 0 { self.time(server, call) } else { at },
            "scope": if is_all { "all" } else { "this" },
            "prompt": {"id": "p", "version": 1, "language": "en"},
        });
        if let Some(recipient) = recipient {
            body["recipient"] = recipient.into();
        }
        server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body)
    }

    /// Whoever else is in the call agrees to the same, so that the first line decides.
    fn others_agree(&self, server: &Server, call: &str, recipient: Option<&str>) {
        if self.lines.get(call).is_none_or(|lines| lines.len() < 3) {
            return;
        }
        let path = format!("/v1/sessions/{call}/evidence");
        for recipient in std::iter::once(None).chain(recipient.map(Some)) {
            let mut body = json!({
                "party": 2, "answers": {"record": true, "transcribe": true}, "by": "key-press",
                "at": self.time(server, call), "days": 60,
                "prompt": {"id": "p", "version": 1, "language": "en"},
            });
            if let Some(recipient) = recipient {
                body["recipient"] = recipient.into();
            }
            // The clerk can have said no.
            let _ = server.post("switchboard", &path, &body);
        }
    }

    /// Staff find that the first line of this call was somebody else than it was taken for.
    fn was_not_them(&mut self, server: &Server, call: &str) -> Outcome {
        let about = json!({"session": call, "party": 0, "about": call});
        let opened = server.post("website", "/v1/disputes", &about)?;
        let path = format!("/v1/disputes/{}/close", opened["dispute"].as_str().expect("a name"));
        let body = json!({
            "by": "x", "reason": "x", "outcome": "other-person", "calls": [call],
            "lines": [{"session": call, "party": 0}],
        });
        let closed = server.post("staff", &path, &body)?;
        if let Some(line) = self.line(call, 0) {
            line.name = None;
        }
        Ok(closed)
    }

    /// Staff find that a line of a call was not John's, and then he is erased: with two stories, or in a
    /// copy that lacks the call. The line of the other one stays as it is, unless it got his name again.
    fn not_their_line(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        if !server.is_ready() {
            return Ok(Value::Null);
        }
        self.file_as(server, JOHN, JOHNS_NUMBER);
        let his = self.johns_call(server)?;
        let before = Copy::make(server, self, None);
        server.advance(MINUTE);
        let parties = json!([{"kind": "human", "number": JANES_NUMBER}, {"kind": "machine"}]);
        let answer = server.post("switchboard", "/v1/sessions", &json!({"parties": parties}))?;
        let call = answer["session"].as_str().expect("a name").to_owned();
        self.lines.insert(call.clone(), vec![super::Line::default(), super::Line::default()]);
        self.calls.push(call.clone());
        self.name_as(server, &call, 0, JOHN, false)?;
        self.was_not_them(server, &call)?;
        let is_his = random.below(3) == 0;
        if is_his {
            self.name_as(server, &call, 0, JOHN, false)?;
        }
        ask_about(server, &call);
        let after = Copy::make(server, self, None);
        server.advance(MINUTE);
        let has_two_stories = random.below(2) == 0;
        if has_two_stories {
            self.erase(server, JOHN)?;
            self.lose(server, &after, "stops.log damaged, and put back");
            self.look_before(server, &after.place);
            let tell = |server: &Server| withdraw(server, &his, 0, None);
            let _ = self.tell_closed(server, random, Some(&after), tell);
        } else {
            self.lose(server, &before, "");
            self.look_before(server, &before.place);
            server.restart(|files| files.restore(&before.place));
            super::open_again(server, random, self, false);
            let is_erased = self.erase(server, JOHN).is_ok();
            self.lose(server, &after, "");
            self.look_before(server, &after.place);
            server.restart(|files| files.restore(&after.place));
            super::open_again(server, random, self, false);
            if !is_erased {
                return Ok(Value::Null);
            }
        }
        let sql = format!(
            "SELECT session FROM party WHERE session = '{call}' AND place = 0 AND number IS NOT NULL"
        );
        let has_number = !super::names(server, &sql).is_empty();
        assert_eq!(has_number, !is_his, "the number of {call}: {:#?}", self.log);
        ask_about(server, &call);
        let way = if has_two_stories { "with two stories" } else { "in a copy without the call" };
        let whose = if is_his { "his again" } else { "somebody else's" };
        self.made(&format!("an erasure {way}, and a line that is {whose}"));
        Ok(Value::Null)
    }

    /// A no for all calls is as good after more than a year, also if somebody else in the call agrees.
    fn a_year(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        self.is_hasty = false;
        let name = if random.below(4) == 0 { CLERK } else { JOHN };
        if name == JOHN {
            self.file_as(server, JOHN, JOHNS_NUMBER);
            let call = self.call_of(server, random, Some(JOHN))?;
            withdraw(server, &call, 0, None)?;
        } else {
            let call = self.clerks_call(server, random)?;
            withdraw(server, &call, 0, None)?;
        }
        server.advance(DAY * i64::try_from(390 + random.below(50)).expect("a number"));
        server.restart(|_| ());
        Self::is_confirmed(server);
        self.made("a jump of more than a year after a no for all calls");
        for _ in 0..=random.below(2) {
            let call = self.call_of(server, random, Some(name))?;
            for party in [2, 0] {
                self.join(server, random, &call);
                self.days = 60;
                if party == 2 || random.below(3) == 0 {
                    let yes = json!({"record": true, "transcribe": true});
                    self.say(server, &call, party, &yes, "key-press", false);
                }
                ask_about(server, &call);
            }
            server.advance(HOUR);
        }
        Ok(Value::Null)
    }

    /// Staff say that the clock is right, if the server asks.
    fn is_confirmed(server: &Server) {
        if !server.is_ready() {
            server.confirm_time();
        }
    }

    /// Somebody says no by the right clock, and yes, and no again. Each interval ends with the no that
    /// came after it, and a call with something of the wrong clock has none.
    fn by_the_right_clock(&mut self, server: &Server, call: &str) {
        for is_yes in [false, true, false] {
            if is_yes {
                self.say(server, call, 0, &json!({"record": true}), "key-press", false);
            } else if withdraw(server, call, 0, None).is_err() {
                return;
            }
            server.advance(5 * MINUTE);
            ask_agreed(server, call);
        }
        self.made("yes and no by the right clock, in a call of before");
    }

    /// John is asked for a yes in this call of his or in a new one, and has the code. His answer comes
    /// later.
    fn john_is_asked(
        &mut self,
        server: &Server,
        random: &mut Random,
        call: Option<&String>,
    ) -> Option<(String, String)> {
        let call = if let Some(call) = call {
            call.clone()
        } else {
            let call = self.call_of(server, random, Some(JOHN)).ok()?;
            self.say(server, &call, 2, &json!({"record": true}), "key-press", false);
            call
        };
        let scope = random.one_of(&["this", "all"]);
        let body = json!({"party": 0, "items": [{"purpose": "record", "scope": scope}]});
        let code = server.confirm(&call, &body).ok()?;
        self.was_asked(server, TEXT_MESSAGE);
        Some((call, format!("{} {code}", server.word())))
    }

    /// He says the code that he was asked for by the wrong clock. Often he says no before or after it.
    fn john_has_a_code(&mut self, server: &Server, random: &mut Random, call: &str, text: &str) {
        let (order, noes) = match random.below(4) {
            0 => ("before a no", &[false, true][..]),
            1 => ("without a no", &[false][..]),
            _ => ("after a no", &[true, false][..]),
        };
        for is_no in noes {
            if *is_no {
                let _ = withdraw(
                    server,
                    call,
                    0,
                    *random.one_of(&[None, Some("record")]).expect("one"),
                );
            } else {
                let _ = reply(server, TEXT_MESSAGE, JOHNS_NUMBER, text);
            }
            ask_about(server, call);
            server.advance(MINUTE);
        }
        self.made(&format!("a code that was asked for by a clock that was ahead comes {order}"));
    }

    /// A call in which everybody agrees that has this Call-ID.
    fn with_call_id(&mut self, server: &Server, id: &str) -> Option<String> {
        let parties = json!([{"kind": "human", "number": JANES_NUMBER}, {"kind": "machine"}]);
        let body = json!({"parties": parties, "call_ids": [id], "recorder": self.recorder()});
        let answer = server.post("switchboard", "/v1/sessions", &body).ok()?;
        let call = answer["session"].as_str()?.to_owned();
        self.lines.insert(call.clone(), vec![Line::default(), Line::default()]);
        self.calls.push(call.clone());
        self.say(server, &call, 0, &json!({"record": true}), "key-press", false);
        Some(call)
    }

    /// Calls that begin by the right clock and go on by the wrong one.
    fn before_it_is_ahead(&mut self, server: &Server, random: &mut Random) -> OverBoth {
        let mut call_of = |name| {
            (random.below(2) == 0).then(|| self.call_of(server, random, name).ok()).flatten()
        };
        let (agreed, johns) = (call_of(None), call_of(Some(JOHN)));
        for party in [0, 2] {
            if let Some(call) = &agreed {
                self.say(server, call, party, &json!({"record": true}), "key-press", false);
            }
        }
        if let Some(call) = &johns {
            self.john_confirms(server, call);
            self.say(server, call, 2, &json!({"record": true}), "key-press", false);
        }
        let id = format!("{}@gateway", server.now());
        let twin = (random.below(2) == 0).then(|| self.with_call_id(server, &id)).flatten();
        OverBoth { agreed, johns, twin: twin.map(|call| (call, id)) }
    }

    /// One entry of this call, of any kind.
    fn one_entry(&mut self, server: &Server, random: &mut Random, call: &str) {
        let line = json!({"session": call, "party": 2});
        let of_call = format!("/v1/sessions/{call}");
        let (what, done) = match random.below(9) {
            0 => {
                self.say(server, call, 0, &json!({"record": true}), "key-press", false);
                return self.made("a yes to a call of before, by a clock that is ahead");
            }
            1 => {
                self.join_as(server, call, None, JANES_NUMBER);
                return self.made("somebody joins a call of before, by a clock that is ahead");
            }
            2 => {
                let done = self.name_as(server, call, 0, JANE, false);
                ("a name", done)
            }
            3 => {
                let path = format!("{of_call}/parties/2/left");
                ("somebody leaves", server.post("switchboard", &path, &json!({})))
            }
            4 => ("an end", server.post("switchboard", &format!("{of_call}/end"), &json!({}))),
            5 => {
                let body = json!({"by": "x", "reason": "billing"});
                ("a hold", server.post("staff", &format!("{of_call}/hold"), &body))
            }
            6 => ("a dispute", server.post("website", "/v1/disputes", &line)),
            7 => ("an objection", server.post("website", "/v1/objections", &line)),
            _ => {
                self.say(server, call, 2, &json!({"record": false}), "key-press", false);
                return self.made("a no to a call of before, by a clock that is ahead");
            }
        };
        if done.is_ok() {
            self.made(&format!("{what} in a call of before, by a clock that is ahead"));
        }
    }

    /// The last that happens by the wrong clock. John is asked for a code too.
    fn before_it_is_right(
        &mut self,
        server: &Server,
        random: &mut Random,
        calls: &OverBoth,
    ) -> Option<(String, String)> {
        if let Some(call) = &calls.agreed
            && random.below(4) > 0
        {
            self.one_entry(server, random, call);
        }
        // With a yes of then the call is in doubt, and without one it is not.
        let mut asked_in = None;
        if let Some(call) = &calls.johns {
            if random.below(2) == 0 {
                asked_in = Some(call);
            } else {
                let both = json!({"record": true, "train": true});
                self.say(server, call, 0, &both, "key-press", true);
            }
        }
        if let Some((_, id)) = &calls.twin
            && let Some(other) = self.with_call_id(server, id)
        {
            if random.below(2) == 0 {
                let path = format!("/v1/sessions/{other}/end");
                let _ = server.post("switchboard", &path, &json!({}));
            }
            self.made("a Call-ID of before comes again, by a clock that is ahead");
        }
        let is_asked = asked_in.is_some() || random.below(2) == 0;
        is_asked.then(|| self.john_is_asked(server, random, asked_in)).flatten()
    }

    /// Whoever comes to these calls again, and to one that begins now.
    fn after_it_is_right(
        &mut self,
        server: &Server,
        random: &mut Random,
        calls: OverBoth,
        code: Option<(String, String)>,
    ) {
        if let Some((call, text)) = code {
            self.john_has_a_code(server, random, &call, &text);
        }
        if let Some((call, id)) = calls.twin {
            ask_about(server, &call);
            // Then only the one of the wrong clock still has this Call-ID.
            let _ = server.post("switchboard", &format!("/v1/sessions/{call}/end"), &json!({}));
            if let Some(next) = self.with_call_id(server, &id) {
                server.advance(MINUTE);
                ask_about(server, &next);
                self.made("a Call-ID of a clock that was ahead comes again, by the right one");
            }
        }
        if let Some(call) = calls.agreed {
            ask_about(server, &call);
            self.by_the_right_clock(server, &call);
        }
        let Some(call) = calls.johns else { return };
        ask_about(server, &call);
        let Ok(later) = self.call_of(server, random, Some(JOHN)) else { return };
        self.john_confirms(server, &later);
        self.say(server, &later, 2, &json!({"record": true}), "key-press", false);
        ask_about(server, &later);
        if random.below(2) == 0 {
            // Then the time has come that the clock had.
            server.advance(41 * HOUR);
            ask_about(server, &call);
            ask_about(server, &later);
        }
        self.made("a call after a yes for all calls by a clock that was ahead");
    }

    /// Somebody in this call says yes and no while the clock is ahead, or in any other one.
    fn while_ahead(&mut self, server: &Server, random: &mut Random, call: &str) {
        for _ in 0..random.below(4) {
            server.advance(MINUTE);
            match random.below(6) {
                0 | 1 => _ = withdraw(server, call, 0, None),
                2 => _ = withdraw(server, call, 0, Some("record")),
                3 => {
                    let any = random.one_of(&self.calls).cloned().unwrap_or_default();
                    let _ = withdraw(server, &any, 0, None);
                }
                _ => self.say(server, call, 0, &json!({"record": true}), "key-press", false),
            }
            ask_about(server, call);
        }
    }

    /// The clock is some hours ahead, and the server believes it. People go on, and then somebody sets
    /// it right. What was said until then was said in time, whatever the entries say.
    fn clock_ahead(&mut self, server: &mut Server, random: &mut Random) {
        let ahead = HOUR * i64::try_from(1 + random.below(40)).expect("a number");
        // Nothing else happens in a call that cannot begin.
        if !server.is_ready() || !self.on_file.contains(JOHN) {
            return;
        }
        // One in which everybody agreed by the right clock.
        (self.is_hasty, self.days) = (false, 60);
        let agreed =
            (random.below(2) == 0).then(|| self.call_of(server, random, None).ok()).flatten();
        let mut early = None;
        if let Some(call) = &agreed {
            for party in [0, 2] {
                self.say(server, call, party, &json!({"record": true}), "key-press", false);
            }
            early = (random.below(3) == 0).then(|| Copy::make(server, self, None));
            server.advance(MINUTE);
        }
        let both = self.before_it_is_ahead(server, random);
        server.advance(ahead);
        self.made("a clock that is ahead");
        self.log.push(format!("  the clock is {} hours ahead", ahead / HOUR));
        // The last entry can be some days old already, and then the server asks.
        Self::is_confirmed(server);
        let call = self.call_of(server, random, None).expect("a call");
        for party in [0, 2] {
            self.say(server, &call, party, &json!({"record": true}), "key-press", false);
        }
        self.while_ahead(server, random, &call);
        let mut again = None;
        let mut twice = None;
        if let Some(call) = agreed {
            // The copy has the no as it was said first, or none.
            if withdraw(server, &call, 0, None).is_ok() {
                let copy = early.unwrap_or_else(|| Copy::make(server, self, None));
                server.advance(MINUTE);
                self.no_again(server, random, &call, None, None);
                twice = Some((call, copy));
            }
        } else if random.below(2) == 0 {
            let purpose = [None, Some("record")][usize::from(random.below(2) == 0)];
            // In a call of its own, for each answer of this clock is later than a yes of the right one.
            self.is_hasty = false;
            let own = self.call_of(server, random, None).expect("a call");
            let is_said = random.below(4) > 0 && withdraw(server, &own, 0, purpose).is_ok();
            let copy = Copy::make(server, self, None);
            again = is_said.then(|| (own, copy.clone(), purpose));
            self.ahead_copies.push(copy);
            self.made("a copy while the clock is ahead");
        }
        let code = self.before_it_is_right(server, random, &both);
        server.advance(-ahead);
        if random.below(2) == 0 {
            server.restart(|_| ());
        }
        // While it is behind its last entry, the server says no to everything.
        ask_about(server, &call);
        Self::is_confirmed(server);
        // Whoever was asked by the wrong clock counts as asked now.
        self.asked.values_mut().for_each(|at| *at = server.now().min(*at));
        self.made("the clock was ahead, and is right again");
        ask_about(server, &call);
        server.advance(MINUTE);
        self.say(server, &call, 0, &json!({"record": true}), "key-press", false);
        self.after_it_is_right(server, random, both, code);
        self.ask_all(server);
        if let Some((call, copy)) = twice {
            ask_agreed(server, &call);
            self.lose(server, &copy, "");
            self.look_before(server, &copy.place);
            self.log.push(format!("  the copy of before a second no in {call} is put back"));
            server.restart(|files| files.restore(&copy.place));
            super::open_again(server, random, self, false);
            ask_agreed(server, &call);
            self.ask_all(server);
            self.made("a copy of before a second no of a clock that was ahead is put back");
            self.ahead_copies.push(copy);
        }
        if let Some((call, copy, purpose)) = again {
            self.days = 60;
            for party in [0, 2] {
                self.say(server, &call, party, &json!({"record": true}), "key-press", false);
            }
            ask_about(server, &call);
            // The copy can have the yes too.
            let copy = if random.below(2) == 0 {
                copy
            } else {
                let both = Copy::make(server, self, None);
                self.ahead_copies.push(both.clone());
                both
            };
            self.no_late(server, random, &call, &copy, purpose);
        }
    }

    /// Somebody said no while the clock was ahead, and yes when it was right again. A copy that has the
    /// no is put back, and they say the same no once more before the release. That is their last word.
    fn no_late(
        &mut self,
        server: &mut Server,
        random: &mut Random,
        call: &str,
        copy: &Copy,
        purpose: Option<&str>,
    ) {
        self.lose(server, copy, "stops.log damaged, and put back");
        self.look_before(server, &copy.place);
        self.log.push(format!("  the copy with the no in {call} is put back"));
        server.advance(MINUTE);
        // They can agree a moment before it, and that is reported after the release.
        let at = (random.below(3) > 0).then(|| server.time());
        let is_said = self.no_again(server, random, call, Some(copy), purpose);
        if let Some(at) = at {
            let body = json!({
                "party": 0, "answers": {"record": true}, "by": "key-press", "at": at, "scope": "this",
                "days": 60, "detail": "full", "prompt": {"id": "p", "version": 1, "language": "en"},
            });
            let _ = server.post("switchboard", &format!("/v1/sessions/{call}/evidence"), &body);
            self.made("a yes of before a no that a closed server heard is reported late");
        }
        ask_about(server, call);
        self.ask_all(server);
        if is_said {
            self.made("a no of a clock that was ahead is said again to a closed server");
        }
    }

    /// Somebody says a no once more: in a copy that is put back, to a server that is closed for its
    /// stop log, and else to an open one or a closed one.
    fn no_again(
        &mut self,
        server: &mut Server,
        random: &mut Random,
        call: &str,
        copy: Option<&Copy>,
        purpose: Option<&str>,
    ) -> bool {
        if copy.is_none() && random.below(3) > 0 {
            return withdraw(server, call, 0, purpose).is_ok();
        }
        let tell = |server: &Server| withdraw(server, call, 0, purpose);
        self.tell_closed(server, random, copy, tell).is_ok()
    }

    /// Tells something to a server that is closed for its stop log, with this copy or without one.
    /// Then the whole stop log is there again, and the server is opened.
    fn tell_closed(
        &mut self,
        server: &mut Server,
        random: &mut Random,
        copy: Option<&Copy>,
        tell: impl FnOnce(&Server) -> Outcome,
    ) -> Outcome {
        let acts = server.files.place.join("stop-log").join("stops.log");
        let good = std::fs::read(&acts).expect("the stop log");
        server.restart(|files| {
            if let Some(copy) = copy {
                files.restore(&copy.place);
                files
                    .tell_witness(&json!({"whole": "before the damage is only what the copy has"}));
            }
            damage_at(&acts, acts_of(&files.place));
        });
        server.advance(3 * SECOND);
        let done = tell(server);
        std::fs::write(&acts, good).expect("written");
        super::open_again(server, random, self, true);
        done
    }

    /// A copy lacks somebody who says no to all of it after that. It is put back, and while the server is
    /// closed it hears that they are on a line of an old call, and sometimes that it is somebody else.
    fn name_to_closed(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        if !server.is_ready() {
            return Ok(Value::Null);
        }
        (self.is_hasty, self.days) = (false, 60);
        for name in [JOHN, JANE] {
            if self.on_file.contains(name) && random.below(4) > 0 {
                let _ = self.erase(server, name);
            }
        }
        let call = self.call_of(server, random, None)?;
        for party in [0, 2] {
            self.say(server, &call, party, &json!({"record": true}), "key-press", false);
        }
        let copy = Copy::make(server, self, None);
        for (name, number) in [(JOHN, JOHNS_NUMBER), (JANE, JANES_NUMBER)] {
            self.file_as(server, name, number);
            if random.below(3) > 0 {
                let theirs = self.call_of(server, random, Some(name))?;
                withdraw(server, &theirs, 0, None)?;
            }
        }
        if random.below(5) == 0 {
            let _ = self.erase(server, JOHN);
        }
        server.advance(MINUTE);
        let first = *random.one_of(&[JOHN, JOHN, JANE]).expect("a name");
        let second = random.one_of(&[None, None, Some(JOHN), Some(JANE), Some(CLERK)]);
        let second = second.copied().flatten();
        let path = format!("/v1/sessions/{call}/parties");
        let joins = random.below(4) == 0;
        let tell = |server: &Server| {
            let body = json!({"kind": "human", "taken_for": first});
            let line = format!("{path}/0");
            let done = if joins {
                server.post("switchboard", &path, &body)
            } else {
                server.post("switchboard", &line, &json!({"taken_for": first}))
            };
            if let Some(second) = second {
                let _ = server.post("switchboard", &line, &json!({"taken_for": second}));
            }
            done
        };
        let done = self.tell_closed(server, random, Some(&copy), tell);
        if joins && let Some(lines) = self.lines.get_mut(&call) {
            lines.push(Line::default());
        }
        let word = done.map_or_else(|error| error.1, |_| "taken".to_owned());
        let more =
            second.map_or("", |second| if second == first { ", twice" } else { ", and another" });
        self.made(&format!("a name to a closed server: {word}{more}"));
        ask_about(server, &call);
        if random.below(2) == 0 {
            self.file_as(server, first, if first == JOHN { JOHNS_NUMBER } else { JANES_NUMBER });
            if let Ok(theirs) = self.call_of(server, random, Some(first)) {
                let _ = withdraw(server, &theirs, 0, None);
            }
            ask_about(server, &call);
        }
        Ok(Value::Null)
    }

    /// John confirms that this line of a call is his, if his contact can be asked.
    pub(super) fn john_confirms(&mut self, server: &Server, call: &str) {
        let Ok(code) = server.confirm(call, &json!({"party": 0, "link": true})) else { return };
        self.was_asked(server, TEXT_MESSAGE);
        let _ = reply(server, TEXT_MESSAGE, JOHNS_NUMBER, &format!("{} {code}", server.word()));
    }

    /// Before a copy: John agrees in a call, for its line alone.
    pub(super) fn past_before(&mut self, server: &Server, random: &mut Random) -> Option<String> {
        if !self.on_file.contains(JOHN) {
            return None;
        }
        (self.is_hasty, self.days) = (false, 60);
        let call = self.call_of(server, random, Some(JOHN)).ok()?;
        for party in [0, 2] {
            self.say(server, &call, party, &json!({"record": true}), "key-press", false);
        }
        server.advance(MINUTE);
        if random.below(3) == 0 {
            withdraw(server, &call, 0, None).ok()?;
            self.made("the past of somebody erased: a no that the copy has");
        }
        Some(call)
    }

    /// After it: he says no, mostly for all calls, sometimes yes again and no once more. Then his name
    /// goes, and each interval has to end where it ended before.
    pub(super) fn past_after(
        &mut self,
        server: &Server,
        random: &mut Random,
        call: &str,
    ) -> Outcome {
        for turn in 0..=random.below(3) {
            server.advance(MINUTE * i64::try_from(1 + random.below(30)).expect("a number"));
            let own = if random.below(2) == 0 {
                call.to_owned()
            } else {
                self.call_of(server, random, Some(JOHN))?
            };
            if random.below(3) > 0 {
                self.john_confirms(server, &own);
            }
            if turn > 0 && random.below(3) > 0 {
                let is_all = random.below(3) > 0;
                self.say(server, &own, 0, &json!({"record": true}), "key-press", is_all);
                ask_agreed(server, call);
                server.advance(MINUTE * i64::try_from(1 + random.below(30)).expect("a number"));
            }
            withdraw(server, &own, 0, None)?;
            ask_agreed(server, call);
        }
        self.made("the past of somebody erased: noes that the copy lacks");
        server.advance(MINUTE);
        if random.below(3) > 0 {
            self.erase(server, JOHN)?;
            self.made("the past of somebody erased: erased");
            if random.below(2) == 0 {
                self.file_as(server, JOHN, JOHNS_NUMBER);
            }
        } else {
            let of_line = json!({"session": call, "party": 0});
            let answer = server.post("switchboard", "/v1/disputes", &of_line)?;
            let id = answer["dispute"].as_str().expect("a name").to_owned();
            let body = json!({
                "by": "x", "reason": "x", "outcome": "other-person", "calls": [call],
            });
            server.post("staff", &format!("/v1/disputes/{id}/close"), &body)?;
            if let Some(line) = self.line(call, 0) {
                line.name = None;
            }
            self.made("the past of somebody erased: it was somebody else");
        }
        ask_about(server, call);
        Ok(Value::Null)
    }

    /// Puts somebody on file with these numbers and no other ones.
    fn put(&mut self, server: &Server, name: &'static str, numbers: &[&str]) -> Outcome {
        let contact = |number: &&str| json!({"kind": "personal-mobile", "value": number});
        let contacts: Vec<_> = numbers.iter().map(contact).collect();
        let path = format!("/v1/people/{name}");
        let answer = server.send("customers", "PUT", &path, &json!({"contacts": contacts}))?;
        self.on_file.insert(name);
        Ok(answer)
    }

    /// John's number is Jane's now, or the other way round.
    fn number_moves(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let is_johns = random.below(2) == 0;
        let (from, to, number) =
            if is_johns { (JOHN, JANE, JOHNS_NUMBER) } else { (JANE, JOHN, JANES_NUMBER) };
        let new: &[&str] = if random.below(2) == 0 { &[OTHER_NUMBER] } else { &[] };
        self.put(server, from, new)?;
        if random.below(3) == 0 {
            // For a while it is nobody's.
            server.advance(HOUR);
            let word = if random.below(2) == 0 { "STOP" } else { "NO" };
            reply(server, TEXT_MESSAGE, number, word)?;
        }
        self.put(server, to, &[number])?;
        self.made("a number moves to somebody else");
        if random.below(2) == 0 {
            let word = if random.below(2) == 0 { "STOP" } else { "NO" };
            reply(server, TEXT_MESSAGE, number, word)?;
            self.find_disputes(server);
            self.made(&format!("{word} from a number that moved"));
        }
        self.ask_all(server);
        Ok(Value::Null)
    }

    /// John had Jane's number, so long ago that the database has it no more. He is erased, a copy of
    /// before that is put back, and somebody answers from this number before the release.
    fn old_number(&mut self, server: &mut Server, random: &mut Random) -> Outcome {
        self.put(server, JANE, &[])?;
        self.put(server, JOHN, &[JANES_NUMBER])?;
        self.put(server, JOHN, &[JOHNS_NUMBER])?;
        self.put(server, JANE, &[JANES_NUMBER])?;
        server.advance(DAY * i64::try_from(12 + random.below(20)).expect("a number"));
        server.restart(|_| ());
        Self::is_confirmed(server);
        self.made("a number that somebody had long ago");
        let copy = Copy::make(server, self, None);
        self.ahead_copies.push(copy.clone());
        self.erase(server, JOHN)?;
        self.lose(server, &copy, "stops.log damaged, and put back");
        self.look_before(server, &copy.place);
        let word = if random.below(2) == 0 { "STOP" } else { "NO" };
        let done = self.tell_closed(server, random, Some(&copy), |server| {
            reply(server, TEXT_MESSAGE, JANES_NUMBER, word)
        });
        self.find_disputes(server);
        self.ask_all(server);
        self.made(&format!("to a closed server: {word} from a number that somebody erased had"));
        done
    }

    /// Two people have the same number, and one of them wants no more messages, or was not asked.
    fn number_of_two(&mut self, server: &Server, random: &mut Random) -> Outcome {
        self.put(server, JOHN, &[JOHNS_NUMBER])?;
        self.put(server, JANE, &[JANES_NUMBER, JOHNS_NUMBER])?;
        self.made("two people have one number");
        let word = if random.below(2) == 0 { "STOP" } else { "NO" };
        reply(server, TEXT_MESSAGE, JOHNS_NUMBER, word)?;
        self.find_disputes(server);
        self.ask_all(server);
        if random.below(2) == 0 {
            // Later it is only one of them, and that one is asked.
            self.put(server, JOHN, &[])?;
            self.asks_later(server, random, JANE)?;
        }
        Ok(Value::Null)
    }

    /// Somebody wants no more messages, from a server that is open.
    fn stop_messages(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let (name, number) =
            if random.below(2) == 0 { (JOHN, JOHNS_NUMBER) } else { (JANE, JANES_NUMBER) };
        self.file_as(server, name, number);
        reply(server, TEXT_MESSAGE, number, "STOP")?;
        self.made("STOP to an open server");
        if random.below(2) == 0 {
            // Whoever this is, they are in no file.
            reply(server, TEXT_MESSAGE, "+12025550177", "STOP")?;
        }
        self.asks_later(server, random, name)?;
        if random.below(2) == 0 {
            // The operator takes the number out, and somebody gives it to them again.
            self.put(server, name, &[])?;
            self.put(server, name, &[number])?;
        }
        Ok(Value::Null)
    }

    fn message_later(&mut self, server: &Server, random: &mut Random) -> Outcome {
        let name = if random.below(2) == 0 { JOHN } else { JANE };
        self.asks_later(server, random, name)
    }

    /// When all contacts are old enough, this person is asked in a new call. If they said STOP before,
    /// no message may go out, whatever happened in between.
    pub(super) fn asks_later(
        &mut self,
        server: &Server,
        random: &mut Random,
        name: &'static str,
    ) -> Outcome {
        server.advance(8 * DAY);
        if !server.is_ready() {
            server.confirm_time();
        }
        let call = self.call_of(server, random, Some(name))?;
        let before = server.count_messages();
        for channel in [TEXT_MESSAGE, NEW_CALL] {
            let mut body = json!({"party": 0, "link": true});
            if channel == NEW_CALL {
                body["channel"] = NEW_CALL.into();
            }
            if server.confirm(&call, &body).is_ok() && server.last_message().contact == JOHNS_NUMBER
            {
                self.asked.insert(channel, server.now());
            }
        }
        let went = if server.count_messages() > before { "goes out" } else { "is refused" };
        self.made(&format!("a message some days later {went}"));
        Ok(Value::Null)
    }

    /// A member of staff agrees with a login. A no on any line with their name can end that later.
    fn clerk_agrees(&mut self, server: &Server, random: &mut Random) -> Outcome {
        (self.is_hasty, self.days) = (false, 60);
        let call = self.clerks_call(server, random)?;
        self.made("staff agree with a login");
        self.log.push(format!("  the clerk is in {call}"));
        Ok(Value::Null)
    }

    /// A call in which the clerk and everybody else agreed.
    pub(super) fn clerks_call(
        &mut self,
        server: &Server,
        random: &mut Random,
    ) -> Result<String, (u16, String)> {
        let parties = json!([
            {"kind": "human", "taken_for": CLERK, "staff_login": true}, {"kind": "machine"},
        ]);
        let answer = server.post("switchboard", "/v1/sessions", &json!({"parties": parties}))?;
        let call = answer["session"].as_str().expect("a name").to_owned();
        self.lines
            .insert(call.clone(), vec![super::Line { name: Some(CLERK) }, super::Line::default()]);
        self.calls.push(call.clone());
        let is_all = random.below(2) == 0;
        let yes = json!({"record": true, "transcribe": true, "train": true});
        self.say(server, &call, 0, &yes, "key-press", is_all);
        ask_about(server, &call);
        Ok(call)
    }

    /// Any line that has this name, or any name.
    fn a_line(
        &self,
        random: &mut Random,
        known: &BTreeSet<String>,
        is_one: impl Fn(&Line) -> bool,
    ) -> Option<(String, usize, Option<&'static str>)> {
        let mut found = Vec::new();
        // In the order in which they began: their names are different in each run.
        let calls = self.calls.iter().filter(|call| known.contains(*call));
        for (call, lines) in calls.filter_map(|call| Some((call, self.lines.get(call)?))) {
            // The second one is a program.
            let lines =
                lines.iter().enumerate().filter(|(place, line)| *place != 1 && is_one(line));
            found.extend(lines.map(|(place, line)| (call.clone(), place, line.name)));
        }
        random.one_of(&found).cloned()
    }

    /// After a copy: something that a server which was put back can tell another story about.
    pub(super) fn one_story(&mut self, server: &mut Server, random: &mut Random) {
        let calls = self.calls[self.calls.len().saturating_sub(6)..].to_vec();
        for _ in 0..=random.below(3) {
            let Some(call) = random.one_of(&calls).cloned() else { return };
            match random.below(6) {
                0 => self.join(server, random, &call),
                // Nobody says who it is.
                1 => self.join_as(server, &call, None, JANES_NUMBER),
                2 => _ = self.name_line(server, random, &call, 0),
                3 => {
                    let name = if random.below(2) == 0 { JOHN } else { JANE };
                    if self.on_file.contains(name) {
                        let _ = self.erase(server, name);
                        if random.below(2) == 0 {
                            let number = if name == JOHN { JOHNS_NUMBER } else { JANES_NUMBER };
                            self.file_as(server, name, number);
                        }
                    }
                }
                4 => _ = withdraw(server, &call, 0, None),
                _ => self.say(server, &call, 0, &json!({"record": true}), "key-press", false),
            }
        }
        self.made("one story, after a copy");
    }

    /// To a closed server: something about the lines and the people that the stop log has something
    /// about since this request.
    pub(super) fn other_story(&mut self, server: &Server, random: &mut Random, since: usize) {
        let (mut calls, mut people) = (Vec::new(), Vec::new());
        for (sent, said) in server.heard().into_iter().skip(since) {
            let path: Vec<&str> = sent.path.split('/').collect();
            match path[..] {
                ["", "v1", "sessions", call, "parties", ..] if said["status"] == 200 => {
                    calls.push(call.to_owned());
                }
                ["", "v1", "people", name] if sent.method == "DELETE" && said["status"] == 200 => {
                    people.extend([JOHN, JANE].into_iter().filter(|one| *one == name));
                }
                _ => {}
            }
        }
        // It knows only the ones that the copy has.
        let known = names(server, "SELECT id FROM session WHERE NOT removed");
        let known = known.into_iter().collect();
        for name in people.into_iter().rev().take(2) {
            if let Some((call, place, _)) =
                self.a_line(random, &known, |line| line.name == Some(name))
            {
                let _ = withdraw(server, &call, place, None);
                self.made("the other story, of somebody erased");
            }
            let number = if name == JOHN { JOHNS_NUMBER } else { JANES_NUMBER };
            if random.below(2) == 0 {
                let word = if random.below(2) == 0 { "STOP" } else { "NO" };
                let _ = reply(server, TEXT_MESSAGE, number, word);
                self.find_disputes(server);
            }
        }
        for call in calls.into_iter().rev().take(6) {
            match random.below(4) {
                one @ (0 | 1) => {
                    if one == 0 {
                        self.join(server, random, &call);
                    } else {
                        self.join_as(server, &call, None, JANES_NUMBER);
                    }
                    self.made("the other story, of a line");
                }
                2 => _ = self.name_line(server, random, &call, 0),
                _ => _ = withdraw(server, &call, 0, None),
            }
        }
    }

    /// Staff want to keep a call that the copy has and that was gone already. Its deletion is done again
    /// at the release, and the hold keeps it.
    fn hold_what_went(&mut self, server: &Server, random: &mut Random, known: &BTreeSet<String>) {
        let deleted = self.gone(server);
        let Some(before) = &mut self.before else { return };
        let went = before.calls.iter().zip(&before.seen);
        let went = went.filter(|(call, then)| !then.is_there && known.contains(*call));
        let mut went: Vec<_> = went.map(|(call, _)| call.clone()).collect();
        // One that somebody had deleted comes first: what went by its age alone is not deleted again.
        if went.iter().any(|call| deleted.contains(call)) {
            went.retain(|call| deleted.contains(call));
        }
        let Some(call) = random.one_of(&went) else { return };
        let body = hold(random, "dispute");
        if server.post("staff", &format!("/v1/sessions/{call}/hold"), &body).is_ok() {
            before.on_hold.insert(call.clone());
            let reason = body["reason"].as_str().expect("a word");
            self.made(&format!("to a closed server: a hold of a call that went, for {reason}"));
        }
    }

    /// What else a closed server is told: also what it has to refuse.
    pub(super) fn ask_closed_more(&mut self, server: &Server, random: &mut Random, call: &str) {
        let refused = |done: &Outcome| {
            matches!(done, Err((503, code)) if code == "not-ready") || matches!(done, Err((404, _)))
        };
        let what = random.below(12);
        self.log.push(format!("  and more to the closed server: {what}"));
        // The copy can lack the last calls, and an old one is gone.
        let known = names(server, "SELECT id FROM session WHERE NOT removed");
        let known: BTreeSet<String> = known.into_iter().collect();
        match what {
            0 | 1 => {
                let Some((call, place, name)) =
                    self.a_line(random, &known, |line| line.name.is_some())
                else {
                    return;
                };
                let name = name.expect("it has one");
                if self.name_as(server, &call, place, name, false).is_ok() {
                    self.made("to a closed server: the name that the line has");
                }
            }
            2 | 9 => {
                let can_be = |line: &Line| line.name.is_none_or(|name| name == CLERK);
                let Some((call, place, _)) = self.a_line(random, &known, can_be) else { return };
                let line = format!("/v1/sessions/{call}/parties/{place}");
                let body = json!({"taken_for": CLERK, "staff_login": true});
                if server.post("switchboard", &line, &body).is_ok() {
                    self.made("to a closed server: a staff login");
                    if let Some(line) = self.line(&call, place) {
                        line.name = Some(CLERK);
                    }
                }
                let _ = withdraw(server, &call, place, None);
            }
            3 | 4 => {
                let is_staff = |line: &Line| line.name == Some(CLERK);
                let Some((call, place, _)) = self.a_line(random, &known, is_staff) else { return };
                if withdraw(server, &call, place, None).is_ok() {
                    self.made("to a closed server: a no for all of a member of staff");
                }
            }
            5 => {
                let body = json!({
                    "party": 0, "answers": {"record": false, "transcribe": true},
                    "by": "key-press", "at": self.time(server, call), "scope": "all",
                    "prompt": {"id": "p", "version": 1, "language": "en"},
                });
                let path = format!("/v1/sessions/{call}/evidence");
                let done = server.post("switchboard", &path, &body);
                assert!(done.is_err(), "a closed server files no yes: {:#?}", self.log);
                if done != Err((404, "unknown-session".to_owned())) {
                    self.made("to a closed server: an answer with a no and a yes");
                }
            }
            6 => {
                let path = format!("/v1/sessions/{call}/hold/end");
                for body in [json!({"by": "x"}), json!({"by": "x", "reason": "two-stories"})] {
                    let done = server.post("staff", &path, &body);
                    assert!(refused(&done), "{done:?} {:#?}", self.log);
                }
                self.made("to a closed server: the end of a hold");
            }
            7 => {
                let path = format!("/v1/sessions/{call}/parties/0");
                let done = server.post("switchboard", &path, &json!({"kind": "human"}));
                assert!(done.is_err(), "{done:?} {:#?}", self.log);
                self.made("to a closed server: the kind of a line");
            }
            10 | 11 => self.hold_what_went(server, random, &known),
            _ => {
                let word = if random.below(3) > 0 { "STOP" } else { "NO" };
                let done = reply(server, TEXT_MESSAGE, JANES_NUMBER, word);
                assert!(done.is_ok(), "{done:?} {:#?}", self.log);
                self.find_disputes(server);
                self.made(&format!("to a closed server: {word} from Jane's number"));
            }
        }
    }

    /// Whoever the server does not have on file any more is not on file, and was asked nothing.
    fn go_by_the_server(&mut self, server: &Server) {
        let on_file = names(server, "SELECT id FROM person");
        self.on_file.retain(|person| *person == CLERK || on_file.iter().any(|one| one == person));
        if !self.on_file.contains(JOHN) {
            self.asked.clear();
        }
    }

    /// The persons of the copy that is put back, as far as somebody looked at it before.
    pub(super) fn people_in_copy(&self) -> BTreeSet<String> {
        self.before.as_ref().map(|before| before.people.clone()).unwrap_or_default()
    }

    /// Whoever a copy has is on file after it was put back, unless they were erased, or a release with
    /// two stories took them off file.
    pub(super) fn look_who_is_there(&mut self, server: &Server, in_copy: &BTreeSet<String>) {
        let was_there = self.on_file.clone();
        self.go_by_the_server(server);
        let is_lost = |person: &&&str| in_copy.contains(**person);
        let lost: Vec<_> = was_there.difference(&self.on_file).filter(is_lost).copied().collect();
        if lost.is_empty() || self.lost.contains_key("two stories") {
            return;
        }
        let heard = server.heard();
        for person in lost {
            let path = format!("/v1/people/{person}");
            let is_erased = heard.iter().any(|(sent, answer)| {
                sent.method == "DELETE" && sent.path == path && answer["status"] == 200
            });
            assert!(is_erased, "on file, and gone after a restore: {person} {:#?}", self.log);
        }
    }

    /// A release took somebody off file, and nobody has put them there again. The calls go on.
    pub(super) fn before_they_are_back(&mut self, server: &mut Server, random: &mut Random) {
        let was_there = self.on_file.clone();
        self.go_by_the_server(server);
        let away: Vec<_> = was_there.difference(&self.on_file).copied().collect();
        self.log.push(format!("  off file, and not back yet: {away:?}"));
        for _ in 0..2 + random.below(6) {
            let Some(name) = random.one_of(&away).copied() else { break };
            let number = if name == JOHN { JOHNS_NUMBER } else { JANES_NUMBER };
            match random.below(13) {
                0 | 1 => {
                    let Ok(call) = self.call_of(server, random, Some(name)) else { continue };
                    for party in [0, 2] {
                        let yes = json!({"record": true});
                        self.say(server, &call, party, &yes, "key-press", false);
                    }
                    ask_about(server, &call);
                }
                2 | 8 => {
                    let known = names(server, "SELECT id FROM session WHERE NOT removed");
                    let known = known.into_iter().collect();
                    let Some((call, place, _)) =
                        self.a_line(random, &known, |line| line.name.is_none())
                    else {
                        continue;
                    };
                    let _ = self.name_as(server, &call, place, name, false);
                    ask_about(server, &call);
                }
                3 | 11 | 12 => {
                    let is_young = random.below(3) > 0;
                    let call = if is_young {
                        self.call_of(server, random, None).ok()
                    } else {
                        random.one_of(&self.calls).cloned()
                    };
                    let Some(call) = call else { continue };
                    self.join_as(server, &call, Some(name), number);
                    // Whoever joined agrees too, and so does each other line.
                    let count = self.lines.get(&call).map_or(0, Vec::len);
                    for party in (0..count).filter(|party| is_young && *party != 1) {
                        self.say(
                            server,
                            &call,
                            party,
                            &json!({"record": true}),
                            "key-press",
                            false,
                        );
                    }
                    ask_about(server, &call);
                }
                4 | 5 => _ = reply(server, TEXT_MESSAGE, number, "STOP"),
                6 | 9 => {
                    let _ = reply(server, TEXT_MESSAGE, number, "NO");
                    self.find_disputes(server);
                }
                _ => {
                    self.step(server, random);
                    self.ask_all(server);
                }
            }
        }
        self.on_file.extend(was_there);
    }

    /// Everybody is on file again. A line whose name was refused gets it now, or not, and then says no
    /// for all calls. In another one the person has agreed before that.
    pub(super) fn name_again(&mut self, server: &Server, random: &mut Random) {
        for (call, place, name) in std::mem::take(&mut self.refused) {
            if random.below(3) == 0 || !self.on_file.contains(name) {
                continue;
            }
            let is_named =
                random.below(3) > 0 && self.name_as(server, &call, place, name, false).is_ok();
            if let Ok(other) = self.call_of(server, random, Some(name)) {
                self.say(server, &other, 0, &json!({"record": true}), "key-press", false);
                ask_about(server, &other);
            }
            let is_said = withdraw(server, &call, place, None).is_ok();
            self.made(&format!("a refused name: given again {is_named}, a no {is_said}"));
            self.ask_all(server);
        }
    }

    /// Looks at the server before a copy is put back.
    pub(super) fn look_before(&mut self, server: &mut Server, copy: &Path) {
        let calls = self.calls.clone();
        let (seen, john, mut held) = look(server, &calls);
        let free = free_in(server, copy);
        held.retain(|call| !free.contains(call));
        // Of a call that went before the copy was made there is nothing to hold.
        let in_copy = names_in(copy, "SELECT id FROM session WHERE NOT removed");
        let people = names_in(copy, "SELECT id FROM person");
        let on_hold = BTreeSet::new();
        self.before = Some(Before { calls, seen, john, held, in_copy, people, on_hold });
    }

    /// Looks at it again as soon as it is open, before anybody is put on file again: what was deleted
    /// or erased is not there again, what was on hold still is, and nobody offers what somebody
    /// objected to.
    pub(super) fn look_after(&mut self, server: &mut Server) {
        let Some(before) = self.before.take() else { return };
        let (seen, john, held) = look(server, &before.calls);
        *self.lost.entry("new: compared after a copy was put back".to_owned()).or_default() += 1;
        let gone = self.gone(server);
        // Of what was deleted only a hold brings a call back.
        let sql = "SELECT id FROM session WHERE coalesce(hold, stories) IS NOT NULL";
        let kept: BTreeSet<String> = names(server, sql).into_iter().collect();
        let old = over_thirty_days(server);
        // The stop log has a deletion for a year longer than the calls. An older copy has the call
        // again, and it goes by its age unless somebody says to the closed server that it was not them.
        let past = older_than(server, RECORD_DAYS + 365);
        for ((call, then), now) in before.calls.iter().zip(&before.seen).zip(&seen) {
            let what = format!("{call}\n{then:?}\n{now:?}\n{:#?}", self.log);
            assert!(
                !before.on_hold.contains(call) || (now.is_there && held.contains(call)),
                "put on hold at the closed server, and gone: {what}"
            );
            if gone.contains(call) && now.is_there {
                assert!(now.allowed.is_empty(), "deleted, and allowed: {what}");
                if kept.contains(call) {
                    self.made("deleted, and there again as long as something keeps it");
                } else if has_only_a_dispute(server, call) {
                    self.made("deleted, and only a dispute about it is there");
                } else {
                    let is_old = past.contains(call) && has_dispute(server, call, false);
                    // Whoever put it on hold since then kept its data. After the end of that hold an open
                    // dispute still does, and the server knows that it is to be deleted.
                    let sql = "SELECT id FROM session WHERE deleted";
                    let is_kept = is_old
                        || (names(server, sql).contains(call)
                            && was_held_since(server, call)
                            && has_dispute(server, call, true));
                    assert!(is_kept, "deleted, and there again: {what}");
                    self.made(if is_old {
                        "deleted more than a year ago, and a dispute keeps it"
                    } else {
                        "deleted, held since, and a dispute keeps it"
                    });
                }
            }
            if !then.is_there || !before.in_copy.contains(call) {
                continue;
            }
            // Without any the server did not know the call any more.
            let mut offered = now.bases.difference(&then.bases);
            assert!(
                then.bases.is_empty() || offered.all(|one| one == "fraud" && old.contains(call)),
                "offered again: {what}"
            );
            assert!(
                !before.held.contains(call) || (now.is_there && held.contains(call)),
                "on hold no more: {what}"
            );
        }
        assert!(before.john > 0 || john == 0, "erased, and there again: {:#?}", self.log);
        // Whoever was erased, and is nowhere in the database, is in no act that can be opened. The
        // copy can lack somebody who was put on file again after the erasure.
        let mut away = vec![JOHN, JANE];
        away.retain(|person| !self.on_file.contains(person));
        for person in away {
            let database = server.files.place.join("data").join("consent.sqlite");
            let database = rusqlite::Connection::open(database).expect("the database");
            let known = database.query_row(ABOUT_PERSON, [person], |row| row.get::<_, u64>(0));
            if known.expect("a number") == 0 {
                let acts = acts_of_erased(server, person);
                assert_eq!(acts, [0, 0], "acts that name {person}: {:#?}", self.log);
                self.made("the acts were opened after a release, for somebody erased");
            }
        }
        if !before.on_hold.is_empty() {
            self.end_holds(server, &before.on_hold);
        }
    }

    /// The staff need these calls no more. What was deleted goes then, unless something else keeps it.
    fn end_holds(&mut self, server: &mut Server, on_hold: &BTreeSet<String>) {
        for call in on_hold {
            let path = format!("/v1/sessions/{call}/hold/end");
            server.post("staff", &path, &json!({"by": "x"})).expect("the end of the hold");
        }
        make_checkpoint(server);
        // One whose end this database does not have can still go on for a day.
        let sql = format!(
            "SELECT id FROM session WHERE deleted AND NOT removed AND stories IS NULL
                AND (ended IS NOT NULL OR began < {})",
            server.now().saturating_sub(u64::try_from(DAY).expect("a number"))
        );
        for call in names(server, &sql).iter().filter(|call| on_hold.contains(*call)) {
            let is_kept = has_dispute(server, call, true);
            assert!(is_kept, "nothing keeps {call}, and it is there: {:#?}", self.log);
        }
        let gone: BTreeSet<_> =
            names(server, "SELECT id FROM session WHERE removed").into_iter().collect();
        if gone.intersection(on_hold).next().is_some() {
            self.made("the hold of a call that went has ended, and it went again");
        }
    }

    /// The disk with the stop log breaks after a restore, and nobody has another one. So what was said
    /// since the copy is lost, and sometimes the copy has acts that nobody can read. Staff give them up
    /// and say that this is a backup. No yes of before counts then.
    pub(super) fn lose_the_log(
        &mut self,
        server: &mut Server,
        random: &mut Random,
        copies: &[Copy],
    ) {
        let copy = random.one_of(copies).cloned().expect("a copy");
        // In half of them there is a newer copy too, in which John is erased.
        let has_newer = random.below(2) == 0 && self.on_file.contains(JOHN);
        let newer =
            (has_newer && self.erase(server, JOHN).is_ok()).then(|| Copy::make(server, self, None));
        self.log.push("the stop log is lost for good".to_owned());
        let is_unread = random.below(3) > 0;
        let mut unread = 0;
        server.restart(|files| {
            files.restore(&copy.place);
            files.tell_witness(&json!({"gone": &copy.place}));
            let known = acts_of(&files.place);
            let acts = files.place.join("stop-log").join("stops.log");
            if is_unread {
                let database = files.place.join("data").join("consent.sqlite");
                let database = rusqlite::Connection::open(database).expect("the database");
                let sql = "SELECT number FROM stop WHERE act IS NOT NULL ORDER BY number";
                let mut statement = database.prepare(sql).expect("a query");
                let there = statement.query_map([], |row| row.get(0)).expect("an answer");
                let there: Vec<usize> = there.collect::<Result<_, _>>().expect("the numbers");
                if let Some(number) = random.one_of(&there) {
                    let sql = "UPDATE stop SET act = zeroblob(length(act)) WHERE number = ?1";
                    unread = database.execute(sql, [number]).expect("changed");
                    // The same act in the file is damaged too.
                    return damage_at(&acts, number - 1);
                }
            }
            damage_at(&acts, known);
        });
        if let Some(call) = random.one_of(&self.calls).cloned() {
            self.ask_closed(server, random, &call);
        }
        let mut body =
            json!({"by": "A. Clerk", "reason": "the disk broke", "database": "restored"});
        let mut has_given_up = false;
        let mut done = server.open(&body);
        if done.as_ref().is_err_and(|(_, code)| code == "unread-acts") {
            let (_, answer) = server.post_text("staff", "/v1/release", &body.to_string());
            let text = answer["detail"].as_str().expect("a text");
            let numbers = text.split(|one: char| !one.is_ascii_digit());
            let numbers: Vec<u64> = numbers.filter_map(|one| one.parse().ok()).collect();
            body["give_up"] = numbers.into();
            has_given_up = true;
            done = server.open(&body);
        }
        let (_, stories) = done.unwrap_or_else(|why| panic!("{why:?} {:#?}", self.log));
        let is_ready = server.is_ready();
        assert!(is_ready, "one release opens it: {} {:#?}", self.why_closed(server), self.log);
        if has_given_up {
            self.made("a lost stop log, and acts that nobody can read are given up");
        } else {
            assert_eq!(unread, 0, "nobody said that an act is unread: {:#?}", self.log);
            self.made("a lost stop log");
        }
        let again = self.delete_again(server);
        file_again(server, random, self, &json!({"again": true, "stories": stories}));
        self.ask_all(server);
        for _ in 0..random.below(12) {
            self.step(server, random);
            self.ask_all(server);
        }
        // What the new log has is enough for the same copy.
        server.restart(|files| files.restore(&copy.place));
        super::open_again(server, random, self, false);
        let there = names(server, "SELECT id FROM session WHERE NOT removed");
        let back = there.iter().find(|call| again.contains(*call));
        assert_eq!(back, None, "deleted again, and there again: {:#?}", self.log);
        self.ask_all(server);
        if let Some(newer) = newer {
            // The new log has something about him, and nothing says that he was erased.
            self.file_as(server, JOHN, JOHNS_NUMBER);
            self.log.push("the newer copy is put back".to_owned());
            server.restart(|files| files.restore(&newer.place));
            super::open_again(server, random, self, false);
            self.ask_all(server);
            self.made("a copy that is newer than the stop log");
            self.ahead_copies.push(newer);
        }
    }

    /// What a closed server says to whoever asks for a yes.
    fn why_closed(&self, server: &Server) -> String {
        let call = self.calls.last().expect("a call");
        let body = json!({"purpose": "record", "session": call, "used_by": "x"});
        let (_, answer) = server.post_text("recorder", "/v1/decisions", &body.to_string());
        let reasons = answer["reasons"].as_array().into_iter().flatten();
        let mut closed = reasons.filter(|one| one["code"] == "not-ready");
        let why = closed.next().and_then(|one| one["detail"].as_str());
        why.or_else(|| answer["detail"].as_str()).unwrap_or("it does not say").to_owned()
    }

    /// Whether a call that went by its age may be there again with an older copy: an open dispute keeps
    /// it that was opened before the call was too old. It went earlier than that only while the clock
    /// was ahead. Nothing is allowed in it.
    pub(super) fn is_kept_by_dispute(&mut self, server: &Server, call: &str, now: &Seen) -> bool {
        let was_ahead = self.lost.contains_key("new: a clock that is ahead");
        let is_kept = was_ahead
            && now.allowed.is_empty()
            && !self.gone(server).contains(call)
            && has_dispute(server, call, false);
        if is_kept {
            self.made("a call that went by its age is there again, and a dispute keeps it");
        }
        is_kept
    }

    /// Asks for the deletion of a call with each reference that it got, until one is known here.
    fn delete_with_any(server: &Server, call: &str, references: &[String]) -> Option<Value> {
        let sql =
            format!("SELECT date(began / 1000, 'unixepoch') FROM session WHERE id = '{call}'");
        // One that is too old can go in the meantime.
        let day = names(server, &sql).pop()?;
        references.iter().find_map(|reference| {
            let body = json!({"reference": reference, "call_date": day, "delete": true});
            let mut done = server.post("website", "/v1/withdrawals", &body);
            if matches!(done, Err((429, _))) {
                server.advance(MINUTE);
                done = server.post("website", "/v1/withdrawals", &body);
            }
            assert!(matches!(done, Ok(_) | Err((404, _))), "not deleted again: {call} {done:?}");
            done.ok()
        })
    }

    /// The new stop log does not know what was deleted since the copy. So each of these deletions is
    /// asked for again, as the release says. These calls are gone then. A reference that is not in the
    /// copy either deletes nothing.
    fn delete_again(&mut self, server: &Server) -> BTreeSet<String> {
        let there = names(server, "SELECT id FROM session WHERE NOT removed AND NOT deleted");
        let on_hold = "SELECT id FROM session WHERE coalesce(hold, stories) IS NOT NULL";
        let on_hold = names(server, on_hold);
        let not_over = names(server, "SELECT id FROM session WHERE ended IS NULL");
        let mut references = std::collections::BTreeMap::<String, Vec<String>>::new();
        for (sent, said) in server.heard() {
            if let Some(reference) = said["answer"]["reference"].as_str() {
                let call = sent.path.split('/').nth(3).unwrap_or_default();
                references.entry(call.to_owned()).or_default().push(reference.to_owned());
            }
        }
        let mut gone = self.gone(server);
        // The copy has the deletion of these, which waits for the end of a hold or a dispute. That it was
        // done since is lost with the log.
        let waits = names(server, "SELECT id FROM session WHERE NOT removed AND deleted");
        for call in waits.iter().filter(|call| gone.contains(*call)) {
            if on_hold.contains(call) || has_dispute(server, call, true) {
                self.let_go.insert(call.clone(), server.heard().len());
            }
        }
        gone.retain(|call| there.contains(call));
        gone.retain(|call| {
            let theirs = references.get(call).map_or(&[][..], Vec::as_slice);
            let own =
                Self::delete_with_any(server, call, theirs).map(|done| done["own_data"].clone());
            let is_right = match own.as_ref().map(|own| own["state"].as_str().unwrap_or_default()) {
                Some("removed") => return true,
                Some("held") => on_hold.contains(call) || has_dispute(server, call, true),
                Some("later") => {
                    not_over.contains(call)
                        && own.as_ref().is_some_and(|own| own["why"] == "not-over")
                }
                Some(_) => false,
                None => {
                    self.made("a lost deletion, and its reference is lost too");
                    true
                }
            };
            assert!(is_right, "not deleted again: {call} {own:?} {:#?}", self.log);
            self.let_go.insert(call.clone(), server.heard().len());
            false
        });
        if !gone.is_empty() {
            self.made("a lost deletion is done again");
        }
        gone
    }

    /// The calls of which somebody was told that the data is gone. One that had to be let go counts
    /// again from its next deletion.
    fn gone(&self, server: &Server) -> BTreeSet<String> {
        let (mut gone, mut references) = (BTreeSet::new(), std::collections::BTreeMap::new());
        for (at, (sent, said)) in server.heard().into_iter().enumerate() {
            let answer = &said["answer"];
            if let Some(reference) = answer["reference"].as_str() {
                let call = sent.path.split('/').nth(3).unwrap_or_default();
                references.insert(reference.to_owned(), call.to_owned());
            }
            if answer["own_data"]["state"] == "removed" {
                let body: Value = serde_json::from_str(&sent.body).unwrap_or_default();
                let call = body["reference"].as_str().and_then(|one| references.get(one).cloned());
                gone.extend(
                    call.filter(|call| self.let_go.get(call).is_none_or(|since| at >= *since)),
                );
            }
        }
        gone
    }
}
