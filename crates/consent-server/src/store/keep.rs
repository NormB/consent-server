// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The end of what is stored: a conversation whose deletion was asked for, and all that is
//! older than the rules say. What is on hold stays.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};

use super::{Change, RECORD, Store, see_acts};
use crate::Error;
use crate::clock::{day, to_text};
use crate::crypto::{base64url, mac, random, random_name};
use crate::error::Refusal;
use crate::model::{Act, DAY_MS, HoldWord, MAX_DAYS, from_word, word};
use crate::rules_file::Keep;

/// The most conversations that one change removes, so that nobody waits long for an answer.
const MAX_AT_ONCE: u64 = 1000;
/// How long the token of a signed number is remembered. It cannot be good any more long before.
pub(crate) const REMEMBERED_MS: u64 = 25 * 60 * 60 * 1000;

/// The conversations with an open dispute about them, or about a record of theirs.
const DISPUTED: &str = "(SELECT session FROM dispute WHERE closed IS NULL AND session IS NOT NULL
    UNION SELECT r.session FROM dispute x JOIN disputed d ON d.dispute = x.id
        JOIN record r ON r.seq = d.record WHERE x.closed IS NULL AND r.session IS NOT NULL
    UNION SELECT r.origin FROM dispute x JOIN disputed d ON d.dispute = x.id
        JOIN record r ON r.seq = d.record WHERE x.closed IS NULL AND r.origin IS NOT NULL)";
/// When the dispute `x` was opened, if it is about all that a person said and was done again after
/// a restore: then its entry in the journal is older. In every other case 0. With + the index on
/// the expression can be used.
pub(super) const OPENED: &str = "CASE WHEN x.session IS NULL THEN coalesce((
        SELECT x.time FROM event o WHERE o.time < x.time
            AND coalesce(o.body ->> '$.decision', o.body ->> '$.dispute') = +x.id), 0)
    ELSE 0 END";
/// When the last yes or no of the conversation `s` ended. After a restore a no has the time of the
/// copy in the journal, and its own in the record.
const LAST_END: &str = "max(coalesce(s.ended, s.began),
    coalesce((SELECT max(max(e.time, coalesce(e.body ->> '$.record.time', 0),
            coalesce(e.body ->> '$.record.until', 0)))
        FROM record r JOIN event e USING (seq) WHERE r.session = s.id), 0),
    coalesce((SELECT max(ends) FROM receipt WHERE session = s.id), 0))";
/// The conversations on hold, and the persons in them. An answer for all conversations of such a
/// person can be what one on hold rests on.
const HELD: &str = "(SELECT id FROM session WHERE hold IS NOT NULL)";
const HELD_PERSONS: &str = "(SELECT p.person FROM session h JOIN party p ON p.session = h.id
    WHERE h.hold IS NOT NULL AND p.person IS NOT NULL)";

/// Why the data of a conversation is still there after somebody asked for its deletion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kept {
    /// Somebody has to keep it, for this reason.
    Held(HoldWord),
    /// Whoever records it has to hear of the deletion first.
    NotOver,
}

impl Kept {
    /// For whoever asked for the deletion.
    pub(crate) fn to_json(&self) -> Value {
        match self {
            Self::Held(why) => json!({"state": "held", "why": why}),
            Self::NotOver => json!({"state": "later", "why": "not-over"}),
        }
    }
}

/// The start of the day of a time.
const fn day_start(ms: u64) -> u64 {
    day(ms) * DAY_MS
}

pub(super) fn day_text(ms: u64) -> String {
    to_text(ms).chars().take(10).collect()
}

