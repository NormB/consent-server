// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The end of what is stored: a conversation whose deletion was asked for, and all that is
//! older than the rules say. What is on hold stays.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};

use super::merge::filed_of;
use super::{Change, LostPart, RECORD, Session, Store, heard_of, unknown_session};
use crate::Error;
use crate::clock::{day, to_text};
use crate::crypto::{base64url, mac, random, random_name};
use crate::error::Refusal;
use crate::model::{Act, DAY_MS, DoneWord, HoldWord, MAX_DAYS, from_word, word};
use crate::place::Place;
use crate::rules_file::Keep;

/// Why a recording is held whose call is not here, as bits: a hold, two stories, or an open dispute.
pub(crate) const HOLD: u8 = 1;
pub(crate) const TWO_STORIES: u8 = 2;
const DISPUTE: u8 = 4;
/// Whether an open dispute can be about a call `r.session` that is not here: about this call, or about all
/// calls of somebody, and nobody knows whether they were in it.
const CAN_BE_DISPUTED: &str = "EXISTS (SELECT 1 FROM dispute x WHERE x.closed IS NULL
    AND (x.session IS NULL OR x.session = r.session))";
/// A recording of which its recorder has not done all.
pub(super) const WAITS: &str = "(confirmed IS NULL OR erased)";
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
/// copy in the journal, and its own in the record. One in the place of a yes for less is in no other
/// copy, so it makes the conversation no younger. What that yes does, the conversation itself has.
const LAST_END: &str = "max(coalesce(s.ended, s.began), s.ends,
    coalesce((SELECT max(max(e.time, coalesce(e.body ->> '$.record.time', 0),
            coalesce(e.body ->> '$.record.until', 0)))
        FROM record r JOIN event e USING (seq) WHERE r.session = s.id
            AND coalesce(e.body ->> '$.record.by', '') NOT IN ('name-removed', 'cut-down')), 0),
    coalesce((SELECT max(ends) FROM receipt WHERE session = s.id), 0))";
/// Whether the conversation `s` is one of these. Each answer asks for it, so it reads only what is
/// stored of this one.
pub(super) const IS_DISPUTED: &str = "(
    EXISTS (SELECT 1 FROM dispute WHERE closed IS NULL AND session = s.id)
    OR EXISTS (SELECT 1 FROM record r JOIN disputed d ON d.record = r.seq
        JOIN dispute x ON x.id = d.dispute WHERE r.session = s.id AND x.closed IS NULL)
    OR EXISTS (SELECT 1 FROM record r JOIN disputed d ON d.record = r.seq
        JOIN dispute x ON x.id = d.dispute WHERE r.origin = s.id AND x.closed IS NULL))";
/// The conversations on hold, and the persons in them. An answer for all conversations of such a
/// person can be what one on hold rests on.
const HELD: &str = "(SELECT id FROM session WHERE hold IS NOT NULL
    UNION ALL SELECT id FROM session WHERE stories IS NOT NULL)";
const HELD_PERSONS: &str = "(SELECT p.person FROM session h JOIN party p ON p.session = h.id
    WHERE coalesce(h.hold, h.stories) IS NOT NULL AND p.person IS NOT NULL)";

/// How long a confirmed deletion of a recording stays in any case.
const LEAST_DAYS: u64 = 90;

/// Why the data of a conversation is still there after somebody asked for its deletion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Kept {
    /// Somebody has to keep it, for this reason.
    Held(HoldWord),
    /// Whoever records it has to hear of the deletion first.
    NotOver,
    /// The server is closed, and the stop log can have what has to be done before.
    Closed,
}

impl Kept {
    /// For whoever asked for the deletion.
    pub(crate) fn to_json(&self) -> Value {
        match self {
            Self::Held(why) => json!({"state": "held", "why": why}),
            Self::NotOver => json!({"state": "later", "why": "not-over"}),
            Self::Closed => json!({"state": "later", "why": "closed"}),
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

/// Whether anything keeps the conversation with this id, or its recording. All that says `held` asks
/// this.
fn held(id: &str) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM session s WHERE s.id = {id}
                AND (coalesce(s.hold, s.stories) IS NOT NULL OR {IS_DISPUTED}))
            OR EXISTS (SELECT 1 FROM recording h WHERE h.session = {id}
                AND (h.held != 0 OR h.can_be_lost IS NOT NULL)))"
    )
}

