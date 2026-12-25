// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The end of what is stored: a conversation whose deletion was asked for, and all that is
//! older than the rules say. What is on hold stays.

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};

use super::{Change, RECORD, Store, read_act, read_lines};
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

/// An open dispute about a conversation `s`, or about a record of it.
const OPEN_DISPUTE: &str = "EXISTS (SELECT 1 FROM dispute x WHERE x.closed IS NULL
    AND (x.session = s.id OR EXISTS (SELECT 1 FROM disputed d JOIN record r ON r.seq = d.record
        WHERE d.dispute = x.id AND (r.session = s.id OR r.origin = s.id))))";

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

fn day_text(ms: u64) -> String {
    to_text(ms).chars().take(10).collect()
}

/// What keeps the data of a conversation at `now`, if anything does.
fn what_keeps(db: &Connection, id: &str, now: u64) -> Result<Option<Kept>, Error> {
    let sql = format!(
        "SELECT s.hold, s.ended IS NULL AND s.began > ?2, {OPEN_DISPUTE} FROM session s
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

    /// The act that deletes a conversation. It takes all others about it out of the stop log.
    pub(crate) fn deletion(&self, id: &str) -> Result<Act, Refusal> {
        let mut blanks = Vec::new();
        for line in read_lines(&self.db, "WHERE act IS NOT NULL")? {
            if let Some(act) = read_act(&self.keys, &line)?
                && act.session() == Some(id)
            {
                blanks.push(line.number);
                blanks.extend(act.blanks());
            }
        }
        Ok(Act::Delete { session: id.to_owned(), blanks })
    }

    /// Overwrites what an act has removed, in both files. Returns whether the stop log has it
    /// no more.
    pub(crate) fn clear(&mut self) -> Result<bool, Refusal> {
        let is_done = self.rewrite_stops();
        self.truncate()?;
        Ok(is_done)
    }

    /// Does the deletions that had to wait, and removes what is older than the rules say.
    pub(crate) fn sweep(&mut self, now: u64, keep: Keep) -> Result<(), Refusal> {
        let sql = "SELECT id FROM session WHERE deleted AND NOT removed";
        let waiting: Vec<String> = {
            let mut statement = self.db.prepare(sql)?;
            statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?
        };
        let mut is_changed = false;
        for id in waiting {
            if self.what_keeps(&id, now)?.is_none() {
                let act = self.deletion(&id)?;
                self.stop(now, &[act], |_| Ok(()))?;
                is_changed = true;
            }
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
        Ok(())
    }

    /// The numbers of the acts from before `cut` that no restored database needs: whatever a
    /// copy from before them agreed to has ended since. An act about a contact or an erasure
    /// is never one of them.
    fn old_acts(&self, cut: u64) -> Result<Vec<u64>, Refusal> {
        let (mut old, mut maybe) = (Vec::new(), Vec::new());
        for line in read_lines(&self.db, "WHERE act IS NOT NULL")? {
            let Some(act) = read_act(&self.keys, &line)? else { continue };
            match act.time() {
                Some(time) if time > cut => break,
                // The acts are in the order of their time, and not each of them has one.
                Some(_) => {
                    maybe.push((line.number, act));
                    old.append(&mut maybe);
                }
                None => maybe.push((line.number, act)),
            }
        }
        let mut blanks = Vec::new();
        for (number, act) in old {
            if act.ages() && !self.is_needed(&act)? {
                blanks.push(number);
                blanks.extend(act.blanks());
            }
        }
        Ok(blanks)
    }

    /// Whether an act is about a conversation on hold, or opened a dispute that is still open.
    fn is_needed(&self, act: &Act) -> Result<bool, Refusal> {
        let (sql, id) = match act {
            Act::Dispute { id, .. } => {
                ("SELECT 1 FROM dispute WHERE id = ?1 AND closed IS NULL", Some(id.as_str()))
            }
            _ => ("SELECT 1 FROM session WHERE id = ?1 AND hold IS NOT NULL", act.session()),
        };
        Ok(self.db.query_row(sql, [id], |_| Ok(())).optional()?.is_some())
    }
}

impl Change<'_> {
    /// Nothing of a conversation is removed from now on, or with `None` it can be again.
    pub(super) fn hold(&mut self, id: &str, reason: Option<HoldWord>) -> Result<(), Refusal> {
        let kind = if reason.is_some() { "hold" } else { "hold-ended" };
        let seq = self.event(kind, &json!({"reason": reason}))?;
        let sql = "UPDATE session SET hold = ?2, hold_seq = ?3 WHERE id = ?1";
        self.db.execute(sql, params![id, reason.as_ref().map(word), seq])?;
        Ok(())
    }

    /// Marks a conversation as deleted, and removes its data if nothing keeps it.
    pub(super) fn delete(&mut self, id: &str) -> Result<(), Refusal> {
        self.db.execute("UPDATE session SET deleted = 1 WHERE id = ?1", [id])?;
        self.event("delete", &json!({}))?;
        self.touch(Some(id), None)?;
        if what_keeps(&self.db, id, self.now)?.is_none() {
            self.keep_receipts(id)?;
            self.remove_call(id)?;
            self.event("removed", &json!({}))?;
        }
        Ok(())
    }

    /// For each yes of a conversation what is left of it: which text it was for, the day, and
    /// codes with a salt over the reference and the number of the line. Whoever comes with one
    /// of these can still be told what was agreed to.
    fn keep_receipts(&mut self, id: &str) -> Result<(), Refusal> {
        type Found = (String, usize, Option<String>, Option<String>);
        let sql = "SELECT e.signed, p.place, p.number,
                (SELECT f.value FROM reference f WHERE f.session = p.session AND f.party = p.place)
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
        for (signed, place, number, reference) in found {
            // One that was changed in the database is no proof of anything.
            let Some(text) = self.signer.public().open(RECORD, &signed) else { continue };
            let Ok(record) = serde_json::from_str::<Value>(&text) else { continue };
            if record["answer"] != "given" || (number.is_none() && reference.is_none()) {
                continue;
            }
            let salt: [u8; 32] = random()?;
            let code = |value: Option<String>| value.map(|value| receipt_code(&salt, &value));
            let time = record["time"].as_u64().unwrap_or_default();
            let mut receipt = json!({
                "handle": random_name("rcp_")?,
                "day": day_text(time),
                "deleted": day_text(self.now),
                "number": code(number),
                "reference": code(reference),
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
            (is_all, ended) = self.age_records(cut)?;
        }
        if numbers + ended > 0 {
            self.event("aged", &json!({}))?;
        }
        Ok((is_all, numbers + ended > 0))
    }

    /// Removes each conversation whose last yes or no ended before `cut`, and each answer for
    /// all conversations of a person that did, if no conversation needs it.
    fn age_records(&mut self, cut: u64) -> Result<(bool, usize), Refusal> {
        let sql = format!(
            "SELECT s.id FROM session s WHERE s.hold IS NULL AND coalesce(s.ended, s.began) < ?1
                AND NOT EXISTS (SELECT 1 FROM record r JOIN event e USING (seq)
                    WHERE r.session = s.id
                        AND max(e.time, coalesce(e.body ->> '$.record.until', 0)) >= ?1)
                AND NOT EXISTS (SELECT 1 FROM receipt WHERE session = s.id AND ends >= ?1)
                AND NOT {OPEN_DISPUTE}
            ORDER BY s.began LIMIT {MAX_AT_ONCE}"
        );
        let calls: Vec<String> = {
            let mut statement = self.db.prepare(&sql)?;
            statement.query_map([cut], |row| row.get(0))?.collect::<Result<_, _>>()?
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
        let sql = "SELECT r.seq FROM record r JOIN event e USING (seq)
            WHERE r.session IS NULL AND coalesce(e.body ->> '$.record.until', e.time + ?2) < ?1
                AND NOT EXISTS (SELECT 1 FROM party p JOIN session s ON s.id = p.session
                    WHERE p.person = r.person AND s.began <= e.time)
                AND NOT EXISTS (SELECT 1 FROM disputed d JOIN dispute x ON x.id = d.dispute
                    WHERE d.record = r.seq AND x.closed IS NULL)";
        let records: Vec<u64> = {
            let mut statement = self.db.prepare(sql)?;
            let rows = statement.query_map([cut, MAX_DAYS * DAY_MS], |row| row.get(0))?;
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
        let is_free = "(session IS NULL
            OR session NOT IN (SELECT id FROM session WHERE hold IS NOT NULL))";
        for sql in [
            format!("DELETE FROM asked WHERE time < ?1 AND {is_free}"),
            format!(
                "DELETE FROM disputed WHERE dispute IN
                    (SELECT id FROM dispute WHERE closed < ?1 AND {is_free})"
            ),
            format!("DELETE FROM dispute WHERE closed < ?1 AND {is_free}"),
            "DELETE FROM contact WHERE ended < ?1".to_owned(),
            "DELETE FROM staff_act
                WHERE (SELECT time FROM event WHERE event.seq = staff_act.seq) < ?1
                    AND seq NOT IN (SELECT hold_seq FROM session WHERE hold IS NOT NULL)"
                .to_owned(),
        ] {
            others += self.db.execute(&sql, [cut])?;
        }
        Ok((calls.len() as u64 != MAX_AT_ONCE, calls.len() + records.len() + others))
    }
}

/// The code of a receipt over the reference or the number of a line, which are stored as
/// codes themselves.
pub(crate) fn receipt_code(salt: &[u8], value: &str) -> String {
    base64url(&mac(salt, &[value.as_bytes()]))
}
