// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! "May I?"

use consent::{Basis, Code, Decision, No, Question, Recipient, Yes, may_i};
use rusqlite::{OptionalExtension as _, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::changes::Marks;
use super::{Outcome, Service, conversation, name, purpose, recipient};
use crate::Error;
use crate::basis::{CALL_DATA, covered, with_places};
use crate::clock::to_text;
use crate::crypto::random_name;
use crate::error::Refusal;
use crate::model::{DetailWord, Unit, word};
use crate::rules_file::{RECORD, RulesFile, TRANSCRIBE};
use crate::store::{Change, Filed, Session, Store, is_yes};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Ask {
    purpose: String,
    session: String,
    recipient: Option<String>,
    detail: Option<DetailWord>,
    /// The program that will use the yes.
    used_by: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Renew {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Intervals {
    purpose: String,
    recipient: Option<String>,
    detail: Option<DetailWord>,
}

/// What is asked about a conversation.
struct About<'a> {
    purpose: &'a str,
    recipient: Option<&'a str>,
    detail: DetailWord,
}

/// The answer of the library to a question at the time `now`. With `then` the
/// conversation is as it was then, and times are counted in milliseconds.
fn judge<'a>(
    rules: &RulesFile,
    session: &Session,
    records: impl Iterator<Item = &'a Filed>,
    about: &About<'_>,
    now: u64,
    then: bool,
) -> Result<Decision, Refusal> {
    let unit = if then { Unit::Milliseconds } else { Unit::Seconds };
    let purpose = purpose(about.purpose)?;
    let recipient = about.recipient.map(Recipient::new);
    let conversation = conversation(session, then.then_some(now), unit);
    let mut question = Question::new(&purpose, &conversation);
    question.recipient = recipient.as_ref();
    question.detail = about.detail.into();
    // A recording takes what comes. Every other use is one of what is there already.
    question.is_from_now_on = about.purpose == RECORD;
    question.old_until = session.old_until;
    // In whole seconds a call that began just before the one of a yes for all calls would begin with it.
    let since = |one: &Filed| {
        one.since.map(|since| if since > session.began { since + 1000 } else { since })
    };
    let records = records
        .map(|one| {
            let (body, number) = (&one.body, one.seq);
            let mut record =
                body.record(number, &one.about, since(one), one.replaces, one.disputed, unit)?;
            (record.line, record.only_limits) = (one.line, one.has_ended);
            record.limits_until = one.limits_until;
            Ok(record)
        })
        .collect::<Result<Vec<_>, Error>>()?;
    Ok(may_i(&rules.rules, &question, &records, unit.from(now)))
}

pub(super) fn position(store: &Store) -> Value {
    json!({"epoch": store.head.epoch, "seq": store.head.seq})
}

/// A no that is not about consent.
fn plain_no(store: &Store, rules: &RulesFile, code: &str, detail: &str) -> Value {
    json!({
        "allow": false,
        "reasons": [{"code": code, "detail": detail}],
        "rules": rules.rules.version(),
        "position": position(store),
    })
}

fn no(store: &Store, no: &No) -> Value {
    let reasons = no.reasons.iter().map(|reason| {
        let mut value = json!({"code": reason.code.as_str()});
        if let Some(party) = reason.party {
            value["party"] = party.into();
        }
        if let Code::LevelTooLow { has, needs } = reason.code {
            value["has"] = has.number().into();
            value["needs"] = needs.number().into();
        }
        value
    });
    json!({
        "allow": false,
        "reasons": reasons.collect::<Vec<_>>(),
        "rules": no.rules,
        "position": position(store),
    })
}

fn yes(
    store: &Store,
    yes: &Yes,
    (decision, purpose): (&str, &str),
    records: &[Filed],
    is_by_old_rule: bool,
) -> Value {
    // A no can have the number of a yes.
    let filed = |basis: &Basis| {
        records.iter().find(|one| one.seq == basis.record && is_yes(one.body.answer))
    };
    let basis = yes.basis.iter().map(|basis| {
        json!({
            "party": basis.party,
            "record": filed(basis).map(|one| &one.body.handle),
            "level": basis.level.number(),
            "method": basis.method,
        })
    });
    let mut answer = json!({
        "allow": true,
        "decision": decision,
        "agreed_since": to_text(yes.agreed_since.unix() * 1000),
        "max_age_s": yes.max_age_s,
        "basis": basis.collect::<Vec<_>>(),
        "rules": yes.rules,
        "position": position(store),
    });
    // What it is made from, and so ends with.
    if !yes.sources.is_empty() {
        let sources = yes.sources.iter().map(|basis| {
            let record = filed(basis);
            json!({
                "party": basis.party,
                "record": record.map(|one| &one.body.handle),
                "purpose": record.map(|one| &one.body.purpose),
            })
        });
        answer["sources"] = sources.collect();
    }
    if is_by_old_rule {
        answer["old_rule"] = true.into();
    }
    if purpose == CALL_DATA {
        let parties: Vec<_> = yes.basis.iter().map(|basis| basis.party).collect();
        covered(&mut answer, &parties);
    }
    answer
}

/// Whether somebody agreed to a transcript, or to what is made from it, in a call of before the update
/// to format 5 and not to the recording. In a newer call that is no yes.
fn is_by_old_rule(
    store: &Store,
    rules: &RulesFile,
    session: &str,
    purpose: &str,
    (given, records): (&Yes, &[Filed]),
) -> Result<bool, Refusal> {
    if !rules.with_sources(purpose).contains(&TRANSCRIBE) {
        return Ok(false);
    }
    let old_until = store.session(session)?.old_until;
    let is_sound = |one: &Basis| {
        records.iter().any(|filed| filed.seq == one.record && filed.body.purpose == RECORD)
    };
    let has_source =
        |basis: &Basis| given.sources.iter().any(|one| one.party == basis.party && is_sound(one));
    Ok(given.basis.iter().any(|basis| basis.record <= old_until && !has_source(basis)))
}

/// Says beside an answer that the conversation is on hold, if it is, and nothing else of the hold:
/// why is about a person, and nobody needs it to remove nothing. Beside an answer for call data it
/// says who is in the conversation, if that is still known.
fn placed(store: &Store, session: &str, purpose: &str, mut answer: Value) -> Outcome {
    if answer["reasons"][0]["code"] != "not-ready" && store.is_held(session)? {
        answer["held"] = true.into();
    }
    if purpose == CALL_DATA {
        match store.session(session) {
            Ok(session) if !session.removed => with_places(&mut answer, &session),
            Ok(_) | Err(Refusal { status: 404, .. }) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(answer)
}

/// What is left of intervals outside of `others`. One without an end goes on until `now`.
fn without(
    intervals: Vec<(u64, Option<u64>)>,
    others: &[(u64, u64)],
    now: u64,
) -> Vec<(u64, Option<u64>)> {
    others.iter().fold(intervals, |left, &(from, until)| {
        let cut = |(start, end): (u64, Option<u64>)| {
            let first = if from > now { end } else { Some(end.map_or(from, |end| end.min(from))) };
            let before = (start < from).then_some((start, first));
            let after = (until < end.unwrap_or(now)).then(|| (start.max(until), end));
            [before, after].into_iter().flatten()
        };
        left.into_iter().flat_map(cut).collect()
    })
}

/// The numbers of the records that a yes rests on, each once.
fn rests_on(yes: &Yes) -> Vec<u64> {
    let mut records: Vec<_> =
        yes.basis.iter().chain(&yes.sources).map(|basis| basis.record).collect();
    records.sort_unstable();
    records.dedup();
    records
}

impl Change<'_> {
    /// Stores which records a decision rests on. Returns whether one is new.
    fn rests_on(&self, decision: &str, yes: &Yes) -> Result<bool, Refusal> {
        let mut is_new = false;
        for record in rests_on(yes) {
            let sql = "INSERT OR IGNORE INTO basis (decision, record) VALUES (?1, ?2)";
            is_new |= self.db.prepare_cached(sql)?.execute(params![decision, record])? == 1;
        }
        Ok(is_new)
    }
}

/// The handles of the records that a yes rests on.
fn handles<'a>(yes: &Yes, records: &'a [Filed]) -> Vec<&'a str> {
    let numbers = rests_on(yes);
    let rests = |one: &&Filed| numbers.contains(&one.seq) && is_yes(one.body.answer);
    records.iter().filter(rests).map(|one| one.body.handle.as_str()).collect()
}