/// What keeps the data of a conversation at `now`, if anything does.
fn what_keeps(db: &Connection, id: &str, now: u64) -> Result<Option<Kept>, Error> {
    let sql = format!(
        "SELECT s.hold, s.ended IS NULL AND s.began > ?2, s.id IN {DISPUTED} FROM session s
        WHERE s.id = ?1"
    );
    let found: Option<(Option<String>, bool, bool)> = db
        .query_row(&sql, params![id, now.saturating_sub(DAY_MS)], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    Ok(match found {
        Some((Some(hold), ..)) => Some(Kept::Held(from_word(&hold)?)),
        Some((_, _, true)) => Some(Kept::Held(HoldWord::Dispute)),
        Some((_, true, _)) => Some(Kept::NotOver),
        _ => None,
    })
}

impl Store {
    pub(crate) fn what_keeps(&self, id: &str, now: u64) -> Result<Option<Kept>, Refusal> {
        Ok(what_keeps(&self.db, id, now)?)
    }

    /// Why nothing about a person can go: one of their conversations is on hold, or there is an
    /// open dispute about one or about all of them.
    pub(crate) fn hold_of(&self, person: &str) -> Result<Option<HoldWord>, Refusal> {
        let sql = format!(
            "SELECT s.hold FROM session s JOIN party p ON p.session = s.id
                WHERE p.person = ?1 AND s.hold IS NOT NULL
            UNION ALL SELECT 'dispute' FROM party WHERE person = ?1 AND session IN {DISPUTED}
            UNION ALL SELECT 'dispute' FROM dispute WHERE person = ?1 AND closed IS NULL LIMIT 1"
        );
        let hold: Option<String> =
            self.db.query_row(&sql, [person], |row| row.get(0)).optional()?;
        Ok(hold.map(|hold| from_word(&hold)).transpose()?)
    }

    /// The acts that delete these conversations. They take the others about them out of the stop
    /// log, which is read once for all. Two kinds stay, because a copy of the database can need
    /// them: the end of a hold, and a dispute of a person, which also reaches what was agreed to
    /// for other calls.
    pub(crate) fn deletions(&self, ids: &[String]) -> Result<Vec<Act>, Refusal> {
        let mut found: HashMap<&str, Vec<u64>> =
            ids.iter().map(|id| (id.as_str(), Vec::new())).collect();
        see_acts(&self.db, &self.keys, |number, act| {
            let stays = matches!(act, Act::HoldEnded { .. } | Act::Dispute { person: Some(_), .. });
            if !stays && let Some(blanks) = act.session().and_then(|id| found.get_mut(id)) {
                blanks.push(number);
                blanks.extend(act.blanks());
            }
            true
        })?;
        let deletion = |id: &String| Act::Delete {
            session: id.clone(),
            blanks: found.remove(id.as_str()).unwrap_or_default(),
            gone: true,
        };
        Ok(ids.iter().map(deletion).collect())
    }

    /// Overwrites what an act has removed, in both files. Returns whether the stop log has it
    /// no more.
    pub(crate) fn clear(&mut self) -> Result<bool, Refusal> {
        let is_done = self.rewrite_stops();
        self.truncate()?;
        Ok(is_done)
    }

    /// The conversations whose deletion was asked for and that nothing keeps, as
    /// [`what_keeps`] judges it.
    fn waiting(&self, now: u64) -> Result<Vec<String>, Refusal> {
        let sql = format!(
            "SELECT s.id FROM session s WHERE s.deleted AND NOT s.removed AND s.hold IS NULL
                AND NOT (s.ended IS NULL AND s.began > ?1) AND s.id NOT IN {DISPUTED}
            ORDER BY s.id LIMIT {MAX_AT_ONCE}"
        );
        let mut statement = self.db.prepare(&sql)?;
        let ids = statement.query_map([now.saturating_sub(DAY_MS)], |row| row.get(0))?;
        Ok(ids.collect::<Result<_, _>>()?)
    }

    /// Does deletions, together if that is possible. If one cannot be done, the others are, and
    /// the error is that of the first one.
    fn delete_all(&mut self, now: u64, acts: &[Act]) -> Result<(), Refusal> {
        let Err(error) = self.stop(now, acts, |_| Ok(())) else { return Ok(()) };
        if self.failed || acts.len() == 1 {
            return Err(error);
        }
        let (one, other) = acts.split_at(acts.len() / 2);
        self.delete_all(now, one).and(self.delete_all(now, other))
    }

    /// Does the deletions that had to wait, and removes what is older than the rules say: a part
    /// of it if it is much, and the next call goes on. Until then a conversation that was to be
    /// deleted has that as its answer, and what is too old has no yes.
    pub(crate) fn sweep(&mut self, now: u64, keep: Keep) -> Result<(), Refusal> {
        let waiting = self.waiting(now)?;
        let mut is_changed = !waiting.is_empty();
        let deleted = if is_changed {
            let acts = self.deletions(&waiting)?;
            self.delete_all(now, &acts)
        } else {
            Ok(())
        };
        let sql = "SELECT EXISTS (SELECT 1 FROM session
            WHERE recorder = '' AND coalesce(ended, began) < ?1)
            OR EXISTS (SELECT 1 FROM asked WHERE session IS NULL AND time < ?1)";
        if self.db.query_row(sql, [now.saturating_sub(DAY_MS)], |row| row.get(0))? {
            self.change(now, |change| change.end_day())?;
            is_changed = true;
        }
        if keep != Keep::default() && self.swept != Some((day(now), keep)) {
            let mut acts = Vec::new();
            if let Some(days) = keep.record_days {
                let blanks = self.old_acts(now.saturating_sub((MAX_DAYS + days) * DAY_MS))?;
                if !blanks.is_empty() {
                    acts.push(Act::Aged { blanks });
                }
            }
            let ((is_all, has_removed), _) = self.stop(now, &acts, |change| change.age(keep))?;
            is_changed |= has_removed || !acts.is_empty();
            if is_all {
                self.swept = Some((day(now), keep));
            }
        }
        if is_changed {
            self.clear()?;
        }
        deleted
    }

    /// The numbers of the acts from before `cut` that no restored database needs: whatever a
    /// copy from before them agreed to has ended since. An act about a contact or an erasure
    /// is never one of them.
    fn old_acts(&self, cut: u64) -> Result<Vec<u64>, Refusal> {
        let (mut old, mut maybe) = (Vec::new(), Vec::new());
        see_acts(&self.db, &self.keys, |number, act| {
            // The acts are in the order of their time, and not each of them has one.
            let time = act.time();
            if time.is_some_and(|time| time > cut) {
                return false;
            }
            maybe.push((number, act));
            if time.is_some() {
                old.append(&mut maybe);
            }
            true
        })?;
        let mut blanks = Vec::new();
        for (number, act) in old {
            if act.ages() && !self.is_needed(&act)? {
                blanks.push(number);
                blanks.extend(act.blanks());
            }
        }
        Ok(blanks)
    }

    /// Whether an act is about a conversation on hold or a person in one, or opened a dispute that
    /// is still there. A closed one goes before its act, unless a hold keeps it.
    fn is_needed(&self, act: &Act) -> Result<bool, Refusal> {
        let dispute = if let Act::Dispute { id, .. } = act { Some(id) } else { None };
        let sql = "SELECT EXISTS (SELECT 1 FROM dispute WHERE id = ?1)
            OR EXISTS (SELECT 1 FROM session WHERE id = ?2 AND hold IS NOT NULL)
            OR EXISTS (SELECT 1 FROM party p JOIN session s ON s.id = p.session
                WHERE p.person = ?3 AND s.hold IS NOT NULL)";
        let values = params![dispute, act.session(), act.person()];
        Ok(self.db.prepare_cached(sql)?.query_row(values, |row| row.get(0))?)
    }
}