/// What its recorder has to do, or staff if nobody knows who recorded it. Of a call on hold nothing goes.
pub(crate) fn unconfirmed() -> String {
    let held = held("recording.session");
    format!("((deleted AND confirmed IS NULL) OR erased) AND NOT {held}")
}

/// What keeps the data of a conversation at `now`, if anything does.
fn what_keeps(db: &Connection, id: &str, now: u64) -> Result<Option<Kept>, Error> {
    let sql = format!(
        "SELECT coalesce(s.hold, iif(s.stories IS NULL, NULL, 'two-stories')), s.ended IS NULL AND s.began > ?2, {IS_DISPUTED} FROM session s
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
        let kept = what_keeps(&self.db, id, now)?;
        Ok(kept.or_else(|| self.closed.is_some().then_some(Kept::Closed)))
    }

    /// Whether a hold or an open dispute keeps the data of a conversation. That does not depend on
    /// the time.
    pub(crate) fn is_held(&self, id: &str) -> Result<bool, Error> {
        let sql = format!("SELECT {}", held("?1"));
        Ok(self.db.prepare_cached(&sql)?.query_row([id], |row| row.get(0))?)
    }

    /// Whether the recording of this call is held for this reason, a bit, and the call is not here.
    pub(crate) fn holds_recording(&self, id: &str, bit: u8) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM recording WHERE session = ?1 AND held & ?2)";
        Ok(self.db.prepare_cached(sql)?.query_row(params![id, bit], |row| row.get(0))?)
    }

    /// Why nothing about a person can go: one of their conversations is on hold, or there is an
    /// open dispute about one or about all of them.
    pub(crate) fn hold_of(&self, person: &str) -> Result<Option<HoldWord>, Refusal> {
        let sql = format!(
            "SELECT coalesce(s.hold, 'two-stories') FROM session s JOIN party p ON p.session = s.id
                WHERE p.person = ?1 AND coalesce(s.hold, s.stories) IS NOT NULL
            UNION ALL SELECT 'dispute' FROM party WHERE person = ?1 AND session IN {DISPUTED}
            UNION ALL SELECT 'dispute' FROM dispute WHERE person = ?1 AND closed IS NULL LIMIT 1"
        );
        let hold: Option<String> =
            self.db.query_row(&sql, [person], |row| row.get(0)).optional()?;
        Ok(hold.map(|hold| from_word(&hold)).transpose()?)
    }

    /// The acts that delete these conversations. They take the others about them out of the stop
    /// log, which is read once for all.
    pub(crate) fn deletions(&self, ids: &[String]) -> Result<Vec<Act>, Refusal> {
        let mut found: HashMap<&str, Vec<u64>> =
            ids.iter().map(|id| (id.as_str(), Vec::new())).collect();
        self.see_acts(|number, act| {
            if let Some(blanks) = act.session().and_then(|id| found.get_mut(id))
                && act.session().is_some_and(|id| act.goes_with(id))
            {
                blanks.push(number);
                blanks.extend(act.blanks());
            }
            true
        })?;
        let deletion = |id: &String| -> Result<Act, Refusal> {
            let blanks = found.remove(id.as_str()).unwrap_or_default();
            let recorder = self.recorder_of(id)?;
            Ok(Act::Delete { session: id.clone(), blanks, gone: true, recorder })
        };
        ids.iter().map(deletion).collect()
    }

    /// A hold for each call whose recording can still be there and whose data went after the first act
    /// which is lost, or is still here: that act can have been a hold of it. Only a call whose data is
    /// gone gets no hold any more. One of which a person was erased is there, so it can get one at any
    /// time. Staff end it like any other one.
    pub(super) fn can_be_held(&self, lost: &LostPart) -> Result<Vec<Act>, Error> {
        let mut gone: HashMap<String, Option<u64>> = HashMap::new();
        self.see_acts(|number, act| {
            if let Act::Delete { session, blanks, gone: is_gone, .. } = act {
                let first = gone.entry(session).or_default();
                // The other ones wait for something, such as the end of the call.
                if is_gone || !blanks.is_empty() {
                    first.get_or_insert(number);
                }
            }
            true
        })?;
        let sql = "SELECT session, deleted FROM recording
            WHERE ((deleted AND confirmed IS NULL) OR erased) AND can_be_lost IS NULL ORDER BY session";
        let mut statement = self.db.prepare(sql)?;
        let calls: Vec<(String, bool)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?;
        // The deletion that the stop log no longer has can only be one that was here.
        let is_after = |call: &String| match gone.get(call) {
            Some(number) => number.is_none_or(|number| number >= lost.first),
            None => lost.is_here,
        };
        let hold = |session| {
            let (reason, since) = (HoldWord::CanBeLost, Some(lost.since));
            Act::Hold { session, reason, since }
        };
        let can_be = calls.into_iter().filter(|(call, deleted)| !deleted || is_after(call));
        Ok(can_be.map(|(call, _)| hold(call)).collect())
    }

    /// The program that records this conversation, also when its data is gone.
    pub(crate) fn recorder_of(&self, id: &str) -> Result<Option<String>, Error> {
        recorder_of(&self.db, id)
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
            "SELECT s.id FROM session s WHERE s.deleted AND NOT s.removed AND coalesce(s.hold, s.stories) IS NULL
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
            WHERE codes_only AND coalesce(ended, began) < ?1)
            OR EXISTS (SELECT 1 FROM asked WHERE session IS NULL AND time < ?1)
            OR EXISTS (SELECT 1 FROM session WHERE key IS NOT NULL AND began < ?1)";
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
    /// is never one of them. An act is old only if the journal proves it: what came from another one, or
    /// from before format 5, waits for an act that was filed here after it and is old.
    pub(super) fn old_acts(&self, cut: u64) -> Result<Vec<u64>, Refusal> {
        let (mut old, mut maybe) = (Vec::new(), Vec::new());
        let mut wrong = None;
        self.see_acts(|number, act| {
            if act.time().is_some_and(|time| time > cut) {
                return false;
            }
            let filed = match self.filed_at(number) {
                Ok(filed) => filed,
                Err(error) => {
                    wrong = Some(error);
                    return false;
                }
            };
            maybe.push((number, act));
            // Each act is filed after those before it. What it says of its time proves nothing: that of a
            // no can be from long before.
            if filed.is_some_and(|time| time <= cut) {
                old.append(&mut maybe);
            }
            filed.is_none_or(|time| time <= cut)
        })?;
        if let Some(error) = wrong {
            return Err(error.into());
        }
        let mut blanks = Vec::new();
        let open = if old.is_empty() { Open::default() } else { self.open_in_log()? };
        for (number, act) in old {
            if act.ages() && !open.needs(&act) && !self.is_needed(&act)? {
                blanks.push(number);
                blanks.extend(act.blanks());
            }
        }
        Ok(blanks)
    }

    /// When this act was filed here, if the journal of this database has the place that it says.
    pub(super) fn filed_at(&self, number: u64) -> Result<Option<u64>, Error> {
        let sql = "SELECT act FROM stop WHERE number = ?1";
        let act: Option<Vec<u8>> =
            self.db.prepare_cached(sql)?.query_row([number], |row| row.get(0))?;
        let Some(place) = act.and_then(|act| filed_of(&self.keys, &act)) else { return Ok(None) };
        let Some(entry) = place.find(&self.db)? else { return Ok(None) };
        let sql = "SELECT time FROM event WHERE seq = ?1";
        Ok(self.db.prepare_cached(sql)?.query_row([entry], |row| row.get(0)).optional()?)
    }

    /// The holds and disputes that have no end in the stop log. This database can be a copy that does
    /// not know the call, and the next one can have it again.
    fn open_in_log(&self) -> Result<Open, Refusal> {
        let mut open = Open::default();
        self.see_acts(|_, act| {
            match act {
                Act::Hold { session, reason, .. } => {
                    _ = open.holds.insert((session, reason == HoldWord::CanBeLost));
                }
                Act::HoldEnded { session, reason } => {
                    _ = open.holds.remove(&(session, reason == Some(HoldWord::CanBeLost)));
                }
                Act::InDoubt { session, held: Some(_) } => _ = open.stories.insert(session),
                Act::StoriesEnded { session } => _ = open.stories.remove(&session),
                Act::Dispute { id, session, .. } => _ = open.disputes.insert(id, session),
                Act::DisputeClosed { id, .. } => _ = open.disputes.remove(&id),
                _ => {}
            }
            true
        })?;
        Ok(open)
    }

    /// Like [`session`](Self::session), but a conversation whose last yes or no ended longer ago than
    /// the rules say is gone, also if the sweep has not been there yet. In a copy that was put back,
    /// acts about it can be missing that were as old.
    pub(crate) fn current(&self, id: &str, now: u64, keep: Keep) -> Result<Session, Refusal> {
        let session = self.session(id)?;
        if let Some(days) = keep.record_days.filter(|_| !session.deleted) {
            let sql = format!("SELECT EXISTS (SELECT 1 {} AND s.id = ?3)", old_calls());
            let age = days * DAY_MS;
            let values = params![now.saturating_sub(age), age, id];
            if self.db.prepare_cached(&sql)?.query_row(values, |row| row.get(0))? {
                return Err(unknown_session());
            }
        }
        Ok(session)
    }

    /// Whether an act is about a conversation on hold or a person in one, or opened a dispute that
    /// is still there, or is a no for all conversations that is. A closed dispute goes before its act,
    /// unless a hold keeps it. What came from a number waits for whoever has to be put on file again.
    fn is_needed(&self, act: &Act) -> Result<bool, Refusal> {
        if matches!(act, Act::FromNumber { .. }) && self.has_waiting(None)? {
            return Ok(true);
        }
        let dispute = if let Act::Dispute { id, .. } = act { Some(id) } else { None };
        let no = if let Act::No { handle, .. } = act { Some(handle) } else { None };
        let sql = "SELECT EXISTS (SELECT 1 FROM dispute WHERE id = ?1)
            OR EXISTS (SELECT 1 FROM session WHERE id = ?2 AND coalesce(hold, stories) IS NOT NULL)
            OR EXISTS (SELECT 1 FROM party p JOIN session s ON s.id = p.session
                WHERE p.person = ?3 AND coalesce(s.hold, s.stories) IS NOT NULL)
            OR EXISTS (SELECT 1 FROM record WHERE handle = ?4 AND session IS NULL)";
        let values = params![dispute, act.session(), act.person(), no];
        Ok(self.db.prepare_cached(sql)?.query_row(values, |row| row.get(0))?)
    }
}

