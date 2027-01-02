// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What changed for whoever records: which files have to go, stay, or be looked at. In doubt a file
//! stays, and the list says so.

use rusqlite::{OptionalExtension as _, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::answers::position;
use super::stops::MAX_ENTRIES;
use super::{Outcome, Service, name};
use crate::Error;
use crate::clock::to_text;
use crate::error::Refusal;
use crate::model::{Act, DoneWord};
use crate::place::Place;
use crate::store::{Store, unconfirmed};
use crate::tokens::Caller;

/// A recorder, or staff, has done what the list asked for.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Done {
    what: What,
    /// That of the entry in the list.
    place: String,
    /// Who of the staff says it, if it is not the recorder.
    by: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum What {
    Deleted,
    Erased,
}

/// What is known of the recording of a call beside what the call itself says.
#[derive(Debug, Default)]
#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(super) struct Marks {
    recorder: Option<String>,
    number: u64,
    pub(super) is_deleted: bool,
    /// Its recorder said that it is gone.
    is_removed: bool,
    /// Somebody in it was erased, and nobody has said yet that this was looked at.
    is_erased: bool,
    /// The lines of everybody who was erased.
    erased: Vec<usize>,
    /// Whoever tells it asks for this, see [`Store::is_held`].
    pub(super) is_held: bool,
}

impl Marks {
    pub(super) fn read(store: &Store, session: &str) -> Result<Option<Self>, Error> {
        let sql = "SELECT recorder, number, deleted, confirmed IS NOT NULL, erased, lines FROM recording WHERE session = ?1";
        let found = store.db().prepare_cached(sql)?.query_row([session], |row| {
            let marks = Self {
                recorder: row.get(0)?,
                number: row.get(1)?,
                is_deleted: row.get(2)?,
                is_removed: row.get(3)?,
                is_erased: row.get(4)?,
                erased: Vec::new(),
                is_held: false,
            };
            Ok((marks, row.get::<_, String>(5)?))
        });
        let Some((mut marks, lines)) = found.optional()? else { return Ok(None) };
        marks.erased = serde_json::from_str(&lines)
            .map_err(|_| Error::new("the lines of a recording cannot be read".to_owned()))?;
        Ok(Some(marks))
    }

    /// Adds to the answer to "which part may I keep?" what they say.
    pub(super) fn tell(&self, answer: &mut Value) {
        if self.is_held {
            answer["held"] = true.into();
        }
        if self.is_removed {
            answer["recording_removed"] = true.into();
        }
        if !self.erased.is_empty() {
            answer["erased"] = json!(self.erased);
        }
    }

    /// The word of the list for this call. `None` if its recorder has nothing to do any more.
    fn word(marks: Option<&Self>, is_held: bool) -> Option<&'static str> {
        let Some(marks) = marks else { return Some(if is_held { "held" } else { "check" }) };
        if is_held {
            Some("held")
        } else if marks.is_deleted {
            (!marks.is_removed).then_some("deleted")
        } else if marks.is_erased {
            Some("erased")
        } else {
            Some("check")
        }
    }
}

fn place_of(store: &Store, number: u64, session: &str) -> String {
    format!("{}:{number}:{session}", store.head.epoch)
}

/// The epoch, the number and the session of a place.
fn read_place(text: &str) -> Result<(&str, u64, &str), Refusal> {
    let mut parts = text.rsplitn(3, ':');
    let (session, number, epoch) = (parts.next(), parts.next(), parts.next());
    let number = number.and_then(|number| number.parse().ok());
    if let (Some(session), Some(number), Some(epoch)) = (session, number, epoch) {
        return Ok((epoch, number, session));
    }
    Err(Refusal::new(400, "bad-place", "a place is one that this list gave"))
}

impl Service {
    /// The name of this server for whoever deletes files at its word. A copy of the data on another
    /// machine has the same calls, so it is no part of the data.
    fn own_name(&self) -> Result<&str, Refusal> {
        self.name.as_deref().ok_or_else(|| {
            let text = "this server has no name, so nobody can tell it from a copy: start it with \
                        --name";
            Refusal::new(409, "no-name", text)
        })
    }

