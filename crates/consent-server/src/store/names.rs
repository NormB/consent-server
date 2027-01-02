// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What becomes of a line when the name on it goes. A no can reach a line through its name alone,
//! and whoever takes the name off asks here, so that none is lost on the way.

use rusqlite::{Connection, OptionalExtension as _, params};

use super::{CUT_DOWN, Change, Filed, Session, Store, heard_of, is_yes, meets, records};
use crate::Error;
use crate::crypto::{Signer, random_name};
use crate::error::Refusal;
use crate::model::{
    About, Act, AnswerWord, Body, DAY_MS, DetailWord, Hearings, MAX_DAYS, Refused, TheirCall,
    TheirNo,
};
use crate::place::Place;

/// How somebody said a no that stays with a line when the name on it goes.
pub(crate) const NAME_REMOVED: &str = "name-removed";

/// What is needed to read the records of a call, in a change or outside of one.
pub(crate) struct View<'a> {
    db: &'a Connection,
    key: &'a Signer,
    is_test: bool,
}

impl View<'_> {
    /// A record that was changed in the database is a no, to all recipients.
    fn records(&self, session: &Session) -> Result<Vec<Filed>, Error> {
        records(self.db, self.key, session, None, self.is_test, true)
    }
}

/// The lines that lose a name because it was somebody else, and what that somebody said on them.
pub(crate) struct Taken {
    pub(crate) lines: Vec<(String, usize)>,
    /// Their noes for all calls. Whoever said one on a line is also on each other one of these.
    noes: Vec<Filed>,
}

impl Taken {
    /// `calls` are those of the `lines`, and `person` is the name that they lose.
    pub(crate) fn read(
        view: &View<'_>,
        calls: &[Session],
        person: &str,
        lines: Vec<(String, usize)>,
    ) -> Result<Self, Error> {
        let mut noes = Vec::new();
        for call in calls {
            let records = view.records(call)?;
            // One of before 0.4 does not say itself whether it was for all calls. If the person had
            // said that before, nothing else says it either.
            let is_for_all = |no: &Filed| {
                no.body.all
                    || no.old
                    || records.iter().any(|one| {
                        one.about.person().is_some()
                            && one.about.session().is_none()
                            && one.body.answer() == no.body.answer()
                    })
            };
            let is_theirs = |no: &&Filed| {
                let line = no.about.session().zip(no.about.party());
                !is_yes(no.body.answer)
                    && line.is_some_and(|(call, place)| {
                        lines.iter().any(|(one, party)| one == call && *party == place)
                    })
            };
            let said = records.iter().filter(is_theirs).filter(|no| is_for_all(no));
            noes.extend(said.cloned());
            // One for all calls that no line with this name has said: it lost the name too, or its
            // call is gone. Nobody can tell any more whether that was the person.
            for no in &records {
                let is_of_all = no.about.person() == Some(person) && no.about.session().is_none();
                if !is_yes(no.body.answer)
                    && is_of_all
                    && !is_own(view.db, person, no.body.answer(), &lines)?
                    && noes.iter().all(|one: &Filed| one.body.handle != no.body.handle)
                {
                    noes.push(no.clone());
                }
            }
        }
        Ok(Self { lines, noes })
    }
}