impl Service {
    /// The answer, before anything of it is stored.
    fn decide(
        &self,
        store: &Store,
        rules: &RulesFile,
        session: &str,
        about: &About<'_>,
    ) -> Result<Result<(Yes, Vec<Filed>), Value>, Refusal> {
        let now = self.clock.now();
        if let Err(why) = store.ready(now) {
            return Ok(Err(plain_no(store, rules, "not-ready", &why)));
        }
        let session = store.current(session, now, self.settings().rules.keep)?;
        // What may be kept all the same. It is beside a no, so nobody can take it for a yes.
        let with_basis = |mut no: Value, has_objection: bool| {
            if about.purpose == CALL_DATA {
                let offers = rules.offers(now, has_objection);
                if !offers.is_empty() {
                    no["other_basis"] = offers.into();
                }
            }
            no
        };
        if session.deleted {
            let text = "somebody of this conversation asked for its deletion";
            // Whoever wants it gone also objects.
            return Ok(Err(with_basis(plain_no(store, rules, "deleted", text), true)));
        }
        let records =
            store.records_with_ended(&session, Some(&rules.with_sources(about.purpose)))?;
        Ok(match judge(rules, &session, records.iter(), about, now, false)? {
            Decision::Yes(yes) => Ok((yes, records)),
            Decision::No(reasons) => {
                let has_objection = store.has_objection(&session.id)?;
                Err(with_basis(no(store, &reasons), has_objection))
            }
        })
    }

