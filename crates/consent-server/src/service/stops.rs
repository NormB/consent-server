// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Withdrawals, disputes, and who relied on a record.

use consent::Purpose;
use rusqlite::{Connection, OptionalExtension as _, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::noes::{Said, line_last, person_of, reached};
use super::{Outcome, Service, add_unread, lock, name, purpose, recipient};
use crate::Error;
use crate::clock::{day, day_from_text, to_text};
use crate::crypto::{base64url, random_name};
use crate::error::Refusal;
use crate::members::{Members, read_by_members};
use crate::model::{About, Act, AnswerWord, Found, HoldWord, word as word_of};
use crate::store::{
    Change, DatabaseWord, HOLDS, LOST_CALL, LOST_SINCE, Order, Party, Session, Store, Stories,
    Taken, handles_of, noes_of_line, person_code,
};

/// How many wrong references one client of a caller can send in a minute, and all of
/// them together. The second one keeps guessing slow, and a page with many visitors has to
/// name them, so that one of them cannot use up the first for all.
const WRONG_PER_CLIENT: u32 = 10;
const WRONG_PER_CALLER: u32 = 30;
/// After so many withdrawals of single things, each for one recipient or for a purpose that the
/// rules do not name, the next one is one of everything. Each later question reads all of them.
const MAX_NARROW: usize = 64;
/// The most entries of the journal in one answer, and the most holds.
pub(super) const MAX_ENTRIES: usize = 1000;
/// What a deletion says to somebody who agreed for all calls.
pub(super) const FOR_ALL_CALLS: &str = "a yes for all calls still counts. A withdrawal by session and party in \
                             another call of this person ends it";

#[derive(Debug)]
pub(crate) struct Withdraw {
    /// Somebody on a line.
    session: Option<String>,
    party: Option<usize>,
    /// Or somebody with a reference and the day of the call.
    reference: Option<String>,
    call_date: Option<String>,
    /// Whoever sent the reference to the caller, such as a hash of an address.
    client: Option<String>,
    /// Only this use. Without it all of them.
    purpose: Option<String>,
    recipient: Option<String>,
    /// The recordings of the conversation and its data here are to be deleted too. Only with a
    /// reference.
    delete: bool,
    /// What is wrong with the request. The stop in it is filed all the same.
    wrong: Option<Refusal>,
}

read_by_members!(Withdraw);

impl Withdraw {
    fn read(mut from: Members) -> Self {
        let read = |from: &mut Members, name: &'static str| from.one::<String>(name);
        // Without a good one it is each use, and each recipient.
        let mut purpose_ = read(&mut from, "purpose");
        if let Some(Err(why)) = purpose_.as_deref().map(purpose) {
            (purpose_, _) = (None, from.wrong.get_or_insert(why));
        }
        let mut to = read(&mut from, "recipient");
        if let Err(why) = recipient(to.as_deref()) {
            (to, _) = (None, from.wrong.get_or_insert(why));
        }
        Self {
            session: from.one("session"),
            party: from.one("party"),
            reference: from.one("reference"),
            call_date: from.one("call_date"),
            client: read_client(&mut from),
            purpose: purpose_,
            recipient: to,
            delete: from.one("delete").unwrap_or_default(),
            wrong: from.end(),
        }
    }
}

/// Whoever sent a reference to the caller. If it cannot be read, that is nobody who has a name.
pub(super) fn read_client(from: &mut Members) -> Option<String> {
    let client = from.one::<String>("client").filter(|client| !client.is_empty())?;
    match name("client", &client, 64) {
        Ok(()) => Some(client),
        Err(why) => {
            from.wrong.get_or_insert(why);
            None
        }
    }
}

#[derive(Debug)]
pub(crate) struct Dispute {
    session: Option<String>,
    party: Option<usize>,
    /// The call that it is about. Without it: everything in the name of this person.
    about: Option<String>,
    /// What is wrong with the request. The dispute is opened all the same.
    wrong: Option<Refusal>,
}

read_by_members!(Dispute);

impl Dispute {
    fn read(mut from: Members) -> Self {
        Self {
            session: from.one("session"),
            party: from.one("party"),
            about: from.one("about"),
            wrong: from.end(),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Close {
    by: String,
    reason: String,
    outcome: Found,
    /// The calls in which it was somebody else. Without it the call of the dispute.
    #[serde(default)]
    calls: Vec<String>,
    /// The lines on which it was somebody else, for a call with more than one that has this name.
    #[serde(default)]
    lines: Vec<OneLine>,
}

#[derive(Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
struct OneLine {
    session: String,
    party: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Release {
    by: String,
    reason: String,
    /// The numbers of the stops that no copy can read.
    #[serde(default)]
    give_up: Vec<u64>,
    /// Which database this is, if the stop log cannot tell.
    database: Option<DatabaseWord>,
    /// The numbers that the refusal `two-stories` said.
    two_stories: Option<Stories>,
}

/// Somebody on a line, or somebody with a reference and the day of the call.
pub(super) struct Whom<'a> {
    pub(super) session: Option<&'a str>,
    pub(super) party: Option<usize>,
    pub(super) reference: Option<&'a str>,
    pub(super) call_date: Option<&'a str>,
    /// Whoever sent the reference to the caller.
    pub(super) client: Option<&'a str>,
}

/// One yes, for whoever has to chase what came of it.
fn decision(row: &Row<'_>) -> rusqlite::Result<Value> {
    let time = |time: Option<u64>| time.map(to_text);
    Ok(json!({
        "decision": row.get::<_, String>(0)?,
        "time": time(Some(row.get(1)?)),
        "session": row.get::<_, String>(2)?,
        "purpose": row.get::<_, String>(3)?,
        "recipient": row.get::<_, Option<String>>(4)?,
        "used_by": row.get::<_, String>(5)?,
        "ended": time(row.get(6)?),
        "doubtful": row.get::<_, bool>(7)?,
    }))
}

/// Whether a dispute is also about a yes for all calls that was given in one that is deleted.
fn has_lost_call(db: &Connection, dispute: &str) -> Result<bool, Refusal> {
    let sql = format!("SELECT EXISTS ({LOST_CALL})");
    Ok(db.query_row(&sql, [dispute], |row| row.get(0))?)
}

/// Whether somebody was taken for this person in a call, or agreed there in their name.
fn is_call_of(db: &Connection, call: &str, person: Option<&str>) -> Result<bool, Refusal> {
    let sql = "SELECT EXISTS (SELECT 1 FROM party WHERE session = ?1 AND person = ?2)
        OR EXISTS (SELECT 1 FROM record WHERE person = ?2 AND (session = ?1 OR origin = ?1))";
    Ok(db.query_row(sql, params![call, person], |row| row.get(0))?)
}

/// The lines of these calls that lose the name of a person. `alone` is the one line that a dispute
/// is about. If a call has more than one with the name, one can be of the person and another one
/// of somebody else, and only the staff can say which: `named`.
fn lines_with(
    calls: &[Session],
    person: &str,
    alone: Option<(&str, usize)>,
    named: &[OneLine],
) -> Result<Vec<(String, usize)>, Refusal> {
    let (mut found, mut unclear) = (Vec::new(), Vec::new());
    for call in calls {
        let has_name = |line: &&Party| {
            line.person.as_deref() == Some(person)
                && alone.is_none_or(|(one, place)| one != call.id || place == line.place)
        };
        let places: Vec<_> = call.parties.iter().filter(has_name).map(|line| line.place).collect();
        let is_named = |place: &usize| {
            named.iter().any(|line| line.session == call.id && line.party == *place)
        };
        let of_call = named.iter().any(|line| line.session == call.id);
        let line = |place: usize| (call.id.clone(), place);
        if places.len() > 1 && !of_call {
            let places: Vec<_> = places.iter().map(ToString::to_string).collect();
            unclear.push(format!("{} has them at {}", call.id, places.join(", ")));
        } else if of_call {
            found.extend(places.into_iter().filter(is_named).map(line));
        } else {
            found.extend(places.into_iter().map(line));
        }
    }
    let is_found = |line: &OneLine| {
        found.iter().any(|(call, place)| *call == line.session && *place == line.party)
    };
    if !named.iter().all(is_found) {
        let text = "lines: one of them does not have the name of this person, or its call is not in \
                    calls. The dispute stays open";
        return Err(Refusal::new(400, "bad-lines", text));
    }
    if !unclear.is_empty() {
        let text = format!(
            "lines: more than one line of a call has this name, and one of them can be theirs. Say \
             on which it was somebody else: {}. The dispute stays open",
            unclear.join("; ")
        );
        return Err(Refusal::new(409, "which-lines", text));
    }
    Ok(found)
}

/// Every decision that rests on one of the records that `which` finds.
fn relied(db: &Connection, which: &str, value: &str) -> Result<Vec<Value>, Refusal> {
    let sql = format!(
        "SELECT DISTINCT d.id, d.time, d.session, d.purpose, d.recipient, d.used_by, d.ended,
            EXISTS (SELECT 1 FROM basis o JOIN disputed USING (record)
                JOIN dispute x ON x.id = dispute WHERE o.decision = d.id AND x.closed IS NULL)
        FROM decision d JOIN basis b ON b.decision = d.id WHERE b.record IN ({which})
        ORDER BY d.time, d.id"
    );
    let mut statement = db.prepare(&sql)?;
    Ok(statement.query_map([value], decision)?.collect::<Result<_, _>>()?)
}

impl Service {
    /// Takes back what was agreed to. It needs no level.
    #[expect(clippy::too_many_lines, reason = "each step has to come after the one before it")]
    pub(crate) fn withdraw(&self, caller: &str, new: &Withdraw) -> Outcome {
        let mut store = self.store();
        let whom = Whom {
            session: new.session.as_deref(),
            party: new.party,
            reference: new.reference.as_deref(),
            call_date: new.call_date.as_deref(),
            client: new.client.as_deref(),
        };
        let Some((session, place, whole)) = self.find_line(&store, caller, &whom)? else {
            let text = "a withdrawal has session and party, or reference and call_date";
            let bad = Refusal::new(400, "bad-withdrawal", text);
            return Err(new.wrong.clone().unwrap_or(bad));
        };
        // What is wrong with the rest is said when the stop is filed.
        let mut wrong = new.wrong.clone();
        if new.delete && whole {
            let text = "delete: a deletion needs the reference of the call";
            wrong.get_or_insert_with(|| Refusal::new(400, "bad-withdrawal", text));
        }
        let delete = new.delete && !whole;
        let done = |answer: Value| {
            wrong.map_or(Ok(answer.clone()), |wrong| {
                Err(wrong.beside("The withdrawal counts all the same", answer))
            })
        };
        let clock = self.clock.now();
        let now = store.act_time(clock);
        if session.removed {
            return done(json!({
                "done": true, "second_copy": store.copy_stops(), "reached": "conversation",
                "own_data": {"state": "removed"},
            }));
        }
        let kept = if delete { store.what_keeps(&session.id, now)? } else { None };
        // It is theirs and not one of this call, so a deletion does not end it.
        // If nobody can read it, it can be one.
        let has_other = delete && store.has_yes_for_all(&session, place, now).unwrap_or(true);
        let own_data = |mut own_data: Value| {
            if has_other {
                own_data["all_calls"] = "still-agreed".into();
                own_data["withdraw"] = FOR_ALL_CALLS.into();
            }
            own_data
        };
        if delete && kept.is_none() {
            // It ends every yes for this conversation, so a withdrawal has nothing to add.
            let acts = store.deletions(std::slice::from_ref(&session.id))?;
            let ((), copied) = store.stop(now, &acts, |_| Ok(()))?;
            let copied = store.clear()? && copied;
            let mut answer = json!({
                "done": true, "second_copy": copied, "reached": "conversation",
                "own_data": own_data(json!({"state": "removed"})),
            });
            add_unread(&store, &mut answer);
            return done(answer);
        }
        let person = reached(&store, &session, place)?.map(ToOwned::to_owned);
        // The line, and the person whom it was taken for: in this call with a reference,
        // and in all of them for somebody who is on the line.
        let mut whom = vec![About::Participant { session: session.id.clone(), party: place }];
        whom.extend(person_of(&store, &session, place, whole)?);
        let for_all = whole && person.is_some();
        // The same again would change nothing, and each later question has to read it.
        if let Err(error) = store.settle_first(clock, &session, None) {
            eprintln!("consent-server: {}. The stop is filed all the same", error.detail);
        }
        let said = Said::read(&store, &session, person.as_deref());
        let settings = self.settings();
        let rules = &settings.rules.rules;
        let one = new.purpose.as_deref().map(purpose).transpose()?;
        // Whoever has said a no to many single things says it to all of them with the next one.
        let is_narrow =
            |to: Option<&str>, purpose: &Purpose| to.is_some() || rules.get(purpose).is_none();
        let narrow = said.noes().filter(|no| {
            no.about == whom[0]
                && no
                    .body
                    .purpose
                    .parse()
                    .is_ok_and(|purpose| is_narrow(no.body.recipient.as_deref(), &purpose))
        });
        let is_one_more = one.as_ref().is_none_or(|one| is_narrow(new.recipient.as_deref(), one));
        let is_all = is_one_more && narrow.count() >= MAX_NARROW;
        let recipient = new.recipient.as_deref().filter(|_| !is_all);
        let purposes = if let Some(one) = one.filter(|_| !is_all) {
            vec![one.to_string()]
        } else {
            let mut all: Vec<_> = rules.iter().map(|(purpose, _)| purpose.to_string()).collect();
            // Also those that the rules named once. A list that cannot be read keeps nobody from
            // the rest.
            all.extend(store.purposes_of(&session.id, person.as_deref()).unwrap_or_default());
            all.sort_unstable();
            all.dedup();
            all
        };
        let answer_id = random_name("ans_")?;
        // A yes that is under way has to be later than this one.
        let heard = store.hearing(clock, None);
        let (mut acts, mut again, mut known) = (Vec::new(), Vec::new(), Vec::new());
        for purpose in purposes {
            for about in &whom {
                if let Some(earlier) = said.find(place, about, &purpose, recipient, for_all) {
                    known.push(earlier.body.handle.clone());
                    if said.is_later(earlier, &heard) {
                        again.push(earlier.body.handle.clone());
                    }
                    continue;
                }
                acts.push(Act::No {
                    handle: random_name("rec_")?,
                    time: store.act_time(now),
                    about: about.clone(),
                    purpose: purpose.clone(),
                    recipient: recipient.map(ToOwned::to_owned),
                    answer: AnswerWord::Withdrawn,
                    prompt: None,
                    by: if whole { "line" } else { "reference" }.to_owned(),
                    answer_id: Some(answer_id.clone()),
                    place: None,
                    all: Some(for_all && about.party().is_some()),
                    heard: Some(heard.clone()),
                    said: None,
                });
            }
        }
        line_last(&mut acts);
        if delete && (store.closed.is_some() || !session.deleted) {
            let recorder = store.recorder_of(&session.id)?;
            let session = session.id.clone();
            acts.push(Act::Delete { session, blanks: Vec::new(), gone: false, recorder });
        }
        let copied = if acts.is_empty() && known.is_empty() {
            store.copy_stops()
        } else {
            let hear = |change: &mut Change<'_>| {
                known.iter().try_for_each(|handle| change.hear(handle, &heard))
            };
            store.stop_again(now, &acts, again, hear)?.1
        };
        let reached = if person.is_some() && whole { "person" } else { "conversation" };
        let mut answer = json!({"done": true, "second_copy": copied, "reached": reached});
        if let Some(kept) = kept {
            answer["own_data"] = own_data(kept.to_json());
        }
        done(answer)
    }

    /// The line of somebody, and whether they are on it. `None` if `whom` says too little or too
    /// much.
    pub(super) fn find_line(
        &self,
        store: &Store,
        caller: &str,
        whom: &Whom<'_>,
    ) -> Result<Option<(Session, usize, bool)>, Refusal> {
        Ok(match *whom {
            Whom { session: Some(id), party: Some(place), reference: None, .. } => {
                Some((store.session(id)?, place, true))
            }
            Whom {
                session: None,
                reference: Some(reference),
                call_date: Some(date),
                client,
                ..
            } => {
                let client = client.unwrap_or_default();
                let (id, place) = self.find_reference(store, (caller, client), reference, date)?;
                Some((store.session(&id)?, place, false))
            }
            _ => None,
        })
    }

    /// The line that a reference was given to. The day of the call has to fit too, give
    /// or take one, because a call can be on another day where the caller is.
    fn find_reference(
        &self,
        store: &Store,
        (caller, client): (&str, &str),
        reference: &str,
        date: &str,
    ) -> Result<(String, usize), Refusal> {
        let minute = self.clock.now() / 60_000;
        let mut wrong = lock(&self.wrong);
        wrong.retain(|_, (when, _)| *when == minute);
        let keys = [(caller.to_owned(), None), (caller.to_owned(), Some(client.to_owned()))];
        let limits = [WRONG_PER_CALLER, WRONG_PER_CLIENT];
        let count = |key| wrong.get(key).map_or(0, |(_, count)| *count);
        if keys.iter().zip(limits).any(|(key, limit)| count(key) >= limit) {
            let text = "there were too many wrong references: wait a minute";
            return Err(Refusal::new(429, "too-many-tries", text));
        }
        let digits: String = reference.chars().filter(char::is_ascii_digit).collect();
        let value = base64url(&store.keys.search("reference", &[&digits]));
        let sql = "SELECT r.session, r.party, s.began FROM reference r
            JOIN session s ON s.id = r.session WHERE r.value = ?1";
        let found: Option<(String, usize, u64)> = store
            .db()
            .query_row(sql, [value], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .optional()?;
        let asked = day_from_text(date);
        match found {
            Some((session, party, began))
                if asked.is_some_and(|asked| asked.abs_diff(day(began)) <= 1) =>
            {
                Ok((session, party))
            }
            _ => {
                for key in keys {
                    wrong.entry(key).or_insert((minute, 0)).1 += 1;
                }
                let text = "there is no call with this reference on this day";
                Err(Refusal::new(404, "unknown-reference", text))
            }
        }
    }

    /// "That was not me."
    pub(crate) fn dispute(&self, new: &Dispute) -> Outcome {
        let done = |answer: Value| {
            new.wrong.clone().map_or(Ok(answer.clone()), |wrong| {
                Err(wrong.beside("The dispute is open all the same", answer))
            })
        };
        let (Some(session), Some(party)) = (&new.session, new.party) else {
            let missing = || Refusal::new(400, "bad-request", "a dispute has session and party");
            return Err(new.wrong.clone().unwrap_or_else(missing));
        };
        let mut store = self.store();
        let session = store.session(session)?;
        let person = reached(&store, &session, party)?.map(ToOwned::to_owned);
        let through = Some((session.id.clone(), party));
        // Without a person whom it reaches, it is about this line in this call.
        let (session, place) = match &new.about {
            Some(about) => {
                let about = store.session(about)?;
                let theirs = |one: &&crate::store::Party| one.person == person && person.is_some();
                let Some(line) = about.parties.iter().find(theirs) else {
                    let text = "nobody in that call was taken for this person";
                    return Err(Refusal::new(404, "unknown-party", text));
                };
                (Some(about.id.clone()), line.place)
            }
            None if person.is_some() => (None, party),
            None => (Some(session.id.clone()), party),
        };
        // One that is open reaches also what was filed since.
        let sql = "SELECT id FROM dispute WHERE closed IS NULL AND person IS ?1 AND session IS ?2
            AND (session IS NULL OR party = ?3)";
        let values = params![person, session, place];
        let open = store.db().query_row(sql, values, |row| row.get::<_, String>(0)).optional()?;
        if let Some(id) = open.filter(|_| store.closed.is_none()) {
            let copied = store.copy_stops();
            return done(json!({"dispute": id, "already": true, "second_copy": copied}));
        }
        let (id, now) = (random_name("dis_")?, self.clock.now());
        let act = Act::Dispute {
            id: id.clone(),
            time: store.act_time(now),
            person,
            session,
            party: place,
            refused: Vec::new(),
            lines: Vec::new(),
            heard: None,
            through,
        };
        let ((), copied) = store.stop(now, &[act], |_| Ok(()))?;
        done(json!({"dispute": id, "second_copy": copied}))
    }

    /// What keeps something and is ended by nobody but the staff, the oldest first: disputes that
    /// are open, and holds.
    pub(crate) fn holds(&self) -> Outcome {
        let store = self.store();
        let sql = format!("SELECT *, count(*) OVER () FROM {HOLDS} ORDER BY since, name LIMIT ?1");
        let mut statement = store.db().prepare_cached(&sql)?;
        let mut rows = statement.query([MAX_ENTRIES as u64])?;
        let (mut found, mut count, mut lost) = (Vec::new(), 0_u64, None);
        while let Some(row) = rows.next()? {
            count = row.get(4)?;
            let is_dispute = row.get(0)?;
            let name = if is_dispute { "dispute" } else { "reason" };
            let (mut word, mut since): (String, u64) = (row.get(1)?, row.get(2)?);
            let session: Option<String> = row.get(3)?;
            if let Some(session) = session.as_ref().filter(|_| word.is_empty()) {
                if lost.is_none() {
                    lost = Some(store.why_held()?);
                }
                let why = lost.as_ref().and_then(|lost| lost.get(session));
                let (reason, at) = why.copied().unwrap_or((HoldWord::LegalHold, None));
                (word, since) = (word_of(&reason), at.unwrap_or(since));
            }
            let mut one = json!({
                "kind": if is_dispute { "dispute" } else { "hold" },
                name: word,
                "since": to_text(since),
                "session": session,
            });
            if let Some(session) = session.filter(|_| !is_dispute) {
                let act = store.who_held(&session, &word, since)?;
                (one["by"], one["note"]) = (act["by"].clone(), act["note"].clone());
            }
            found.push(one);
        }
        Ok(json!({"count": count, "holds": found, "unconfirmed": Self::unconfirmed(&store)?}))
    }

    /// How many disputes are open, how many conversations are on hold, and since when the oldest
    /// of them is there, if there is one.
    ///
    /// # Errors
    ///
    /// If the database cannot be read.
    pub fn count_holds(&self) -> Result<Option<(u64, u64, String)>, Error> {
        let waiting = self.store().waiting_for_staff()?;
        Ok(waiting.oldest.map(|since| (waiting.disputes, waiting.holds, to_text(since))))
    }

    /// A dispute with everything that somebody has to look at: the calls in which the
    /// name was claimed, the records, and who relied on them.
    pub(crate) fn dispute_details(&self, id: &str) -> Outcome {
        let store = self.store();
        let db = store.db();
        let sql = "SELECT time, person, session, closed FROM dispute WHERE id = ?1";
        let found = db.query_row(sql, [id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, Option<u64>>(3)?))
        });
        let found: Option<(u64, Option<String>, Option<String>, _)> = found.optional()?;
        let Some((time, person, session, closed)) = found else {
            return Err(Refusal::new(404, "unknown-dispute", "there is no such dispute"));
        };
        let sql = "SELECT DISTINCT s.id, s.began FROM session s JOIN party p ON p.session = s.id
            WHERE p.person = ?1 OR s.id = ?2 ORDER BY s.began";
        let mut statement = db.prepare(sql)?;
        let calls = statement.query_map(params![person, session], |row| {
            Ok(json!({"session": row.get::<_, String>(0)?, "began": to_text(row.get(1)?)}))
        })?;
        let calls: Vec<Value> = calls.collect::<Result<_, _>>()?;
        let (outcome, act) = store.who_closed(id)?.unwrap_or_default();
        Ok(json!({
            "dispute": id,
            "opened": to_text(time),
            "closed": closed.map(to_text),
            "outcome": outcome,
            "by": act["by"],
            "reason": act["reason"],
            "person": person,
            "calls": calls,
            "records": handles_of(db, id)?,
            "decisions": relied(db, "SELECT record FROM disputed WHERE dispute = ?1", id)?,
        }))
    }

    /// Every program that was told yes because of a record.
    pub(crate) fn relied_on(&self, handle: &str) -> Outcome {
        let store = self.store();
        let decisions = relied(store.db(), "SELECT seq FROM record WHERE handle = ?1", handle)?;
        Ok(json!({"record": handle, "decisions": decisions}))
    }

    /// A member of staff has looked at a dispute.
    pub(crate) fn close_dispute(&self, id: &str, close: &Close) -> Outcome {
        name("by", &close.by, 128)?;
        name("reason", &close.reason, 1000)?;
        let mut store = self.store();
        let now = self.clock.now();
        // What was disputed can be a yes again.
        store.ready(now).map_err(|why| Refusal::new(503, "not-ready", why))?;
        // Without a person whom it reached, it is about whomever its line is taken for.
        let sql = "SELECT person, session, coalesce(person, (SELECT p.person FROM party p
                WHERE p.session = x.session AND p.place = x.party)), party
            FROM dispute x WHERE id = ?1 AND closed IS NULL";
        let found = store.db().query_row(sql, [id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get::<_, usize>(3)?))
        });
        let found: Option<(Option<String>, Option<String>, Option<String>, _)> =
            found.optional()?;
        let Some((person, session, whom, place)) = found else {
            let sql = "SELECT EXISTS (SELECT 1 FROM dispute WHERE id = ?1)";
            if store.db().query_row(sql, [id], |row| row.get(0))? {
                let text = "this dispute was closed already, and nothing is changed";
                return Err(Refusal::new(409, "closed", text));
            }
            return Err(Refusal::new(404, "unknown-dispute", "there is no such open dispute"));
        };
        let mut calls = match close.outcome {
            Found::SamePerson => Vec::new(),
            Found::OtherPerson if close.calls.is_empty() => session.iter().cloned().collect(),
            Found::OtherPerson => close.calls.clone(),
        };
        calls.sort_unstable();
        calls.dedup();
        let is_other = close.outcome == Found::OtherPerson;
        // A yes for all calls from one that was deleted has no call that could be named.
        if is_other && calls.is_empty() && !has_lost_call(store.db(), id)? {
            let text = "calls: name the calls in which it was somebody else";
            return Err(Refusal::new(400, "no-calls", text));
        }
        for call in calls.iter().filter(|call| session.as_deref() != Some(call.as_str())) {
            if !is_call_of(store.db(), call, whom.as_deref())? {
                let text = "calls: nobody was taken for this person in one of them. The dispute \
                            stays open";
                return Err(Refusal::new(404, "unknown-session", text));
            }
        }
        // Whoever was on the line said no all the same. An older no can be filed in this
        // name only. What this person said in other calls does not concern the line any more.
        let mut acts = Vec::new();
        let (mut taken, mut less) = (None, Vec::new());
        let about = whom.clone();
        if let Some(whom) = whom.as_deref().filter(|_| is_other) {
            let there = calls.iter().map(|call| store.session(call));
            let there = there.collect::<Result<Vec<_>, _>>()?;
            // In its own call one without a person takes the name off its own line alone.
            let alone = session.as_deref().filter(|_| person.is_none()).map(|call| (call, place));
            let lines = lines_with(&there, whom, alone, &close.lines)?;
            let found = Taken::read(&store.view(), &there, whom, lines)?;
            for call in &there {
                for (_, place) in found.lines.iter().filter(|(one, _)| *one == call.id) {
                    acts.extend(noes_of_line(
                        &store.view(),
                        call,
                        *place,
                        whom,
                        Some(&found),
                        now,
                    )?);
                    less.extend(store.less_of_line(call, *place, whom)?);
                }
            }
            taken = Some(found.lines);
        }
        // Before the close, so that it is said again if only the first of these acts are written.
        acts.append(&mut less);
        let of_all = person.as_deref().filter(|_| session.is_none());
        let ends_mark = of_all.map_or(Ok(None), |person| store.mark_without_dispute(person, id))?;
        acts.push(Act::DisputeClosed {
            id: id.to_owned(),
            time: store.act_time(now),
            outcome: close.outcome,
            calls,
            person: whom.filter(|_| is_other).map(|whom| person_code(&store.keys, &whom)),
            lines: taken,
            ends_mark,
        });
        let ((), copied) = store.stop(now, &acts, |change| {
            let act = json!({"by": close.by, "reason": close.reason});
            change.staff_act(&act, session.as_deref(), about.as_deref())
        })?;
        Ok(json!({"second_copy": copied}))
    }

    /// Opens a server that is closed.
    pub(crate) fn release(&self, release: &Release) -> Outcome {
        name("by", &release.by, 128)?;
        name("reason", &release.reason, 1000)?;
        let mut store = self.store();
        let now = self.clock.now();
        if store.ready(now).is_ok() {
            return Err(Refusal::new(409, "not-closed", "the server is not closed"));
        }
        let settings = self.settings();
        let purposes = settings.rules.purposes();
        let made: Vec<_> =
            purposes.iter().map(|one| (one.clone(), settings.rules.made_from(one))).collect();
        let done = store.release(
            now,
            &Order {
                by: &release.by,
                reason: &release.reason,
                give_up: &release.give_up,
                database: release.database,
                two_stories: release.two_stories.as_ref(),
                rules: &purposes,
                made: &made,
            },
        )?;
        // What waited for that.
        self.clean(&mut store, now);
        let mut answer = json!({"position": {"epoch": store.head.epoch, "seq": store.head.seq}});
        if !done.gave_up.is_empty() {
            answer["gave_up"] = json!(done.gave_up);
        }
        if !done.blank.is_empty() {
            answer["blank"] = json!(done.blank);
        }
        if !done.in_doubt.is_empty() {
            answer["in_doubt"] = json!(done.in_doubt);
        }
        if !done.left_out.is_empty() {
            answer["left_out"] = json!(done.left_out);
        }
        if let Some(database) = done.database {
            answer["database"] = json!(database);
            if database == DatabaseWord::Restored {
                answer["detail"] = LOST_SINCE.into();
            }
        }
        Ok(answer)
    }

    /// Entries of the journal. They name nobody.
    pub(crate) fn journal(&self, from: u64) -> Outcome {
        let store = self.store();
        let sql = "SELECT seq, salt, body, signed, code, chain FROM event WHERE seq >= ?1
            ORDER BY seq LIMIT ?2";
        let mut statement = store.db().prepare_cached(sql)?;
        let mut rows = statement.query([from, MAX_ENTRIES as u64])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let bytes = |column| row.get::<_, Option<Vec<u8>>>(column);
            let text = |column| Ok::<_, rusqlite::Error>(bytes(column)?.map(|b| base64url(&b)));
            entries.push(json!({
                "seq": row.get::<_, u64>(0)?,
                "salt": text(1)?,
                "text": row.get::<_, Option<String>>(2)?,
                "signed": row.get::<_, Option<String>>(3)?,
                "code": text(4)?,
                "chain": text(5)?,
            }));
        }
        let head = &store.head;
        Ok(json!({"entries": entries, "position": {"epoch": head.epoch, "seq": head.seq}}))
    }
}