/// Whether a line that keeps the name of this person has said it in this answer. `taken` are those
/// that lose it. One that lost it once is none of theirs, whatever it is called now.
fn is_own(
    db: &Connection,
    person: &str,
    answer: Option<&str>,
    taken: &[(String, usize)],
) -> Result<bool, Error> {
    let sql = "SELECT p.session, p.place FROM party p
        JOIN record r ON r.session = p.session AND r.party = p.place AND r.person IS NULL
        JOIN event e USING (seq)
        WHERE p.person = ?1 AND NOT p.lost AND e.body ->> '$.record.answer_id' = ?2";
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query(params![person, answer])?;
    while let Some(row) = rows.next()? {
        if !taken.contains(&(row.get(0)?, row.get(1)?)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether this yes says less than the line has agreed to itself, or than anybody can if it has not.
/// When the person is erased, nothing else says that any more, so the line gets a no in its place.
fn is_less(less: &Filed, line: &About, records: &[Filed]) -> bool {
    if !is_yes(less.body.answer) || less.limits_until == Some(0) {
        return false;
    }
    let is_part = |one: &Filed| one.body.detail == Some(DetailWord::Summary);
    let is_same = |one: &&Filed| {
        one.about == *line
            && is_yes(one.body.answer)
            && !one.has_ended
            && one.body.purpose == less.body.purpose
            && meets(&less.body, &one.body)
    };
    let mut own = records.iter().filter(is_same).peekable();
    if own.peek().is_none() {
        return is_part(less) || less.body.until < Some(less.body.time + MAX_DAYS * DAY_MS);
    }
    own.any(|one| (is_part(less) && !is_part(one)) || less.body.until < one.body.until)
}

/// Where this journal can lack a yes that another copy has: the first entry that a restore or a
/// release did again, and the one after the last of them. All entries of the same time are taken for
/// done again, which only keeps more noes.
fn gaps(db: &Connection) -> Result<Vec<(u64, u64)>, Error> {
    // A restore does the acts again after its epoch began, and a release before that.
    let sql = "SELECT
            (SELECT coalesce(max(e.seq), 0) + 1 FROM event e
                WHERE e.seq < epoch.since AND e.time != before.time),
            (SELECT coalesce((SELECT min(e.seq) FROM event e
                WHERE e.seq > epoch.since AND e.time != first.time),
                (SELECT max(seq) + 1 FROM event)))
        FROM epoch JOIN event first ON first.seq = epoch.since
            JOIN event before ON before.seq = epoch.since - 1";
    let mut statement = db.prepare_cached(sql)?;
    let gaps = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(gaps.collect::<Result<_, _>>()?)
}

/// When a no was said. One from before the update can have no such time.
fn times_of(no: &Filed) -> Hearings {
    if no.hearings == Hearings::default() {
        return Hearings::old(no.body.time);
    }
    no.hearings.clone()
}

/// Whether this no can hold against a yes that was filed after it, because that was not surely said
/// later. How sure that is depends on whose clock heard each no, so another one need not hold against it.
/// A yes that was lost in one of the `gaps` cannot be asked, and one whose time says nothing holds
/// against the next yes that comes.
fn can_hold_on(no: &Filed, records: &[Filed], gaps: &[(u64, u64)], now: u64) -> bool {
    let is_about = |yes: &&Filed| is_yes(yes.body.answer) && meets(&no.body, &yes.body);
    let later = || records.iter().filter(is_about).filter(|yes| yes.seq >= no.seq);
    no.heard.is_wrong(now)
        || later().any(|yes| yes.body.handle != no.body.handle && !yes.is_said_after(no))
        || gaps.iter().any(|(from, _)| *from > no.seq && later().all(|yes| yes.seq >= *from))
}

/// This no as an act that makes it one of this line, without a name.
fn no_of_line(
    db: &Connection,
    no: &Filed,
    line: &About,
    heard: Hearings,
    is_of_others: bool,
) -> Result<Act, Error> {
    let is_no = !is_yes(no.body.answer);
    Ok(Act::No {
        handle: random_name("rec_")?,
        time: if is_no { no.body.time } else { no.takes_from() },
        about: line.clone(),
        purpose: no.body.purpose.clone(),
        recipient: no.body.recipient.clone(),
        answer: if is_no { no.body.answer } else { AnswerWord::Withdrawn },
        prompt: None,
        by: NAME_REMOVED.to_owned(),
        answer_id: no.body.answer().filter(|_| is_no).map(ToOwned::to_owned),
        place: Some(Place::of(db, no.seq)?),
        all: Some(is_of_others),
        heard: Some(heard),
        said: None,
    })
}

/// Whether one no is about all that the other one is about.
fn covers(one: &Filed, no: &Filed) -> bool {
    one.body.purpose == no.body.purpose
        && (one.body.recipient.is_none() || one.body.recipient == no.body.recipient)
}

/// With more noes than these of one person, a line does not get each of them.
const MANY_NOES: usize = 50;

/// The noes that reach a line only through the name on it, as acts that make them noes of this
/// line. They name nobody, so they stay when the name goes. If it was somebody else, only those
/// are its own that were said on it or on another line which that finding names.
///
/// Of those to the same purpose the last one is needed, each one that holds longer against a yes of some
/// call than all that are filed after it, each one that can hold against a yes that was
/// filed later, and after each yes the first one: it says until when that was agreed. A yes can be
/// lost with a restore and come back with another copy, so each no that was filed again then is needed
/// too, and the first one after them. Of very many with no yes between, as
/// of somebody who sends one to a closed server again and again, the first and the last are enough. Each has its time, and its place before what was agreed to
/// later. One that cannot be read is a no, to all recipients.
pub(crate) fn noes_of_line(
    view: &View<'_>,
    session: &Session,
    place: usize,
    person: &str,
    taken: Option<&Taken>,
    now: u64,
) -> Result<Vec<Act>, Error> {
    let records = view.records(session)?;
    let line = About::Participant { session: session.id.clone(), party: place };
    let noes = || records.iter().filter(|one| !is_yes(one.body.answer));
    // Which line of this call said it. Nobody can tell that of a no from before 0.4.
    let is_of_taken = |no: &Filed, taken: &Taken| {
        let mut lines = noes()
            .filter(|one| one.body.answer() == no.body.answer())
            .filter_map(|one| one.about.party())
            .peekable();
        lines.peek().is_none()
            || lines.any(|place| {
                taken.lines.iter().any(|(call, party)| *call == session.id && *party == place)
            })
    };
    let reaches = |no: &&Filed| {
        no.about.person() == Some(person)
            && match (no.about.session(), taken) {
                (None, None) => true,
                (None, Some(_)) => false,
                (Some(call), None) => call == session.id,
                (Some(call), Some(taken)) => call == session.id && is_of_taken(no, taken),
            }
    };
    let of_others = taken.into_iter().flat_map(|taken| &taken.noes);
    // Also of somebody else in whose name this line was asked. One that began to count with a later
    // call never reached this one.
    let limits = |one: &&Filed| {
        let is_here = one.about.session().is_none_or(|call| *call == session.id)
            && one.since.is_none_or(|since| session.began >= since);
        let is_void_here = one.has_ended && one.line.is_some() && one.about == line;
        taken.is_none()
            && ((one.about.person() == Some(person) && is_here) || is_void_here)
            && is_less(one, &line, &records)
    };
    let mut theirs: Vec<_> = noes()
        .filter(reaches)
        .chain(of_others.filter(|no| no.about != line))
        .chain(records.iter().filter(limits))
        .collect();
    theirs.sort_by_key(|no| no.seq);
    let yeses: Vec<u64> = records
        .iter()
        .filter(|one| is_yes(one.body.answer) && !limits(one))
        .map(|one| one.seq)
        .collect();
    let gaps = gaps(view.db)?;
    // The one in the place of a lost yes for less is in no stop log, so another copy does not get it.
    let is_everywhere = |one: &&Filed| one.about == line && one.body.by != CUT_DOWN;
    let own = noes().filter(is_everywhere).collect();
    let needed = needed(&theirs, own, &records, (&yeses, &gaps), now);
    let as_act = |no: &Filed| {
        let is_of_others = taken.is_some() && no.about.session() != Some(&session.id);
        no_of_line(view.db, no, &line, times_of(no), is_of_others)
    };
    needed.into_iter().map(as_act).collect()
}

/// Which of their noes a line needs that has its own ones. All of them are in the order of their numbers.
fn needed<'a>(
    theirs: &[&'a Filed],
    mut own: Vec<&'a Filed>,
    records: &[Filed],
    (yeses, gaps): (&[u64], &[(u64, u64)]),
    now: u64,
) -> Vec<&'a Filed> {
    let mut needed = Vec::new();
    for no in theirs {
        // One from before it is not enough, also if nobody agreed to anything here since: another
        // copy can have such a yes. What a line says itself is filed after that of its person.
        let is_same = |one: &&Filed| covers(one, no);
        // Said at the same times: it is this one on the line. Done again it has another place.
        let in_log = times_of(no).to_log();
        let is_copy = |one: &Filed| one.hearings.to_log() == in_log;
        let is_after_same_yes = |one: &Filed| {
            let (first, last) = (one.seq.min(no.seq), one.seq.max(no.seq));
            // Between the two a yes was filed, or can have been lost.
            !yeses.iter().any(|yes| (first..=last).contains(yes))
                && (!gaps.iter().any(|(from, to)| first < *to && last >= *from) || is_copy(one))
        };
        let is_from_then = |one: &Filed| one.counts_from() <= no.counts_from();
        // An erasure that is done again gives a no the last place without its being said again. Then
        // the one that the line has is enough: a no that is really said again has other times.
        let is_there =
            own.iter().copied().filter(is_same).any(|one| is_copy(one) && is_after_same_yes(one));
        // Between one that counts as early and one that holds as long, nothing is missing without it: a
        // yes that comes later counts from then at the earliest. If a yes can be between the two, the
        // first one has to hold against it too, as those of one unsure clock do. The last one can
        // have a time that is still to come, of a clock that was ahead.
        let clock = no.hearings.unsure_clock();
        let is_by_clock = |one: &Filed| clock.is_some() && one.hearings.unsure_clock() == clock;
        let mut early = own.iter().copied().filter(is_same).filter(|one| is_from_then(one));
        let mut long = theirs
            .iter()
            .copied()
            .filter(|one| one.seq > no.seq && one.counts_from() <= now)
            .filter(|one| one.heard.holds_all_of(&no.heard))
            .filter(is_same);
        let is_between = (theirs.len() > MANY_NOES)
            && (early.clone().any(is_by_clock) && long.clone().any(is_by_clock)
                || early.any(is_after_same_yes) && long.any(is_after_same_yes));
        if is_there || is_between {
            continue;
        }
        // A yes can still come that is later than one of them and not surely later than the other.
        let holds = |one: &Filed| one.heard.holds_all_of(&no.heard);
        let has_later =
            own.iter().copied().filter(is_same).any(|one| one.seq >= no.seq && holds(one))
                || theirs.iter().copied().filter(is_same).any(|one| one.seq > no.seq && holds(one));
        // Before the first yes nothing was agreed that it could end, so there a later one is enough.
        let is_first =
            yeses.iter().chain(gaps.iter().map(|(from, _)| from)).all(|yes| *yes > no.seq);
        let has_time = own
            .iter()
            .copied()
            .filter(is_same)
            .any(|one| is_after_same_yes(one) && is_from_then(one))
            || is_first
                && theirs
                    .iter()
                    .copied()
                    .filter(is_same)
                    .any(|one| one.seq > no.seq && is_after_same_yes(one));
        if has_later && has_time && !can_hold_on(no, records, gaps, now) {
            continue;
        }
        own.push(*no);
        needed.push(*no);
    }
    needed
}

/// This act, if it says that somebody said for less, with the code in place of the person. One that ends at
/// 0 is no yes: it ended what came by a clock that was ahead. One of 0.4 has no time, as the one that says
/// what a yes by such a clock limited.
pub(super) fn less_in(act: &Act, code: &str) -> Option<Act> {
    let Act::CutDown { about: About::Person { .. }, until: 1.., .. } = act else { return None };
    let mut less = act.clone();
    if let Act::CutDown { about: About::Person { person, .. }, .. } = &mut less {
        code.clone_into(person);
    }
    Some(less)
}

/// What somebody said no to in this act. A NO to a question is in the act of the dispute that it opened.
pub(super) fn noes_in(act: Act) -> Vec<TheirNo> {
    match act {
        Act::No { handle, time, about, purpose, recipient, said, heard, .. } => vec![TheirNo {
            session: about.session().map(ToOwned::to_owned),
            what: Refused { handle, purpose, recipient },
            time: Some(said.unwrap_or(time)),
            heard,
            said: None,
        }],
        Act::Dispute { session: Some(session), time, refused, heard, .. } => {
            let no = |what| TheirNo {
                session: Some(session.clone()),
                what,
                time: Some(time),
                heard: heard.clone(),
                said: None,
            };
            refused.into_iter().map(no).collect()
        }
        _ => Vec::new(),
    }
}

/// The lines that have the name of a person, each with its call.
pub(crate) fn lines_of(db: &Connection, person: &str) -> Result<Vec<(String, usize)>, Error> {
    let sql = "SELECT session, place FROM party WHERE person = ?1 ORDER BY session, place";
    let mut statement = db.prepare(sql)?;
    let lines = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(lines.collect::<Result<_, _>>()?)
}

/// The same with each line on which it was somebody else, who said there for how much. That is filed
/// in the name of the person, and goes with it.
pub(crate) fn lines_to_keep(db: &Connection, person: &str) -> Result<Vec<(String, usize)>, Error> {
    let mut lines = lines_of(db, person)?;
    let sql = "SELECT DISTINCT r.origin, r.line FROM record r JOIN party p
            ON p.session = r.origin AND p.place = r.line
        WHERE r.person = ?1 AND r.void AND p.person IS NOT ?1 ORDER BY r.origin, r.line";
    let mut statement = db.prepare(sql)?;
    let others = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
    for line in others {
        lines.push(line?);
    }
    Ok(lines)
}

/// Where a no was said again, if it is here and was, or if this copy keeps that for another one.
fn said_of(db: &Connection, handle: &str) -> Result<Option<Place>, Error> {
    let sql = "SELECT said FROM record WHERE handle = ?1 AND said IS NOT NULL";
    let said = db.prepare_cached(sql)?.query_row([handle], |row| row.get(0)).optional()?;
    if let Some(number) = said {
        return Place::of(db, number).map(Some);
    }
    let sql = "SELECT place FROM said_elsewhere WHERE handle = ?1";
    Ok(db.prepare_cached(sql)?.query_row([handle], |row| row.get(0)).optional()?)
}

impl Store {
    pub(crate) fn view(&self) -> View<'_> {
        View { db: &self.db, key: &self.signer, is_test: self.is_test }
    }

    /// The act that erases a person, after those in which each line here got its own noes. Another
    /// copy of the database can have calls that this one does not. There the acts about the person
    /// are blank then, so this one says what was in them that such a line needs.
    pub(crate) fn erasure(&self, person: &str, code: String, keep: bool) -> Result<Act, Refusal> {
        let is_elsewhere = |session: &str| -> Result<bool, Error> {
            let sql = "SELECT NOT EXISTS (SELECT 1 FROM session WHERE id = ?1)";
            Ok(self.db.prepare_cached(sql)?.query_row([session], |row| row.get(0))?)
        };
        let (mut blanks, mut lines) = (Vec::new(), Vec::<(String, usize)>::new());
        let mut noes = Vec::new();
        let mut less = Vec::new();
        for (number, act) in self.acts_naming(person)? {
            if matches!(act, Act::DisputeClosed { .. }) {
                lines.retain(|(call, line)| !act.takes_name_from(&code, (call, *line)));
                continue;
            }
            blanks.push(number);
            match act {
                Act::TakenFor { session, party, .. } if is_elsewhere(&session)? => {
                    lines.push((session, party));
                }
                act => {
                    if act.session().map_or(Ok(true), is_elsewhere)? {
                        less.extend(less_in(&act, &code));
                    }
                    for no in noes_in(act) {
                        if no.session.as_deref().map_or(Ok(true), is_elsewhere)? {
                            noes.push(self.as_known(no)?);
                        }
                    }
                }
            }
        }
        let sql = "SELECT EXISTS (SELECT 1 FROM objection WHERE person = ?1 AND overruled IS NULL)";
        let objects = self.db.query_row(sql, [person], |row| row.get(0))?;
        let calls = self.calls_of(person)?;
        let unsure = self.can_have_objected(person, &code)?;
        Ok(Act::Erase { person: code, keep, blanks, lines, noes, calls, objects, less, unsure })
    }

    /// This no with each time at which it was said, and where it was said last.
    pub(super) fn as_known(&self, mut no: TheirNo) -> Result<TheirNo, Error> {
        no.said = said_of(&self.db, &no.what.handle)?;
        let heard = heard_of(&self.db, &no.what.handle)?.or(no.heard);
        no.heard = heard.map(|one| one.to_log());
        Ok(no)
    }

    /// Whether the file of this person or the code of the name says that an objection can be lost.
    pub(crate) fn can_have_objected(&self, person: &str, code: &str) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM person WHERE id = ?1 AND unsure)
            OR EXISTS (SELECT 1 FROM mark WHERE person = ?2 AND words ->> '$.unsure')";
        Ok(self.db.query_row(sql, [person, code], |row| row.get(0))?)
    }

    /// The lines of a person in each call that is here, and who recorded it.
    pub(crate) fn calls_of(&self, person: &str) -> Result<Vec<TheirCall>, Error> {
        let sql = "SELECT p.session, json_group_array(p.place), s.recorder
            FROM party p JOIN session s ON s.id = p.session WHERE p.person = ?1
            GROUP BY p.session ORDER BY p.session";
        let mut statement = self.db.prepare(sql)?;
        let calls = statement
            .query_map([person], |row| Ok((row.get(0)?, row.get::<_, String>(1)?, row.get(2)?)))?;
        let calls = calls.collect::<Result<Vec<_>, _>>()?.into_iter();
        let read = |(session, lines, recorder): (String, String, Option<String>)| {
            let lines = serde_json::from_str(&lines).map_err(|e| Error::new(e.to_string()))?;
            Ok(TheirCall { session, lines, recorder })
        };
        calls.map(read).collect()
    }
}