    pub(crate) fn ask(&self, caller: &str, ask: &Ask) -> Outcome {
        recipient(ask.recipient.as_deref())?;
        name("used_by", &ask.used_by, 128)?;
        let detail = ask.detail.unwrap_or(DetailWord::Full);
        let about = About { purpose: &ask.purpose, recipient: ask.recipient.as_deref(), detail };
        let mut store = self.store();
        let settings = self.settings();
        let rules = &settings.rules;
        let decided = self.decide(&store, rules, &ask.session, &about)?;
        let (given, records) = match decided {
            Ok(yes) => yes,
            Err(no) => return placed(&store, &ask.session, &ask.purpose, no),
        };
        // On the disk before anybody hears of it, so that nothing that relied on a
        // record is missing in the list.
        let id = random_name("dec_")?;
        store.change(self.clock.now(), |change| {
            let sql =
                "INSERT INTO decision (id, time, session, purpose, recipient, detail, used_by)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
            let used_by = format!("{caller}: {}", ask.used_by);
            let (recipient, detail) = (&ask.recipient, word(&detail));
            change.db.prepare_cached(sql)?.execute(params![
                id,
                change.now,
                ask.session,
                ask.purpose,
                recipient,
                detail,
                used_by
            ])?;
            change.rests_on(&id, &given)?;
            let text = json!({
                "decision": id, "purpose": ask.purpose, "recipient": ask.recipient,
                "records": handles(&given, &records), "rules": given.rules,
            });
            change.event("decision", &text)?;
            Ok(())
        })?;
        let is_old = is_by_old_rule(&store, rules, &ask.session, &ask.purpose, (&given, &records))?;
        let answer = yes(&store, &given, (&id, &ask.purpose), &records, is_old);
        placed(&store, &ask.session, &ask.purpose, answer)
    }