/// What the stop log says is on hold or in dispute.
#[derive(Default)]
struct Open {
    /// Each with whether it is one that can be lost.
    holds: HashSet<(String, bool)>,
    /// The calls with two stories that nobody has looked at.
    stories: HashSet<String>,
    /// The call of each dispute. One about all that somebody said has none: which calls it reaches is
    /// not in the stop log.
    disputes: HashMap<String, Option<String>>,
}

impl Open {
    fn needs(&self, act: &Act) -> bool {
        let is_open = |session: &str| {
            self.holds.iter().any(|(held, _)| held == session)
                || self.stories.contains(session)
                || self.disputes.values().any(|one| one.as_ref().is_none_or(|one| one == session))
        };
        let is_empty = self.holds.is_empty() && self.stories.is_empty() && self.disputes.is_empty();
        match act {
            Act::Dispute { id, .. } if self.disputes.contains_key(id) => true,
            _ => match act.session() {
                Some(session) => is_open(session),
                // It can have ended a yes that one of them rests on.
                None => act.person().is_some() && !is_empty,
            },
        }
    }
}

/// The conversations whose last yes or no ended before ?1, and that nothing keeps. After a restore a
/// dispute about all that a person said keeps none that was older than ?2 when it was opened: that was
/// gone then, and is only there again in the copy. Nor does it keep one by a no that only the restore
/// made, if that is not from before the update: 0.4 kept it. But it keeps one of theirs with a yes for less that only the stop log has.
fn old_calls() -> String {
    format!(
        "FROM session s WHERE coalesce(s.hold, s.stories) IS NULL AND coalesce(s.ended, s.began) < ?1
            AND {LAST_END} < ?1
            AND (s.ends = 0 AND s.id NOT IN {DISPUTED} OR NOT EXISTS (SELECT 1 FROM (
                SELECT session AS reached, 0 AS opened FROM dispute WHERE closed IS NULL
                UNION ALL SELECT r.session, {OPENED} FROM dispute x JOIN disputed d ON d.dispute = x.id
                    JOIN record r ON r.seq = d.record JOIN event e USING (seq)
                    WHERE x.closed IS NULL AND (e.body ->> '$.record.by' IS NOT 'cut-down'
                        OR r.seq <= (SELECT old_until FROM head))
                UNION ALL SELECT r.origin, {OPENED} FROM dispute x JOIN disputed d ON d.dispute = x.id
                    JOIN record r ON r.seq = d.record WHERE x.closed IS NULL
                UNION ALL SELECT p.session, {OPENED} FROM dispute x JOIN party p USING (person)
                    WHERE x.closed IS NULL AND x.session IS NULL AND s.ends > 0) x
                WHERE x.reached = s.id AND {LAST_END} >= x.opened - ?2))"
    )
}

