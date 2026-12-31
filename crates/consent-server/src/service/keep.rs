// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What has to stay, and what is left of a yes after a deletion.

use serde::Deserialize;
use serde_json::{Value, json};

use super::stops::FOR_ALL_CALLS;
use super::{Outcome, Service, add_unread, name, number};
use crate::Error;
use crate::clock::day_from_text;
use crate::crypto::{base64url, is_equal};
use crate::error::Refusal;
use crate::model::{Act, DAY_MS, HoldWord, word};
use crate::store::{HOLD, Store, TWO_STORIES, receipt_code};

/// The most receipts that one answer has.
const MAX_RECEIPTS: usize = 100;

/// Somebody who has to keep a conversation, as for a court.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Hold {
    by: String,
    reason: HoldWord,
    /// For the staff. Nobody who asks for a deletion gets it.
    note: Option<String>,
}

/// Somebody who has to keep it no more.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EndHold {
    by: String,
    /// `two-stories` or `can-be-lost` ends the hold that a release made. Another one can be beside it.
    reason: Option<HoldWord>,
    note: Option<String>,
}

/// Staff who delete a call without the reference.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Deletion {
    by: String,
    /// For the staff.
    reason: String,
}

/// Somebody who says that they never agreed.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FindReceipts {
    call_date: String,
    reference: Option<String>,
    number: Option<String>,
}

/// By what a receipt is looked for.
enum Kind {
    Reference,
    Number,
}

impl Service {
    /// Staff delete a call by its name: nobody has the reference any more, or a restore lost it. It
    /// waits for the same as a deletion with a reference.
    pub(crate) fn delete_call(&self, id: &str, new: &Deletion) -> Outcome {
        name("by", &new.by, 128)?;
        name("reason", &new.reason, 1000)?;
        let mut store = self.store();
        let session = store.session(id)?;
        if session.removed {
            let copied = store.copy_stops();
            return Ok(json!({"second_copy": copied, "own_data": {"state": "removed"}}));
        }
        let now = store.act_time(self.clock.now());
        let kept = store.what_keeps(id, now)?;
        // If nobody can read it, it can be one.
        let has_other = session
            .parties
            .iter()
            .any(|line| store.has_yes_for_all(&session, line.place, now).unwrap_or(true));
        let acts = if kept.is_none() {
            store.deletions(std::slice::from_ref(&session.id))?
        } else if session.deleted && store.closed.is_none() {
            Vec::new()
        } else {
            let (session, recorder) = (session.id.clone(), store.recorder_of(id)?);
            vec![Act::Delete { session, blanks: Vec::new(), gone: false, recorder }]
        };
        let copied = if acts.is_empty() {
            store.copy_stops()
        } else {
            let act = json!({"by": new.by, "reason": new.reason});
            // What is gone is no call to which the text could belong.
            let about = kept.as_ref().map(|_| id);
            let ((), copied) =
                store.stop(now, &acts, |change| change.staff_act(&act, about, None))?;
            copied
        };
        let copied = if kept.is_none() { store.clear()? && copied } else { copied };
        let mut own_data = kept.map_or_else(|| json!({"state": "removed"}), |kept| kept.to_json());
        if has_other {
            own_data["all_calls"] = "still-agreed".into();
            own_data["withdraw"] = FOR_ALL_CALLS.into();
        }
        let mut answer = json!({"second_copy": copied, "own_data": own_data});
        add_unread(&store, &mut answer);
        Ok(answer)
    }

    /// Nothing of this conversation is removed until the hold ends. It changes no answer.
    pub(crate) fn hold(&self, id: &str, new: &Hold) -> Outcome {
        self.set_hold(id, &new.by, new.note.as_deref(), Some(new.reason))
    }

    /// The hold is over. What waited for that is removed at the next checkpoint.
    pub(crate) fn end_hold(&self, id: &str, new: &EndHold) -> Outcome {
        if new.reason == Some(HoldWord::TwoStories) {
            return self.end_stories(id, new);
        }
        if new.reason == Some(HoldWord::CanBeLost) {
            return self.end_lost(id, new);
        }
        self.set_hold(id, &new.by, new.note.as_deref(), None)
    }

    /// Staff have looked at a call of which there are two stories.
    fn end_stories(&self, id: &str, new: &EndHold) -> Outcome {
        name("by", &new.by, 128)?;
        new.note.as_ref().map_or(Ok(()), |note| name("note", note, 1000))?;
        let mut store = self.store();
        store.can_remove()?;
        let mut is_on = store.holds_recording(id, TWO_STORIES)?;
        if !is_on {
            store.session(id)?;
            let sql = "SELECT stories IS NOT NULL FROM session WHERE id = ?1";
            is_on = store.db().query_row(sql, [id], |row| row.get(0))?;
        }
        if !is_on {
            let text = "this conversation has no hold with the reason two-stories";
            return Err(Refusal::new(409, "not-held", text));
        }
        let act = Act::StoriesEnded { session: id.to_owned() };
        let ((), copied) = store.stop(self.clock.now(), &[act], |change| {
            change.staff_act(&json!({"by": new.by, "note": new.note}), Some(id), None)
        })?;
        Ok(json!({"held": store.is_held(id)?, "second_copy": copied}))
    }

