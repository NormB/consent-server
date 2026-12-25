// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What has to stay, and what is left of a yes after a deletion.

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Outcome, Service, name, number};
use crate::Error;
use crate::clock::day_from_text;
use crate::crypto::{base64url, is_equal};
use crate::error::Refusal;
use crate::model::{Act, DAY_MS, HoldWord, word};
use crate::store::{Store, receipt_code};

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
    note: Option<String>,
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
    /// Nothing of this conversation is removed until the hold ends. It changes no answer.
    pub(crate) fn hold(&self, id: &str, new: &Hold) -> Outcome {
        let act = Act::Hold { session: id.to_owned(), reason: new.reason };
        self.set_hold(id, &new.by, new.note.as_deref(), act)
    }

    /// The hold is over. What waited for that is removed at the next checkpoint.
    pub(crate) fn end_hold(&self, id: &str, new: &EndHold) -> Outcome {
        let act = Act::HoldEnded { session: id.to_owned() };
        self.set_hold(id, &new.by, new.note.as_deref(), act)
    }

    fn set_hold(&self, id: &str, by: &str, note: Option<&str>, act: Act) -> Outcome {
        name("by", by, 128)?;
        note.map_or(Ok(()), |note| name("note", note, 1000))?;
        let is_on = matches!(act, Act::Hold { .. });
        let mut store = self.store();
        if store.session(id)?.removed {
            let text = "the data of this conversation was removed already";
            return Err(Refusal::new(409, "removed", text));
        }
        let sql = "SELECT hold IS NOT NULL FROM session WHERE id = ?1";
        let is_held: bool = store.db().query_row(sql, [id], |row| row.get(0))?;
        if is_held == is_on {
            return Err(if is_on {
                Refusal::new(409, "held", "this conversation is on hold already")
            } else {
                Refusal::new(409, "not-held", "this conversation is not on hold")
            });
        }
        let ((), copied) = store.stop(self.clock.now(), &[act], |change| {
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