impl Change<'_> {
    /// Nothing of a conversation is removed from now on, or with `None` it can be again.
    pub(super) fn hold(&mut self, id: &str, reason: Option<HoldWord>) -> Result<(), Refusal> {
        let kind = if reason.is_some() { "hold" } else { "hold-ended" };
        self.event(kind, &json!({"reason": reason}))?;
        let sql = "UPDATE session SET hold = ?2 WHERE id = ?1";
        self.db.execute(sql, params![id, reason.as_ref().map(word)])?;
        Ok(())
    }

    /// Marks a conversation as deleted, and removes its data if nothing keeps it. If it was `gone`
    /// when the act was done first, the call was over, also if an older copy does not know that.
    /// There what comes later in the stop log would find the data, and could keep it.
    pub(super) fn delete(&mut self, id: &str, gone: bool) -> Result<(), Refusal> {
        self.db.execute("UPDATE session SET deleted = 1 WHERE id = ?1", [id])?;
        self.event("delete", &json!({}))?;
        self.touch(Some(id), None)?;
        let kept = what_keeps(&self.db, id, self.now)?;
        if kept.is_none_or(|kept| gone && kept == Kept::NotOver) {
            self.keep_receipts(id)?;
            self.remove_call(id)?;
            self.event("removed", &json!({}))?;
        }
        Ok(())
    }

    /// For each yes of a conversation what is left of it: which text it was for, the day, and
    /// codes with a salt over each reference and the number of the line. Whoever comes with one
    /// of these can still be told what was agreed to.
    fn keep_receipts(&mut self, id: &str) -> Result<(), Refusal> {
        type Found = (String, usize, Option<String>, String);
        // Each answer of a line has given it another reference, and any of them can come.
        let sql = "SELECT e.signed, p.place, p.number,
                (SELECT json_group_array(f.value) FROM reference f
                    WHERE f.session = p.session AND f.party = p.place)
            FROM record r JOIN event e USING (seq) JOIN party p ON p.session = r.session
                AND p.place = coalesce(r.party, (SELECT min(o.place) FROM party o
                    WHERE o.session = r.session AND o.person = r.person))
            WHERE r.session = ?1 AND NOT r.void AND e.signed IS NOT NULL ORDER BY r.seq";
        let found: Vec<Found> = {
            let mut statement = self.db.prepare(sql)?;
            let rows = statement
                .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (signed, place, number, references) in found {
            // One that was changed in the database is no proof of anything.
            let Some(text) = self.signer.public().open(RECORD, &signed) else { continue };
            let Ok(record) = serde_json::from_str::<Value>(&text) else { continue };
            let references: Vec<String> = serde_json::from_str(&references).unwrap_or_default();
            if record["answer"] != "given" || (number.is_none() && references.is_empty()) {
                continue;
            }
            let salt: [u8; 32] = random()?;
            let code = |value: String| receipt_code(&salt, &value);
            let time = record["time"].as_u64().unwrap_or_default();
            let mut receipt = json!({
                "handle": random_name("rcp_")?,
                "day": day_text(time),
                "deleted": day_text(self.now),
                "number": number.map(code),
                "references": references.into_iter().map(code).collect::<Vec<_>>(),
            });
            for name in [
                "about",
                "purpose",
                "recipient",
                "answer",
                "detail",
                "prompt",
                "by",
                "level",
                "test",
            ] {
                if let Some(value) = record.get(name) {
                    receipt[name] = value.clone();
                }
            }
            let signed = self.signer.sign(RECORD, &receipt.to_string())?;
            let event = json!({"event": "receipt", "time": self.now, "record": receipt});
            let seq = self.open_event(&event, Some(&signed))?;
            let ends = record["until"].as_u64().unwrap_or_default().max(self.now);
            let sql = "INSERT INTO receipt (seq, session, party, salt, ends)
                VALUES (?1, ?2, ?3, ?4, ?5)";
            self.db.execute(sql, params![seq, id, place, salt, ends])?;
        }
        Ok(())
    }

    /// Removes what is stored about a conversation. What is left is its random name, the day,
    /// the codes of its references and who was told yes, so that every later question gets a
    /// no and a second request finds it.
    fn remove_call(&mut self, id: &str) -> Result<(), Refusal> {
        let sql = "SELECT began, ended FROM session WHERE id = ?1";
        let (began, ended): (u64, Option<u64>) =
            self.db.query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        // What was found about a yes for all conversations stays if one on hold can rest on that.
        let sql = format!(
            "UPDATE dispute SET session = NULL WHERE session = ?1 AND person IN {HELD_PERSONS}"
        );
        self.db.execute(&sql, [id])?;
        // Whoever was asked can still say for a day that it was not them. Then that is about all
        // that is in their name.
        let sql = "UPDATE asked SET session = NULL, party = 0, items = '[]', secret = '',
                state = 'notice'
            WHERE session = ?1 AND time > ?2 AND state != 'no'";
        self.db.execute(sql, params![id, self.now.saturating_sub(DAY_MS)])?;
        for sql in [
            "UPDATE event SET salt = NULL, body = NULL, signed = NULL,
                    time = time - time % 86400000
                WHERE seq IN (SELECT seq FROM record WHERE session = ?1)",
            // What they name is gone, and their time is that of the call. With + the index
            // on this expression can be used.
            "UPDATE event SET salt = NULL, body = NULL, signed = NULL,
                    time = time - time % 86400000
                WHERE coalesce(body ->> '$.decision', body ->> '$.dispute') IN
                    (SELECT +id FROM decision WHERE session = ?1
                        UNION ALL SELECT +id FROM dispute WHERE session = ?1)",
            "DELETE FROM basis WHERE record IN (SELECT seq FROM record WHERE session = ?1)
                OR decision IN (SELECT id FROM decision WHERE session = ?1)",
            "DELETE FROM disputed WHERE record IN (SELECT seq FROM record WHERE session = ?1)
                OR dispute IN (SELECT id FROM dispute WHERE session = ?1)",
            "DELETE FROM dispute WHERE session = ?1",
            "DELETE FROM objection WHERE session = ?1",
            "UPDATE staff_act SET session = NULL WHERE session = ?1",
            "DELETE FROM record WHERE session = ?1",
            // A yes for all calls stays, and says no more in which one it was given.
            "UPDATE record SET origin = NULL WHERE origin = ?1",
            "DELETE FROM asked WHERE session = ?1",
            "UPDATE token SET session = '' WHERE session = ?1",
            "DELETE FROM party WHERE session = ?1",
            "UPDATE decision SET time = time - time % 86400000,
                    ended = ended - ended % 86400000 WHERE session = ?1",
        ] {
            self.db.execute(sql, [id])?;
        }
        let sql = "UPDATE session SET began = ?2, ended = ?3, recorder = NULL, calls = NULL,
            aged = 1, removed = 1 WHERE id = ?1";
        self.db.execute(sql, params![id, day_start(began), day_start(ended.unwrap_or(began))])?;
        Ok(())
    }

    /// Removes what is older than the rules say. Returns whether that was all of it, and
    /// whether there was anything.
    fn age(&mut self, keep: Keep) -> Result<(bool, bool), Refusal> {
        let cut = |days: u64| self.now.saturating_sub(days * DAY_MS);
        let (calls, records) = (keep.call_days.map(cut), keep.record_days.map(cut));
        let sql = "DELETE FROM token WHERE time < ?1 AND NOT replayed";
        self.db.execute(sql, [self.now.saturating_sub(REMEMBERED_MS)])?;
        let mut numbers = 0;
        if let Some(cut) = calls {
            let old = "hold IS NULL AND coalesce(ended, began) < ?1";
            let sql = format!("UPDATE session SET calls = NULL, aged = 1 WHERE NOT aged AND {old}");
            numbers = self.db.execute(&sql, [cut])?;
            let sql = format!(
                "UPDATE party SET number = NULL, signed = NULL, token = NULL
                WHERE coalesce(number, signed, token) IS NOT NULL
                    AND session IN (SELECT id FROM session WHERE {old})"
            );
            numbers += self.db.execute(&sql, [cut])?;
        }
        let (mut is_all, mut ended) = (true, 0);
        if let Some(cut) = records {
            (is_all, ended) = self.age_records(cut, self.now - cut)?;
        }
        if numbers + ended > 0 {
            self.event("aged", &json!({}))?;
        }
        Ok((is_all, numbers + ended > 0))
    }

    /// Removes each conversation whose last yes or no ended before `cut`, and each answer for
    /// all conversations of a person that did, if no conversation needs it. After a restore a
    /// dispute about all that a person said keeps none that was older than `age` when it was
    /// opened: that was gone then, and is only there again in the copy.
    fn age_records(&mut self, cut: u64, age: u64) -> Result<(bool, usize), Refusal> {
        let disputes = format!(
            "SELECT session AS reached, 0 AS opened FROM dispute WHERE closed IS NULL
            UNION ALL SELECT r.session, {OPENED} FROM dispute x JOIN disputed d ON d.dispute = x.id
                JOIN record r ON r.seq = d.record WHERE x.closed IS NULL
            UNION ALL SELECT r.origin, {OPENED} FROM dispute x JOIN disputed d ON d.dispute = x.id
                JOIN record r ON r.seq = d.record WHERE x.closed IS NULL"
        );
        let sql = format!(
            "SELECT s.id FROM session s WHERE s.hold IS NULL AND coalesce(s.ended, s.began) < ?1
                AND {LAST_END} < ?1
                AND (s.id NOT IN {DISPUTED} OR NOT EXISTS (SELECT 1 FROM ({disputes}) x
                    WHERE x.reached = s.id AND {LAST_END} >= x.opened - ?2))
            ORDER BY s.began LIMIT {MAX_AT_ONCE}"
        );
        let calls: Vec<String> = {
            let mut statement = self.db.prepare(&sql)?;
            statement.query_map([cut, age], |row| row.get(0))?.collect::<Result<_, _>>()?
        };
        for id in &calls {
            self.remove_call(id)?;
            for sql in [
                "UPDATE event SET salt = NULL, body = NULL, signed = NULL,
                        time = time - time % 86400000
                    WHERE seq IN (SELECT seq FROM receipt WHERE session = ?1)",
                "DELETE FROM receipt WHERE session = ?1",
                "DELETE FROM reference WHERE session = ?1",
                "DELETE FROM decision WHERE session = ?1",
                "DELETE FROM session WHERE id = ?1",
            ] {
                self.db.execute(sql, [id])?;
            }
        }
        // A no for all conversations has reached every yes from before it, and none of these
        // lives longer than MAX_DAYS.
        let sql = format!(
            "SELECT r.seq FROM record r JOIN event e USING (seq)
            WHERE r.session IS NULL AND coalesce(e.body ->> '$.record.until', e.time + ?2) < ?1
                AND NOT EXISTS (SELECT 1 FROM party p JOIN session s ON s.id = p.session
                    WHERE p.person = r.person AND (s.began <= e.time OR s.hold IS NOT NULL))
                AND NOT EXISTS (SELECT 1 FROM disputed d JOIN dispute x ON x.id = d.dispute
                    WHERE d.record = r.seq AND x.closed IS NULL
                        AND coalesce(e.body ->> '$.record.until', e.time + ?2) >= {OPENED} - ?3)
            LIMIT {MAX_AT_ONCE}"
        );
        let records: Vec<u64> = {
            let mut statement = self.db.prepare(&sql)?;
            let rows = statement.query_map([cut, MAX_DAYS * DAY_MS, age], |row| row.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        for seq in &records {
            for sql in [
                "UPDATE event SET salt = NULL, body = NULL, signed = NULL,
                    time = time - time % 86400000 WHERE seq = ?1",
                "DELETE FROM basis WHERE record = ?1",
                "DELETE FROM disputed WHERE record = ?1",
                "DELETE FROM record WHERE seq = ?1",
            ] {
                self.db.execute(sql, [seq])?;
            }
        }
        let mut others = 0;
        let is_free = format!(
            "(session IS NULL OR session NOT IN {HELD})
                AND (person IS NULL OR person NOT IN {HELD_PERSONS})"
        );
        let is_closed = format!(
            "closed < ?1 AND {is_free} AND id NOT IN (SELECT d.dispute FROM disputed d
                JOIN record r ON r.seq = d.record WHERE r.session IN {HELD} OR r.origin IN {HELD})"
        );
        for sql in [
            format!("DELETE FROM asked WHERE time < ?1 AND {is_free}"),
            format!(
                "UPDATE event SET salt = NULL, body = NULL, signed = NULL
                WHERE coalesce(body ->> '$.decision', body ->> '$.dispute') IN
                    (SELECT +id FROM dispute WHERE {is_closed})"
            ),
            format!(
                "DELETE FROM disputed WHERE dispute IN (SELECT id FROM dispute WHERE {is_closed})"
            ),
            format!("DELETE FROM dispute WHERE {is_closed}"),
            format!("DELETE FROM contact WHERE ended < ?1 AND person NOT IN {HELD_PERSONS}"),
            format!(
                "DELETE FROM staff_act WHERE {is_free}
                    AND (SELECT time FROM event WHERE event.seq = staff_act.seq) < ?1"
            ),
        ] {
            others += self.db.execute(&sql, [cut])?;
        }
        let is_all = calls.len().max(records.len()) as u64 != MAX_AT_ONCE;
        Ok((is_all, calls.len() + records.len() + others))
    }
}

/// The code of a receipt over the reference or the number of a line, which are stored as
/// codes themselves.
pub(crate) fn receipt_code(salt: &[u8], value: &str) -> String {
    base64url(&mac(salt, &[value.as_bytes()]))
}