    /// The same question again, for a long act. A yes that rests on nothing new is not
    /// stored a second time.
    pub(crate) fn renew(&self, id: &str, _: &Renew) -> Outcome {
        let mut store = self.store();
        let settings = self.settings();
        let rules = &settings.rules;
        let sql = "SELECT session, purpose, recipient, detail, ended FROM decision WHERE id = ?1";
        let found = store.db().prepare_cached(sql)?.query_row([id], |row| {
            let ended: Option<u64> = row.get(4)?;
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, ended.is_some()))
        });
        let found: Option<(String, String, Option<String>, String, bool)> = found.optional()?;
        let Some((session, purpose, recipient, detail, ended)) = found else {
            return Err(Refusal::new(404, "unknown-decision", "there is no such decision"));
        };
        if ended {
            let text = "this decision has ended: ask anew";
            let no = plain_no(&store, rules, "ended", text);
            return placed(&store, &session, &purpose, no);
        }
        let detail = crate::model::from_word(&detail)?;
        let about = About { purpose: &purpose, recipient: recipient.as_deref(), detail };
        match self.decide(&store, rules, &session, &about)? {
            Ok((given, records)) => {
                let wanted = rests_on(&given);
                let sql = "SELECT count(*) FROM basis WHERE decision = ?1
                    AND record IN (SELECT value FROM json_each(?2))";
                let values = params![id, json!(wanted).to_string()];
                let known: u64 =
                    store.db().prepare_cached(sql)?.query_row(values, |row| row.get(0))?;
                if known != wanted.len() as u64 {
                    store.change(self.clock.now(), |change| {
                        change.rests_on(id, &given)?;
                        let records = handles(&given, &records);
                        change.event("decision", &json!({"decision": id, "records": records}))
                    })?;
                }
                let is_old = is_by_old_rule(&store, rules, &session, &purpose, (&given, &records))?;
                let answer = yes(&store, &given, (id, &purpose), &records, is_old);
                placed(&store, &session, &purpose, answer)
            }
            Err(no) => {
                if store.ready(self.clock.now()).is_ok() {
                    self.end(&mut store, id)?;
                }
                placed(&store, &session, &purpose, no)
            }
        }
    }

    fn end(&self, store: &mut Store, id: &str) -> Result<(), Refusal> {
        store.change(self.clock.now(), |change| {
            let sql = "UPDATE decision SET ended = ?2 WHERE id = ?1 AND ended IS NULL";
            change.db.execute(sql, params![id, change.now])?;
            Ok(())
        })
    }

    /// The program says that it uses the yes no more.
    pub(crate) fn end_decision(&self, id: &str) -> Outcome {
        self.end(&mut self.store(), id)?;
        Ok(json!({}))
    }

    /// When the consent that the rule needs was there. Only what lies in these intervals may be
    /// kept of a recording.
    pub(crate) fn agreed(&self, id: &str, asked: &Intervals) -> Outcome {
        recipient(asked.recipient.as_deref())?;
        let about = About {
            purpose: &asked.purpose,
            recipient: asked.recipient.as_deref(),
            detail: asked.detail.unwrap_or(DetailWord::Full),
        };
        let mut store = self.store();
        let settings = self.settings();
        let now = self.clock.now();
        let answer = |store: &Store, state: &str, intervals: &[Value]| {
            let mut answer = json!({
                "session": id, "purpose": asked.purpose, "now": to_text(now), "state": state,
                "intervals": intervals, "position": position(store),
            });
            if let Some(name) = &self.name {
                answer["server"] = name.as_str().into();
            }
            answer
        };
        if store.ready(now).is_err() {
            return Ok(answer(&store, "not-ready", &[]));
        }
        let mut marks = Marks::read(&store, id)?.unwrap_or_default();
        // A recorder removes what nobody agreed to, but nothing of a conversation on hold.
        marks.is_held = store.is_held(id)?;
        let answer = |store: &Store, state: &str, intervals: &[Value]| {
            let mut answer = answer(store, state, intervals);
            marks.tell(&mut answer);
            answer
        };
        let session = match store.current(id, now, settings.rules.keep) {
            // All that is left of it is that its recording has to go.
            Err(error) if error.code == "unknown-session" && marks.is_deleted => {
                return Ok(answer(&store, "deleted", &[]));
            }
            session => session?,
        };
        if session.deleted {
            return Ok(answer(&store, "deleted", &[]));
        }
        let sources = settings.rules.with_sources(&asked.purpose);
        let mut records = store.records_with_ended(&session, Some(&sources))?;
        if records.iter().any(|one| !is_yes(one.body.answer) && one.heard.is_wrong(now)) {
            store.settle_for(now, &session, Some(&sources))?;
            records = store.records_with_ended(&session, Some(&sources))?;
        }
        let is_disputed = session.parties.iter().any(|party| party.disputed)
            || records.iter().any(|one| one.disputed);
        if is_disputed {
            return Ok(answer(&store, "disputed", &[]));
        }
        // Every moment at which the answer can change.
        let mut times = vec![session.began];
        times.extend(session.parties.iter().map(|party| party.joined));
        times.extend(session.parties.iter().filter_map(|party| party.left));
        times.extend(session.parties.iter().filter_map(|party| party.left_said));
        for one in &records {
            times.extend([one.takes_from(), one.counts_from()]);
            times.extend(one.body.until);
        }
        times.retain(|time| (session.began..=now).contains(time));
        times.sort_unstable();
        times.dedup();
        // From when somebody left until the report of it, it has to be a yes with them and without.
        let earlier = session.parties.iter().any(|party| party.left_said.is_some()).then(|| {
            let mut earlier = session.clone();
            for party in &mut earlier.parties {
                party.left = party.left_said.or(party.left);
            }
            earlier
        });
        let mut intervals: Vec<(u64, Option<u64>)> = Vec::new();
        for time in times {
            // While the clocks differ on whether a yes was said already, it has to be a yes with it
            // and without: it can be for less than the one whose place it takes.
            let is_between = |one: &Filed| one.takes_from() <= time && time < one.counts_from();
            let all = |from: fn(&Filed) -> u64| records.iter().filter(move |one| from(one) <= time);
            let more = records.iter().any(is_between).then(|| {
                let mut with: Vec<_> = all(Filed::takes_from).cloned().collect();
                for one in &mut with {
                    one.body.time = one.body.time.min(time);
                }
                with
            });
            let mut is_agreed = true;
            for session in std::iter::once(&session).chain(&earlier) {
                let counted = all(Filed::counts_from);
                let answer = judge(&settings.rules, session, counted, &about, time, true)?;
                is_agreed &= answer.is_yes();
                if let Some(with) = &more {
                    let answer = judge(&settings.rules, session, with.iter(), &about, time, true)?;
                    is_agreed &= answer.is_yes();
                }
            }
            match intervals.last_mut() {
                Some((_, last @ None)) if !is_agreed => *last = Some(time),
                Some((_, None)) => {}
                _ if is_agreed => intervals.push((time, None)),
                _ => {}
            }
        }
        // A recorder knows a call by its Call-ID alone, so while another conversation had the same
        // one it can have taken both.
        let intervals: Vec<_> = without(intervals, &store.shared_times(&session, now)?, now)
            .into_iter()
            .map(|(from, until)| json!({"from": to_text(from), "until": until.map(to_text)}))
            .collect();
        Ok(answer(&store, "ok", &intervals))
    }
}