impl Change<'_> {
    fn view(&self) -> View<'_> {
        View { db: &self.db, key: self.signer, is_test: self.is_test }
    }

    /// These lines had the name of the person when they were erased. One that has another name by now
    /// keeps it.
    pub(super) fn name_lines<'a>(
        &self,
        person: &str,
        lines: impl Iterator<Item = (&'a str, usize)>,
    ) -> Result<(), Refusal> {
        for (session, place) in lines {
            let sql = "UPDATE party SET person = ?3 WHERE session = ?1 AND place = ?2
                AND person IS NULL";
            self.db.execute(sql, params![session, place, person])?;
        }
        Ok(())
    }

    /// Before a person is erased, each line with their name gets the noes that reach it through
    /// that. The lines that were here when it was done first have them already.
    pub(super) fn keep_noes(
        &mut self,
        person: &str,
        noes: &[TheirNo],
        objects: bool,
    ) -> Result<(), Refusal> {
        for TheirNo { session, what, time, heard, said } in noes {
            if self.exists("SELECT 1 FROM record WHERE handle = ?1", &what.handle)? {
                let heard = heard.clone().unwrap_or_default();
                self.add_heard(&what.handle, &heard)?;
                if let Some(place) = said {
                    self.say_again(&what.handle, place, &heard)?;
                }
                continue;
            }
            let about = About::Person { person: person.to_owned(), session: session.clone() };
            let by = NAME_REMOVED.to_owned();
            // Without its time it ends all that was agreed before it, and each yes until now.
            let began = "SELECT min(s.began) FROM session s LEFT JOIN party p ON p.session = s.id
                WHERE s.id = ?1 OR (?1 IS NULL AND p.person = ?2)";
            let time = match time {
                Some(time) => *time,
                None => self
                    .db
                    .query_row(began, params![session, person], |row| row.get::<_, Option<u64>>(0))?
                    .unwrap_or(self.now),
            };
            let heard = heard.clone().unwrap_or_else(|| Hearings::old(time.max(self.now)));
            self.file_no(about, Body::no(what.clone(), AnswerWord::Withdrawn, time, by), &heard)?;
        }
        let theirs = lines_of(&self.db, person)?;
        for (session, party) in lines_to_keep(&self.db, person)? {
            let call = self.session(&session)?;
            for act in noes_of_line(&self.view(), &call, party, person, None, self.now)? {
                self.apply(&act)?;
            }
            let sql = "SELECT EXISTS (SELECT 1 FROM objection WHERE session = ?1 AND party = ?2)";
            let objects = objects && theirs.contains(&(session.clone(), party));
            if objects && !self.db.query_row(sql, params![session, party], |row| row.get(0))? {
                let about = About::Participant { session, party };
                self.object(&random_name("obj_")?, self.now, &about)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Body, Heard};

    /// 0.4 wrote an act for a yes for less without the time at which it was said. What ended by a clock that
    /// was ahead has none either, and ends at 0.
    #[test]
    fn an_erasure_carries_a_yes_for_less_of_0_4() {
        let text = |until: u64| {
            format!(
                "{{\"act\":\"cut-down\",\"about\":\"person\",\"person\":\"per_john\",\"session\":null,\
                 \"purpose\":\"record\",\"recipient\":null,\"detail\":\"summary\",\"until\":{until},\
                 \"since\":1842000000000}}"
            )
        };
        let read = |until| serde_json::from_str::<Act>(&text(until)).expect("an act");
        let less = less_in(&read(1_843_000_000_000), "q9SpCode").expect("one for less");
        assert_eq!(less.person(), Some("q9SpCode"));
        assert!(less_in(&read(0), "q9SpCode").is_none());
    }

    fn filed(seq: u64, answer: AnswerWord, recipient: Option<&str>, here: Option<u64>) -> Filed {
        let about = About::Person { person: "john".to_owned(), session: None };
        let handle = format!("rec_{seq}");
        let what = Refused {
            handle,
            purpose: "record".to_owned(),
            recipient: recipient.map(ToOwned::to_owned),
        };
        let mut body = Body::no(what, answer, 1000, "line".to_owned());
        body.about = "person".to_owned();
        let heard = Heard { here: here.map(|at| (at, "call".to_owned())), ..Heard::default() };
        let hearings = Hearings::one("clock", heard.clone());
        Filed {
            seq,
            about,
            body,
            since: None,
            line: None,
            replaces: None,
            limits_until: None,
            has_ended: false,
            disputed: false,
            heard,
            hearings,
            origin: None,
            old: false,
        }
    }

    #[test]
    fn a_no_covers_the_recipients_of_another_one() {
        let no = |recipient| filed(1, AnswerWord::Withdrawn, recipient, None);
        for (one, other, is_covered) in [
            (None, None, true),
            (None, Some("lab"), true),
            (Some("lab"), Some("lab"), true),
            (Some("lab"), Some("bank"), false),
            (Some("lab"), None, false),
        ] {
            assert_eq!(covers(&no(one), &no(other)), is_covered, "{one:?} {other:?}");
        }
    }

    /// A no holds against a yes that is filed after it if that was not surely said later, or can be lost.
    #[test]
    fn a_no_can_hold_against_a_yes_that_is_filed_later() {
        let (given, withdrawn) = (AnswerWord::Given, AnswerWord::Withdrawn);
        let no = filed(10, withdrawn, Some("lab"), Some(5000));
        let can = |one: Filed, gaps: &[(u64, u64)]| can_hold_on(&no, &[one], gaps, 9000);
        assert!(can(filed(20, given, Some("lab"), Some(4000)), &[]));
        assert!(!can(filed(20, given, Some("lab"), Some(6000)), &[]));
        // Another no is no yes, and one to somebody else is about something else.
        assert!(!can(filed(20, withdrawn, Some("lab"), Some(4000)), &[]));
        assert!(!can(filed(20, given, Some("bank"), Some(4000)), &[]));
        let later = || filed(20, given, Some("lab"), Some(6000));
        for (from, is_lost) in [(5, false), (10, false), (15, true), (20, true), (25, false)] {
            assert_eq!(can(later(), &[(from, from + 1)]), is_lost, "{from}");
        }
    }

    /// A no of John with this number, said a hundred times that after the start by this clock.
    fn no_at(number: u64, clock: &str, unsure: bool) -> Filed {
        let mut no = filed(number, AnswerWord::Withdrawn, None, None);
        no.body.time = number * 100;
        no.heard = Heard { apart: Some(number * 100), unsure, ..Heard::default() };
        no.hearings = Hearings::one(clock, no.heard.clone());
        no
    }

    fn left(theirs: &[Filed], own: &[Filed], yeses: &[u64]) -> Vec<u64> {
        // No yes is surely said later than any of them.
        let yes = |number: &u64| filed(*number, AnswerWord::Given, None, Some(1));
        let records: Vec<_> = yeses.iter().map(yes).collect();
        let theirs: Vec<_> = theirs.iter().collect();
        needed(&theirs, own.iter().collect(), &records, (yeses, &[]), 1_000_000)
            .into_iter()
            .map(|no| no.seq)
            .collect()
    }

    /// Of very many noes of one person a line gets the first and the last one on each side of a yes.
    #[test]
    fn a_line_gets_few_of_very_many_noes() {
        let plain = |numbers: std::ops::Range<u64>| -> Vec<Filed> {
            numbers.map(|number| no_at(number, "right", false)).collect()
        };
        assert_eq!(left(&plain(10..60), &[], &[200]).len(), 50);
        assert_eq!(left(&plain(10..61), &[], &[200]), [10, 60]);
        let mut both = plain(10..40);
        both.extend(plain(60..90));
        assert_eq!(left(&both, &[], &[50, 200]), [10, 39, 60, 89]);
    }

    /// Those of one clock whose time says nothing hold together, also with a yes between them. Those of
    /// another clock are others.
    #[test]
    fn a_line_gets_few_of_very_many_noes_of_one_unsure_clock() {
        let by = |clock: &str, numbers: std::ops::Range<u64>| -> Vec<Filed> {
            numbers.map(|number| no_at(number, clock, true)).collect()
        };
        assert_eq!(left(&by("one", 10..70), &[], &[40]), [10, 69]);
        let mut both = by("one", 10..40);
        both.extend(by("two", 50..80));
        assert_eq!(left(&both, &[], &[45]), [10, 39, 50, 79]);
    }

    /// What the line itself said as early and as long is enough.
    #[test]
    fn a_line_needs_no_no_between_two_of_its_own() {
        let no = |number| no_at(number, "right", false);
        assert_eq!(left(&[no(10)], &[no(5), no(20)], &[1]), [0; 0]);
        assert_eq!(left(&[no(10)], &[no(5)], &[1]), [10]);
        assert_eq!(left(&[no(10)], &[no(20)], &[1]), [10]);
    }

    /// A yes can have been lost from 3 on and before 6. This no is as early and holds as long, and nothing was
    /// lost after the other one.
    #[test]
    fn a_line_needs_no_no_of_right_after_a_gap() {
        let mut own = no_at(7, "right", false);
        own.heard.first = Some(500);
        for (number, needs) in [(5, [5].as_slice()), (6, &[])] {
            let no = no_at(number, "right", false);
            let found = needed(&[&no], vec![&own], &[], (&[], &[(3, 6)]), 1_000_000);
            assert_eq!(found.iter().map(|no| no.seq).collect::<Vec<_>>(), needs, "{number}");
        }
    }

    /// The same no has another number after a restore, and a yes can have been lost from the first one on.
    /// The line gets the first one.
    #[test]
    fn a_line_needs_the_no_with_which_a_gap_begins() {
        let no = no_at(5, "right", false);
        let mut again = no_at(8, "right", false);
        again.body.time = no.body.time;
        again.heard.clone_from(&no.heard);
        again.hearings.clone_from(&no.hearings);
        let found = needed(&[&no, &again], Vec::new(), &[], (&[], &[(5, 7)]), 1_000_000);
        assert_eq!(found.iter().map(|no| no.seq).collect::<Vec<_>>(), [5]);
    }
}