    /// Staff have looked whether a call that was deleted has to be kept. Its data is gone, so only its
    /// recorder hears of it.
    fn end_lost(&self, id: &str, new: &EndHold) -> Outcome {
        name("by", &new.by, 128)?;
        new.note.as_ref().map_or(Ok(()), |note| name("note", note, 1000))?;
        let mut store = self.store();
        store.can_remove()?;
        let sql = "SELECT EXISTS (SELECT 1 FROM recording
            WHERE session = ?1 AND can_be_lost IS NOT NULL)";
        if !store.db().query_row(sql, [id], |row| row.get(0))? {
            let text = "this conversation has no hold with the reason can-be-lost";
            return Err(Refusal::new(409, "not-held", text));
        }
        let act = Act::HoldEnded { session: id.to_owned(), reason: new.reason };
        let ((), copied) = store.stop(self.clock.now(), &[act], |change| {
            change.staff_act(&json!({"by": new.by, "note": new.note}), Some(id), None)
        })?;
        Ok(json!({"held": store.is_held(id)?, "second_copy": copied}))
    }

    fn set_hold(
        &self,
        id: &str,
        by: &str,
        note: Option<&str>,
        reason: Option<HoldWord>,
    ) -> Outcome {
        name("by", by, 128)?;
        note.map_or(Ok(()), |note| name("note", note, 1000))?;
        let is_on = reason.is_some();
        if matches!(reason, Some(HoldWord::TwoStories | HoldWord::CanBeLost)) {
            let text = "reason: only a release sets a hold with this reason";
            return Err(Refusal::new(400, "bad-request", text));
        }
        let mut store = self.store();
        if !is_on {
            store.can_remove()?;
        }
        // Of a call that a restore has lost, the recording can still be on hold.
        let mut is_held = store.holds_recording(id, HOLD)?;
        if !is_held {
            if store.session(id)?.removed {
                let text = "the data of this conversation was removed already";
                return Err(Refusal::new(409, "removed", text));
            }
            let sql = "SELECT hold IS NOT NULL FROM session WHERE id = ?1";
            is_held = store.db().query_row(sql, [id], |row| row.get(0))?;
        }
        // The stop log can have the end of the one that is there.
        if is_held == is_on && !(is_on && store.closed.is_some()) {
            return Err(if is_on {
                Refusal::new(409, "held", "this conversation is on hold already")
            } else {
                Refusal::new(409, "not-held", "this conversation is not on hold")
            });
        }
        let (now, session) = (self.clock.now(), id.to_owned());
        let act = match reason {
            Some(reason) => Act::Hold { session, reason, since: Some(store.act_time(now)) },
            None => Act::HoldEnded { session, reason: None },
        };
        let ((), copied) = store.stop(now, &[act], |change| {
            change.staff_act(&json!({"by": by, "note": note}), Some(id), None)
        })?;
        Ok(json!({"held": is_on, "second_copy": copied}))
    }

    /// What is left of each yes of a deleted conversation, for the reference or the number of
    /// its line and the day. Without one of them nobody can find it.
    pub(crate) fn receipts(&self, asked: &FindReceipts) -> Outcome {
        let store = self.store();
        let (kind, value) = match (&asked.reference, &asked.number) {
            (Some(reference), None) => {
                let digits: String = reference.chars().filter(char::is_ascii_digit).collect();
                (Kind::Reference, base64url(&store.keys.search("reference", &[&digits])))
            }
            (None, Some(text)) => {
                (Kind::Number, super::confirm::search(&store.keys, &number(text)?))
            }
            _ => {
                let text = "it has call_date, and reference or number";
                return Err(Refusal::new(400, "bad-request", text));
            }
        };
        let day = day_from_text(&asked.call_date)
            .ok_or_else(|| Refusal::new(400, "bad-time", "call_date: this is no day"))?;
        // A call can be on another day where the caller is.
        let days = [day.saturating_sub(1) * DAY_MS, (day + 1) * DAY_MS];
        let sql = "SELECT t.salt, e.signed FROM receipt t JOIN session s ON s.id = t.session
            JOIN event e USING (seq) WHERE s.began BETWEEN ?1 AND ?2 ORDER BY t.seq";
        let mut statement = store.db().prepare(sql)?;
        let mut rows = statement.query(days)?;
        let (mut found, mut has_more) = (Vec::new(), false);
        while let Some(row) = rows.next()? {
            let (salt, signed): (Vec<u8>, String) = (row.get(0)?, row.get(1)?);
            let receipt = store
                .open_record(&signed)
                .ok_or_else(|| Error::new("a receipt was changed in the database"))?;
            let code = receipt_code(&salt, &value);
            let is_it = |one: &Value| {
                is_equal(one.as_str().unwrap_or_default().as_bytes(), code.as_bytes())
            };
            let is_found = match kind {
                Kind::Number => is_it(&receipt["number"]),
                Kind::Reference => {
                    receipt["references"].as_array().is_some_and(|all| all.iter().any(is_it))
                }
            };
            if is_found {
                if found.len() == MAX_RECEIPTS {
                    has_more = true;
                    break;
                }
                found.push(json!({"receipt": receipt, "signed": signed}));
            }
        }
        Ok(json!({"receipts": found, "more": has_more}))
    }

    /// Why a person cannot be erased now, if a conversation of theirs is on hold or there is an
    /// open dispute about them.
    pub(super) fn held_for(store: &Store, person: &str) -> Result<(), Refusal> {
        let Some(hold) = store.hold_of(person)? else { return Ok(()) };
        let hold = word(&hold);
        let text =
            format!("a conversation of this person is on hold, and nothing is erased: {hold}");
        Err(Refusal::new(409, "held", text))
    }
}