#[cfg(test)]
mod tests {
    use super::without;

    #[test]
    fn what_others_had_is_cut_out_of_each_interval() {
        let now = 100;
        for (intervals, others, left) in [
            (vec![(10, None)], vec![], vec![(10, None)]),
            // One that goes on, one that began before it, and one that fills it.
            (vec![(10, None)], vec![(50, 200)], vec![(10, Some(50))]),
            (vec![(10, None)], vec![(5, 50)], vec![(50, None)]),
            (vec![(10, None)], vec![(10, 100)], vec![]),
            // In the middle, twice, and at the ends.
            (
                vec![(10, None)],
                vec![(20, 30), (40, 50)],
                vec![(10, Some(20)), (30, Some(40)), (50, None)],
            ),
            (vec![(10, Some(60))], vec![(20, 30)], vec![(10, Some(20)), (30, Some(60))]),
            (vec![(10, Some(60))], vec![(60, 90), (0, 10)], vec![(10, Some(60))]),
            (vec![(10, Some(60))], vec![(0, 200)], vec![]),
            // The clock was set back, and the other one is still to come.
            (vec![(10, None)], vec![(150, 200)], vec![(10, None)]),
            (vec![(10, Some(20)), (30, None)], vec![(15, 40)], vec![(10, Some(15)), (40, None)]),
        ] {
            assert_eq!(without(intervals.clone(), &others, now), left, "{intervals:?} {others:?}");
        }
    }
}
