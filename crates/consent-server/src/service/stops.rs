// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Withdrawals, disputes, and who relied on a record.

use consent::Purpose;
use rusqlite::{Connection, OptionalExtension as _, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::noes::{Said, noes_of_line, reached};
use super::{Outcome, Service, lock, name, purpose, recipient};
use crate::clock::{day, day_from_text, to_text};
use crate::crypto::{base64url, random_name};
use crate::error::Refusal;
use crate::model::{About, Act, AnswerWord, Found};
use crate::store::{LOST_CALL, Session, Store, handles_of, person_code};

/// How many wrong references one client of a caller can send in a minute, and all of
/// them together. The second one keeps guessing slow, and a page with many visitors has to
/// name them, so that one of them cannot use up the first for all.
const WRONG_PER_CLIENT: u32 = 10;
const WRONG_PER_CALLER: u32 = 30;
/// After so many withdrawals of single things, each for one recipient or for a purpose that the
/// rules do not name, the next one is one of everything. Each later question reads all of them.
const MAX_NARROW: usize = 64;
/// The most entries of the journal in one answer.
const MAX_ENTRIES: u64 = 1000;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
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
    #[serde(default)]
    delete: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Dispute {
    session: String,
    party: usize,
    /// The call that it is about. Without it: everything in the name of this person.
    about: Option<String>,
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
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Release {
    by: String,
    reason: String,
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
    pub(crate) fn withdraw(&self, caller: &str, new: &Withdraw) -> Outcome {
        recipient(new.recipient.as_deref())?;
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
            return Err(Refusal::new(400, "bad-withdrawal", text));
        };
        if new.delete && whole {
            let text = "delete: a deletion needs the reference of the call";
            return Err(Refusal::new(400, "bad-withdrawal", text));
        }
        let now = store.act_time(self.clock.now());
        if session.removed {
            return Ok(json!({
                "done": true, "second_copy": store.copy_stops(), "reached": "conversation",
                "own_data": {"state": "removed"},
            }));
        }
        let kept = if new.delete { store.what_keeps(&session.id, now)? } else { None };
        if new.delete && kept.is_none() {
            // It ends every yes for this conversation, so a withdrawal has nothing to add.
            let acts = store.deletions(std::slice::from_ref(&session.id))?;
            let ((), copied) = store.stop(now, &acts, |_| Ok(()))?;
            let copied = store.clear()? && copied;
            return Ok(json!({
                "done": true, "second_copy": copied, "reached": "conversation",
                "own_data": {"state": "removed"},
            }));
        }
        let person = reached(&store, &session, place)?.map(ToOwned::to_owned);
        // The line, and the person whom it was taken for: in this call with a reference,
        // and in all of them for somebody who is on the line.
        let mut whom = vec![About::Participant { session: session.id.clone(), party: place }];
        if let Some(person) = &person {
            let session = (!whole).then(|| session.id.clone());
            whom.push(About::Person { person: person.clone(), session });
        }
        // The same again would change nothing, and each later question has to read it.
        let said = Said::read(&store, &session, place, person.as_deref());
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
        let mut acts = Vec::new();
        for purpose in purposes {
            let is_new = |about: &&About| said.find(about, &purpose, recipient).is_none();
            for about in whom.iter().filter(is_new) {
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
                    stands_at: None,
                });
            }
        }
        if new.delete && (store.closed.is_some() || !session.deleted) {
            let session = session.id.clone();
            acts.push(Act::Delete { session, blanks: Vec::new(), gone: false });
        }
        let copied = if acts.is_empty() {
            store.copy_stops()
        } else {
            store.stop(now, &acts, |_| Ok(()))?.1
        };
        let reached = if person.is_some() && whole { "person" } else { "conversation" };
        let mut answer = json!({"done": true, "second_copy": copied, "reached": reached});
        if let Some(kept) = kept {
            answer["own_data"] = kept.to_json();
        }
        Ok(answer)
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
                if !client.is_empty() {
                    name("client", client, 64)?;
                }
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
        let mut store = self.store();
        let session = store.session(&new.session)?;
        let person = reached(&store, &session, new.party)?.map(ToOwned::to_owned);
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
            None if person.is_some() => (None, new.party),
            None => (Some(session.id.clone()), new.party),
        };
        // One that is open reaches also what was filed since.
        let sql = "SELECT id FROM dispute WHERE closed IS NULL AND person IS ?1 AND session IS ?2
            AND (session IS NULL OR party = ?3)";
        let values = params![person, session, place];
        let open = store.db().query_row(sql, values, |row| row.get::<_, String>(0)).optional()?;
        if let Some(id) = open.filter(|_| store.closed.is_none()) {
            return Ok(json!({"dispute": id, "second_copy": store.copy_stops()}));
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
        };
        let ((), copied) = store.stop(now, &[act], |_| Ok(()))?;
        Ok(json!({"dispute": id, "second_copy": copied}))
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
        Ok(json!({
            "dispute": id,
            "opened": to_text(time),
            "closed": closed.map(to_text),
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
                WHERE p.session = x.session AND p.place = x.party))
            FROM dispute x WHERE id = ?1 AND closed IS NULL";
        let found =
            store.db().query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        let found: Option<(Option<String>, Option<String>, Option<String>)> = found.optional()?;
        let Some((person, session, whom)) = found else {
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
        // Whoever was on the line said no all the same. A no of before 0.3.3 can be filed in this
        // name only. What this person said in other calls does not concern the line any more.
        let mut acts = Vec::new();
        if let Some(whom) = &whom {
            for call in &calls {
                let session = store.session(call)?;
                for line in session.parties.iter().filter(|line| line.person.as_ref() == Some(whom))
                {
                    acts.extend(noes_of_line(&store, &session, line.place, whom, true)?);
                }
            }
        }
        acts.push(Act::DisputeClosed {
            id: id.to_owned(),
            time: store.act_time(now),
            outcome: close.outcome,
            calls,
            person: whom.filter(|_| is_other).map(|whom| person_code(&store.keys, &whom)),
        });
        let ((), copied) = store.stop(now, &acts, |change| {
            let act = json!({"by": close.by, "reason": close.reason});
            change.staff_act(&act, session.as_deref(), person.as_deref())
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
        store.release(now, &release.by, &release.reason)?;
        // What waited for that.
        self.clean(&mut store, now);
        Ok(json!({"position": {"epoch": store.head.epoch, "seq": store.head.seq}}))
    }

    /// Entries of the journal. They name nobody.
    pub(crate) fn journal(&self, from: u64) -> Outcome {
        let store = self.store();
        let sql = "SELECT seq, salt, body, signed, code, chain FROM event WHERE seq >= ?1
            ORDER BY seq LIMIT ?2";
        let mut statement = store.db().prepare_cached(sql)?;
        let mut rows = statement.query([from, MAX_ENTRIES])?;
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