fn recorder_of(db: &Connection, id: &str) -> Result<Option<String>, Error> {
    let sql = "SELECT coalesce((SELECT recorder FROM session WHERE id = ?1),
        (SELECT recorder FROM recording WHERE session = ?1))";
    Ok(db.prepare_cached(sql)?.query_row([id], |row| row.get(0))?)
}

impl Change<'_> {
    /// The program that records this conversation, before its data goes: an act of 0.4 does not say it.
    pub(super) fn recorder_of(&self, id: &str) -> Result<Option<String>, Error> {
        recorder_of(&self.db, id)
    }

    /// Keeps that this recording has to go, for the program that made it. The act can be all that is
    /// here of the call. What that program has done stays done.
    pub(super) fn await_deletion(&self, id: &str, recorder: Option<&str>) -> Result<(), Refusal> {
        self.recording(id, recorder)?;
        let sql = "UPDATE recording SET deleted = 1 WHERE session = ?1";
        self.db.execute(sql, [id])?;
        self.keep_disputed(id)
    }

    /// Keeps the recording of a call that is not here as long as somebody can say "that was not me" about
    /// it. Only acts that are done again after a restore are about such a call.
    pub(super) fn keep_disputed(&self, id: &str) -> Result<(), Refusal> {
        let sql = format!(
            "SELECT 1 FROM (SELECT ?1 AS session) r WHERE {CAN_BE_DISPUTED}
                AND NOT EXISTS (SELECT 1 FROM session WHERE id = ?1)"
        );
        if self.exists(&sql, id)? { self.hold_recording(id, DISPUTE, true) } else { Ok(()) }
    }

    /// A dispute has ended, and with the last one that can be about a call goes what it kept.
    pub(super) fn end_disputed(&self) -> Result<(), Refusal> {
        let sql = format!(
            "SELECT session FROM recording r WHERE held & {DISPUTE} AND NOT {CAN_BE_DISPUTED}"
        );
        let mut statement = self.db.prepare_cached(&sql)?;
        let found =
            statement.query_map([], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?;
        found.iter().try_for_each(|id| self.hold_recording(id, DISPUTE, false))
    }

    /// The same for each call that is not here and of which something has to go: a dispute is about all calls of somebody.
    pub(super) fn keep_all_disputed(&self) -> Result<(), Refusal> {
        let sql = "SELECT session FROM recording
            WHERE ((deleted AND confirmed IS NULL) OR erased) AND NOT EXISTS (SELECT 1 FROM session WHERE id = recording.session)";
        let mut statement = self.db.prepare_cached(sql)?;
        let found =
            statement.query_map([], |row| row.get(0))?.collect::<Result<Vec<String>, _>>()?;
        found.iter().try_for_each(|id| self.keep_disputed(id))
    }

    /// Keeps that the person on these lines was erased. What was done for an earlier one is done.
    pub(super) fn await_erasure(
        &self,
        id: &str,
        lines: &[usize],
        recorder: Option<&str>,
    ) -> Result<(), Refusal> {
        self.recording(id, self.recorder_of(id)?.as_deref().or(recorder))?;
        let sql = "UPDATE recording SET erased = 1, erased_confirmed = NULL, lines = (
                SELECT json_group_array(value) FROM (SELECT value FROM json_each(lines)
                    UNION SELECT value FROM json_each(?2) ORDER BY value))
            WHERE session = ?1";
        self.db.execute(sql, params![id, json!(lines).to_string()])?;
        self.keep_disputed(id)?;
        self.touch(Some(id), None)
    }

    /// The row for the recording of this call, with the number of the call.
    fn recording(&self, id: &str, recorder: Option<&str>) -> Result<(), Refusal> {
        let sql = "INSERT INTO recording (session, recorder, number, day) VALUES (?1, ?2,
                coalesce((SELECT changed FROM session WHERE id = ?1), ?3),
                coalesce((SELECT coalesce(ended, began) FROM session WHERE id = ?1), ?4)
                    / 86400000 * 86400000)
            ON CONFLICT (session) DO UPDATE SET recorder = coalesce(recorder, excluded.recorder)";
        self.db.execute(sql, params![id, recorder, self.head.seq, self.now])?;
        Ok(())
    }

    /// A hold of a call whose data is not here, or its end. The recording can still be there.
    pub(super) fn hold_recording(&self, id: &str, bit: u8, is_held: bool) -> Result<(), Refusal> {
        if self.exists("SELECT 1 FROM session WHERE id = ?1 AND NOT removed", id)? {
            return Ok(());
        }
        if is_held {
            self.recording(id, self.recorder_of(id)?.as_deref())?;
        }
        let sql = "UPDATE recording SET held = iif(?3, held | ?2, held & ~?2), number = ?4
            WHERE session = ?1";
        self.db.execute(sql, params![id, bit, is_held, self.head.seq])?;
        let sql = "DELETE FROM recording
            WHERE session = ?1 AND NOT (deleted OR erased OR held) AND lines = '[]'
                AND can_be_lost IS NULL";
        self.db.execute(sql, [id])?;
        Ok(())
    }

    /// A recorder has done what the entry at this place asked for. A place that is not in this journal
    /// comes from acts that are done again in their order, and there nothing came between. Only a
    /// release puts acts of two journals together, and then the recorder is asked once more.
    pub(super) fn recording_removed(
        &mut self,
        (id, time): (&str, u64),
        what: DoneWord,
        place: &Place,
    ) -> Result<(), Refusal> {
        let number = place.find(&self.db)?;
        if number.is_none() && self.is_closed {
            return Ok(());
        }
        // Where nothing is left, nobody was erased in it any more.
        let done = match what {
            DoneWord::Removed => {
                "confirmed = ?2, erased_confirmed = iif(erased, ?2, erased_confirmed), erased = 0
                    WHERE deleted AND confirmed IS NULL"
            }
            DoneWord::Erased => "erased = 0, erased_confirmed = ?2 WHERE erased",
        };
        let sql = format!(
            "UPDATE recording SET {done} AND session = ?1 AND number = coalesce(?3, number)"
        );
        if self.db.execute(&sql, params![id, time, number])? > 0 {
            self.event("recording-removed", &json!({"what": what}))?;
            self.touch(Some(id), None)?;
        }
        Ok(())
    }

    /// A hold of a call that was deleted can be lost, since this time, or with `None` staff have looked.
    pub(super) fn can_be_lost(&mut self, id: &str, since: Option<u64>) -> Result<(), Refusal> {
        let kind = if since.is_some() { "hold" } else { "hold-ended" };
        self.event(kind, &json!({"reason": HoldWord::CanBeLost}))?;
        if since.is_some() {
            self.recording(id, self.recorder_of(id)?.as_deref())?;
        }
        let sql = "UPDATE recording SET can_be_lost = ?2 WHERE session = ?1";
        self.db.execute(sql, params![id, since])?;
        self.touch(Some(id), None)
    }

    /// Nothing of a conversation is removed from now on, or with `None` it can be again.
    pub(super) fn hold(&mut self, id: &str, hold: Option<(HoldWord, u64)>) -> Result<(), Refusal> {
        let (reason, since) = hold.unzip();
        let kind = if reason.is_some() { "hold" } else { "hold-ended" };
        self.event(kind, &json!({"reason": reason}))?;
        let sql = "UPDATE session SET hold = ?2, held_since = ?3 WHERE id = ?1";
        self.db.execute(sql, params![id, reason.as_ref().map(word), since])?;
        self.hold_recording(id, HOLD, reason.is_some())?;
        // A recorder has to hear of both.
        self.touch(Some(id), None)
    }

    /// Marks a conversation as deleted. If it was `gone` when the act was done first, its data goes
    /// too, unless a hold keeps it: the call was over, also if an older copy does not know that, and a
    /// dispute that is open here came later. If not, something kept it, and [`sweep`](Store::sweep) looks when that has ended.
    /// There what comes later in the stop log would find the data, and could keep it.
    pub(super) fn delete(&mut self, id: &str, gone: bool) -> Result<(), Refusal> {
        self.db.execute("UPDATE session SET deleted = 1 WHERE id = ?1", [id])?;
        self.event("delete", &json!({}))?;
        self.touch(Some(id), None)?;
        // A hold can have the reason `dispute` too, so the word does not say which of the two it is.
        let held = "SELECT 1 FROM session WHERE id = ?1 AND coalesce(hold, stories) IS NOT NULL";
        if gone && !self.exists(held, id)? {
            self.keep_receipts(id)?;
            self.remove_call(id)?;
            self.event("removed", &json!({}))?;
        }
        Ok(())
    }

    /// A call that this copy lacks was deleted. Of its data only what the stop log has of disputes is here.
    pub(super) fn remove_closed_disputes(&self, call: &str) -> Result<(), Refusal> {
        const CLOSED: &str = "SELECT +id FROM dispute WHERE session = ?1 AND closed IS NOT NULL";
        for sql in [
            format!(
                "UPDATE event SET salt = NULL, body = NULL, signed = NULL, time = time - time % 86400000
                WHERE coalesce(body ->> '$.decision', body ->> '$.dispute') IN ({CLOSED})"
            ),
            format!("DELETE FROM disputed WHERE dispute IN ({CLOSED})"),
            format!("DELETE FROM dispute WHERE id IN ({CLOSED})"),
        ] {
            self.db.execute(&sql, [call])?;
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
                AND p.place = coalesce(r.party, r.line, (SELECT min(o.place) FROM party o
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
            let Some(text) = self.signer.open(RECORD, &signed) else { continue };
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

    /// The answers for all conversations that are too old, and whether these are all of them. Those of
    /// one person go together: without the last one an earlier one would count again, and without the
    /// one to a source nothing would say that what is made from it has ended. If a no is among them, none
    /// is ever too old: a later yes ends it only for a line that is surely theirs.
    fn old_for_all(&self, cut: u64, age: u64) -> Result<(Vec<u64>, bool), Error> {
        let sql = format!(
            "WITH theirs AS MATERIALIZED (
                SELECT n.seq, n.person, coalesce(f.body ->> '$.record.until', f.time + ?2) AS until,
                    f.body ->> '$.record.answer' != 'given' AND NOT n.void AS is_no
                FROM record n JOIN event f USING (seq) WHERE n.session IS NULL
            ), kept AS MATERIALIZED (
                SELECT t.person FROM theirs t WHERE t.is_no OR t.until >= ?1
                    OR EXISTS (SELECT 1 FROM party p JOIN session s ON s.id = p.session
                        WHERE p.person = t.person
                            AND (s.began <= t.until OR coalesce(s.hold, s.stories) IS NOT NULL))
                    OR EXISTS (SELECT 1 FROM disputed d JOIN dispute x ON x.id = d.dispute
                        WHERE d.record = t.seq AND x.closed IS NULL AND t.until >= {OPENED} - ?3)
            )
            SELECT t.seq, t.person FROM theirs t
                WHERE NOT EXISTS (SELECT 1 FROM kept k WHERE k.person IS t.person)
                ORDER BY t.person"
        );
        let mut statement = self.db.prepare(&sql)?;
        let mut rows = statement.query(params![cut, MAX_DAYS * DAY_MS, age])?;
        let (mut records, mut last) = (Vec::new(), None);
        while let Some(row) = rows.next()? {
            let person: Option<String> = row.get(1)?;
            if records.len() as u64 >= MAX_AT_ONCE && last.as_ref() != Some(&person) {
                return Ok((records, false));
            }
            records.push(row.get(0)?);
            last = Some(person);
        }
        Ok((records, true))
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
            "UPDATE dispute SET through = NULL, through_party = NULL WHERE through = ?1",
            "UPDATE decision SET time = time - time % 86400000,
                    ended = ended - ended % 86400000 WHERE session = ?1",
        ] {
            self.db.execute(sql, [id])?;
        }
        let sql = "UPDATE session SET began = ?2, ended = ?3, recorder = NULL, calls = NULL,
            codes_only = 0, aged = 1, removed = 1 WHERE id = ?1";
        self.db.execute(sql, params![id, day_start(began), day_start(ended.unwrap_or(began))])?;
        Ok(())
    }

    /// Removes what is older than the rules say. Returns whether that was all of it, and
    /// whether there was anything.
    pub(super) fn age(&mut self, keep: Keep) -> Result<(bool, bool), Refusal> {
        let cut = |days: u64| self.now.saturating_sub(days * DAY_MS);
        let (calls, records) = (keep.call_days.map(cut), keep.record_days.map(cut));
        let sql = "DELETE FROM token WHERE time < ?1 AND NOT replayed";
        self.db.execute(sql, [self.now.saturating_sub(REMEMBERED_MS)])?;
        let mut numbers = 0;
        if let Some(cut) = calls {
            let old = "coalesce(hold, stories) IS NULL AND coalesce(ended, began) < ?1";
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
            // What nobody has confirmed stays. A backup of the recordings can bring a file back.
            let sql = "DELETE FROM recording WHERE NOT erased AND held = 0 AND can_be_lost IS NULL
                AND (confirmed IS NOT NULL OR NOT deleted)
                AND max(coalesce(confirmed, 0), coalesce(erased_confirmed, 0)) < ?1";
            let days = keep.record_days.unwrap_or_default().max(LEAST_DAYS);
            ended += self.db.execute(sql, [self.now.saturating_sub(days * DAY_MS)])?;
        }
        if numbers + ended > 0 {
            self.event("aged", &json!({}))?;
        }
        Ok((is_all, numbers + ended > 0))
    }

    /// Another copy can have a yes that has not ended yet, and does not know that a no of this
    /// conversation was said again after it. No act says that.
    fn keep_places(&mut self, id: &str) -> Result<(), Refusal> {
        let said: Vec<(String, u64)> = {
            let sql = "SELECT handle, said FROM record WHERE session = ?1 AND said IS NOT NULL";
            let mut statement = self.db.prepare_cached(sql)?;
            let rows = statement.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (handle, number) in said {
            let place = Place::of(&self.db, number)?;
            self.say_elsewhere(&handle, &place, &heard_of(&self.db, &handle)?.unwrap_or_default())?;
        }
        Ok(())
    }

    /// Removes each conversation whose last yes or no ended before `cut`, and each answer for
    /// all conversations of a person that did, if no conversation needs it.
    fn age_records(&mut self, cut: u64, age: u64) -> Result<(bool, usize), Refusal> {
        let sql = format!("SELECT s.id {} ORDER BY s.began LIMIT {MAX_AT_ONCE}", old_calls());
        let calls: Vec<String> = {
            let mut statement = self.db.prepare(&sql)?;
            statement.query_map([cut, age], |row| row.get(0))?.collect::<Result<_, _>>()?
        };
        for id in &calls {
            self.keep_places(id)?;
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
        let (records, is_all_of_them) = self.old_for_all(cut, age)?;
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
            format!(
                "DELETE FROM contact WHERE ended < ?1 AND NOT stopped AND person NOT IN {HELD_PERSONS}"
            ),
            format!(
                "DELETE FROM staff_act WHERE {is_free}
                    AND (SELECT time FROM event WHERE event.seq = staff_act.seq) < ?1"
            ),
        ] {
            others += self.db.execute(&sql, [cut])?;
        }
        let is_all = is_all_of_them && calls.len() as u64 != MAX_AT_ONCE;
        Ok((is_all, calls.len() + records.len() + others))
    }
}

/// The code of a receipt over the reference or the number of a line, which are stored as
/// codes themselves.
pub(crate) fn receipt_code(salt: &[u8], value: &str) -> String {
    base64url(&mac(salt, &[value.as_bytes()]))
}