    /// Each call of this recorder that changed after a place, in the order of the last change. One that
    /// changes moves to the end, so it can be there twice, and never not at all.
    pub(crate) fn changes(&self, caller: &Caller, recorder: &str, after: Option<&str>) -> Outcome {
        match caller.recorder.as_deref() {
            Some(own) if own == recorder => {}
            Some(_) => {
                return Err(Refusal::new(403, "not-yours", "this token is for another recorder"));
            }
            None => {
                let text = "this token is for no recorder: make one with --recorder";
                return Err(Refusal::new(403, "not-yours", text));
            }
        }
        let server = self.own_name()?;
        let store = self.store();
        store.ready(self.clock.now()).map_err(|why| Refusal::new(503, "not-ready", why))?;
        let (epoch, number, session) = after.map_or(Ok(("", 0, "")), read_place)?;
        // The numbers of another journal say nothing here.
        let is_again = after.is_some() && epoch != store.head.epoch;
        let (number, session) = if is_again { (0, "") } else { (number, session) };
        let sql = "SELECT session, number FROM (
                SELECT * FROM (SELECT id AS session, changed AS number FROM session
                    WHERE recorder = ?1 AND (changed, id) > (?2, ?3) ORDER BY changed, id LIMIT ?4)
                UNION SELECT * FROM (SELECT session, number FROM recording
                    WHERE recorder = ?1 AND (number, session) > (?2, ?3)
                    ORDER BY number, session LIMIT ?4))
            ORDER BY number, session LIMIT ?4";
        let mut statement = store.db().prepare_cached(sql)?;
        let rows = statement
            .query_map(params![recorder, number, session, MAX_ENTRIES as u64], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?))
            })?;
        let (mut changes, mut count, mut next) = (Vec::new(), 0, place_of(&store, number, session));
        for row in rows {
            let (session, number) = row?;
            count += 1;
            next = place_of(&store, number, &session);
            let marks = Marks::read(&store, &session)?;
            if let Some(word) = Marks::word(marks.as_ref(), store.is_held(&session)?) {
                changes.push(json!({"session": session, "state": word, "place": next}));
            }
        }
        let mut answer = json!({
            "server": server, "position": position(&store), "changes": changes, "more": count == MAX_ENTRIES, "next": next,
        });
        if is_again {
            answer["again"] = true.into();
        }
        Ok(answer)
    }

    /// The files of this call are gone, or somebody has looked at them after an erasure. It counts only
    /// for the entry that asked for it: a second erasure or a hold makes another one. Without a `caller`
    /// staff say it.
    pub(crate) fn recording_done(
        &self,
        caller: Option<&Caller>,
        session: &str,
        new: &Done,
    ) -> Outcome {
        let mut store = self.store();
        let now = self.clock.now();
        store.ready(now).map_err(|why| Refusal::new(503, "not-ready", why))?;
        let marks = Marks::read(&store, session)?.ok_or_else(|| {
            Refusal::new(404, "unknown-session", "nothing waits for the recorder of this call")
        })?;
        let is_own =
            |caller: &Caller| caller.recorder.is_some() && caller.recorder == marks.recorder;
        if !caller.is_none_or(is_own) {
            let text = "only a token for the recorder of this call can say this";
            return Err(Refusal::new(403, "not-yours", text));
        }
        let by = new.by.as_deref();
        name("by", by.unwrap_or(if caller.is_some() { "-" } else { "" }), 128)?;
        let (epoch, number, of) = read_place(&new.place)?;
        let (is_asked, is_done) = match new.what {
            What::Deleted => (marks.is_deleted && !marks.is_removed, marks.is_removed),
            What::Erased => (marks.is_erased, !marks.erased.is_empty() && !marks.is_erased),
        };
        if is_done {
            return Ok(json!({"done": true, "already": true, "second_copy": store.copy_stops()}));
        }
        let is_held = store.is_held(session)?;
        let is_last = epoch == store.head.epoch && number == marks.number && of == session;
        if !is_asked || !is_last || is_held {
            let text = "something else came since this entry of the list. Read the list again";
            return Err(Refusal::new(409, "changed", text));
        }
        let act = Act::RecordingRemoved {
            session: session.to_owned(),
            time: store.act_time(now),
            what: match new.what {
                What::Deleted => DoneWord::Removed,
                What::Erased => DoneWord::Erased,
            },
            place: Place::new(epoch.to_owned(), number),
        };
        let ((), copied) = store.stop(now, &[act], |change| {
            by.map_or(Ok(()), |by| change.staff_act(&json!({"by": by}), None, None))
        })?;
        Ok(json!({"done": true, "second_copy": copied}))
    }

    /// The deletions and erasures that no recorder has confirmed and no hold keeps, the oldest first, and how many. Without
    /// a recorder only staff can know where the files are.
    pub(super) fn unconfirmed(store: &Store) -> Result<Value, Refusal> {
        let sql = format!(
            "SELECT session, recorder, number, day, deleted AND confirmed IS NULL,
                count(*) OVER () FROM recording WHERE {}
            ORDER BY day, session LIMIT ?1",
            unconfirmed()
        );
        let mut statement = store.db().prepare_cached(&sql)?;
        let mut rows = statement.query([MAX_ENTRIES as u64])?;
        let (mut found, mut count) = (Vec::new(), 0_u64);
        while let Some(row) = rows.next()? {
            let session: String = row.get(0)?;
            count = row.get(5)?;
            found.push(json!({
                "place": place_of(store, row.get(2)?, &session),
                "session": session,
                "recorder": row.get::<_, Option<String>>(1)?,
                "day": to_text(row.get(3)?)[..10],
                "state": if row.get(4)? { "deleted" } else { "erased" },
            }));
        }
        Ok(json!({"count": count, "recordings": found}))
    }
}
