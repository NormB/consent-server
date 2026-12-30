// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Objections: somebody does not want that the operator keeps call data for its own interest.
//! They end no contract and no duty of the law, and no yes.

use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::noes::reached;
use super::stops::{Whom, read_client};
use super::{Outcome, Service, name};
use crate::clock::to_text;
use crate::crypto::random_name;
use crate::error::Refusal;
use crate::members::{Members, read_by_members};
use crate::model::{About, Act};
use crate::store::Store;

#[derive(Debug)]
pub(crate) struct Object {
    /// Somebody on a line.
    session: Option<String>,
    party: Option<usize>,
    /// Or somebody with a reference and the day of the call.
    reference: Option<String>,
    call_date: Option<String>,
    /// Whoever sent the reference to the caller, such as a hash of an address.
    client: Option<String>,
    /// What is wrong with the request. The objection is filed all the same.
    wrong: Option<Refusal>,
}

read_by_members!(Object);

impl Object {
    fn read(mut from: Members) -> Self {
        Self {
            session: from.one("session"),
            party: from.one("party"),
            reference: from.one("reference"),
            call_date: from.one("call_date"),
            client: read_client(&mut from),
            wrong: from.end(),
        }
    }
}

/// Why call data is kept in spite of an objection, as Article 21 of the GDPR has it. It is never a
/// text that somebody wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Ground {
    CompellingGrounds,
    LegalClaims,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Overrule {
    by: String,
    reason: Ground,
    /// For the staff.
    note: Option<String>,
}

/// The open objection of somebody, if they have one.
pub(super) fn open_objection(store: &Store, about: &About) -> Result<Option<String>, Refusal> {
    let sql = "SELECT id FROM objection WHERE overruled IS NULL
        AND session IS ?1 AND party IS ?2 AND person IS ?3";
    let values = params![about.session(), about.party(), about.person()];
    Ok(store.db().query_row(sql, values, |row| row.get(0)).optional()?)
}

impl Service {
    /// Ends every legitimate interest in the data of a call, or of all calls of a person.
    pub(crate) fn object(&self, caller: &str, new: &Object) -> Outcome {
        let whom = Whom {
            session: new.session.as_deref(),
            party: new.party,
            reference: new.reference.as_deref(),
            call_date: new.call_date.as_deref(),
            client: new.client.as_deref(),
        };
        let mut store = self.store();
        let Some((session, party, is_on_line)) = self.find_line(&store, caller, &whom)? else {
            let text = "an objection has session and party, or reference and call_date";
            let bad = Refusal::new(400, "bad-objection", text);
            return Err(new.wrong.clone().unwrap_or(bad));
        };
        let done = |answer: Value| {
            new.wrong.clone().map_or(Ok(answer.clone()), |wrong| {
                Err(wrong.beside("The objection counts all the same", answer))
            })
        };
        let now = self.clock.now();
        let mut answer = json!({"done": true, "reached": "conversation"});
        // What may be kept all the same. A server that is not sure of itself does not say.
        if store.ready(now).is_ok() {
            answer["other_basis"] = self.settings().rules.offers(now, true).into();
        }
        // Of a call that is gone there is nothing left to object to.
        if session.removed {
            answer["second_copy"] = store.copy_stops().into();
            return done(answer);
        }
        // As with a withdrawal: whoever is on the line speaks for all calls of the person that
        // it was taken for, and a reference only for its own call.
        let line = About::Participant { session: session.id.clone(), party };
        let mut whom = vec![line];
        if let Some(person) = reached(&store, &session, party)?.filter(|_| is_on_line) {
            answer["reached"] = "person".into();
            whom.insert(0, About::Person { person: person.to_owned(), session: None });
        }
        // The line has one of its own, for whoever it was if the name turns out to be wrong. The
        // first one has the name that is said, and that of the other begins with it.
        let (mut first, mut acts) = (None::<String>, Vec::new());
        for about in whom {
            let id = if let Some(known) = open_objection(&store, &about)? {
                known
            } else {
                let begin = first.as_ref().map_or_else(|| "obj_".to_owned(), |id| format!("{id}."));
                let id = random_name(&begin)?;
                acts.push(Act::Objection { id: id.clone(), time: store.act_time(now), about });
                id
            };
            first.get_or_insert(id);
        }
        answer["objection"] = first.into();
        let ((), copied) = store.stop(now, &acts, |_| Ok(()))?;
        answer["second_copy"] = copied.into();
        done(answer)
    }

    /// A member of staff keeps the data in spite of it. The stop log does not have this: a
    /// restored database asks for it again.
    pub(crate) fn overrule(&self, id: &str, new: &Overrule) -> Outcome {
        name("by", &new.by, 128)?;
        new.note.as_deref().map_or(Ok(()), |note| name("note", note, 1000))?;
        self.store().change(self.clock.now(), |change| {
            let sql = "SELECT overruled IS NOT NULL, session, person FROM objection WHERE id = ?1";
            let found: Option<(bool, Option<String>, Option<String>)> = change
                .db
                .query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .optional()?;
            let Some((is_overruled, session, person)) = found else { return Err(unknown()) };
            if is_overruled {
                let text = "this objection was overruled already";
                return Err(Refusal::new(409, "overruled", text));
            }
            // With that of a person go those that lines got with it, as long as they are taken for
            // this person.
            let of_lines = "substr(id, 1, length(?1) + 1) = ?1 || '.' AND EXISTS (
                SELECT 1 FROM party p JOIN objection x ON x.person = p.person
                WHERE x.id = ?1 AND p.session = objection.session AND p.place = objection.party)";
            let sql = format!("SELECT session FROM objection WHERE {of_lines}");
            let calls: Vec<String> = {
                let mut statement = change.db.prepare(&sql)?;
                let calls = statement.query_map([id], |row| row.get(0))?;
                calls.collect::<Result<_, _>>()?
            };
            for call in &calls {
                change.touch(Some(call), None)?;
            }
            let sql = format!("UPDATE objection SET overruled = ?2 WHERE id = ?1 OR ({of_lines})");
            change.db.execute(&sql, params![id, crate::model::word(&new.reason)])?;
            change.event("objection-overruled", &json!({"reason": new.reason}))?;
            let (session, person) = (session.as_deref(), person.as_deref());
            let act = json!({"by": new.by, "note": new.note, "objection": id});
            change.staff_act(&act, session, person)?;
            change.touch(session, person)?;
            Ok(json!({"objection": id, "overruled": new.reason}))
        })
    }

    /// An objection, for whoever has to look at it.
    pub(crate) fn objection(&self, id: &str) -> Outcome {
        let store = self.store();
        let sql = "SELECT time, session, party, person, overruled FROM objection WHERE id = ?1";
        let found = store.db().query_row(sql, [id], |row| {
            Ok(json!({
                "objection": id,
                "time": to_text(row.get(0)?),
                "session": row.get::<_, Option<String>>(1)?,
                "party": row.get::<_, Option<usize>>(2)?,
                "person": row.get::<_, Option<String>>(3)?,
                "overruled": row.get::<_, Option<String>>(4)?,
            }))
        });
        found.optional()?.ok_or_else(unknown)
    }
}

fn unknown() -> Refusal {
    Refusal::new(404, "unknown-objection", "there is no such objection")
}
