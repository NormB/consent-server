// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What becomes of a line when the name on it goes. A no can reach a line through its name alone,
//! and whoever takes the name off asks here, so that none is lost on the way.

use rusqlite::{Connection, OptionalExtension as _, params};

use super::{Change, Filed, Session, Store, heard_of, is_yes, records};
use crate::Error;
use crate::crypto::{PublicKey, random_name};
use crate::error::Refusal;
use crate::model::{About, Act, AnswerWord, Body, Hearings, Refused, TheirNo};
use crate::place::Place;

/// How somebody said a no that stays with a line when the name on it goes.
pub(crate) const NAME_REMOVED: &str = "name-removed";

/// What is needed to read the records of a call, in a change or outside of one.
pub(crate) struct View<'a> {
    db: &'a Connection,
    key: &'a PublicKey,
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

/// The noes that reach a line only through the name on it, as acts that make them noes of this
/// line. They name nobody, so they stay when the name goes. If it was somebody else, only those
/// are its own that were said on it or on another line which that finding names.
///
/// Of those to the same purpose the last one is needed, and after each yes the first one: it says
/// until when that was agreed. Each has its time, and its place before what was agreed to later. One
/// that cannot be read is a no, to all recipients.
pub(crate) fn noes_of_line(
    view: &View<'_>,
    session: &Session,
    place: usize,
    person: &str,
    taken: Option<&Taken>,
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
    let mut theirs: Vec<_> =
        noes().filter(reaches).chain(of_others.filter(|no| no.about != line)).collect();
    theirs.sort_by_key(|no| no.seq);
    let yeses: Vec<u64> =
        records.iter().filter(|one| is_yes(one.body.answer)).map(|one| one.seq).collect();
    let mut own: Vec<_> = noes().filter(|one| one.about == line).collect();
    let mut acts = Vec::new();
    for no in &theirs {
        // One from before it is not enough, also if nobody agreed to anything here since: another
        // copy can have such a yes. What a line says itself is filed after that of its person.
        let is_same = |one: &&Filed| {
            one.body.purpose == no.body.purpose
                && (one.body.recipient.is_none() || one.body.recipient == no.body.recipient)
        };
        let is_after_same_yes = |one: &Filed| {
            let (first, last) = (one.seq.min(no.seq), one.seq.max(no.seq));
            !yeses.iter().any(|yes| (first..=last).contains(yes))
        };
        let has_later = own.iter().copied().filter(is_same).any(|one| one.seq >= no.seq)
            || theirs.iter().copied().filter(is_same).any(|one| one.seq > no.seq);
        // Before the first yes nothing was agreed that it could end, so there a later one is enough.
        let is_first = yeses.iter().all(|yes| *yes > no.seq);
        let has_time = own
            .iter()
            .copied()
            .filter(is_same)
            .any(|one| is_after_same_yes(one) && one.counts_from() <= no.counts_from())
            || is_first
                && theirs
                    .iter()
                    .copied()
                    .filter(is_same)
                    .any(|one| one.seq > no.seq && is_after_same_yes(one));
        if has_later && has_time {
            continue;
        }
        own.push(*no);
        acts.push(Act::No {
            handle: random_name("rec_")?,
            time: no.body.time,
            about: line.clone(),
            purpose: no.body.purpose.clone(),
            recipient: no.body.recipient.clone(),
            answer: no.body.answer,
            prompt: None,
            by: NAME_REMOVED.to_owned(),
            answer_id: no.body.answer().map(ToOwned::to_owned),
            place: Some(Place::of(view.db, no.seq)?),
            all: Some(taken.is_some() && no.about.session() != Some(&session.id)),
            heard: Some(no.hearings.clone()),
            said: None,
        });
    }
    Ok(acts)
}

/// The lines that have the name of a person, each with its call.
pub(crate) fn lines_of(db: &Connection, person: &str) -> Result<Vec<(String, usize)>, Error> {
    let sql = "SELECT session, place FROM party WHERE person = ?1 ORDER BY session, place";
    let mut statement = db.prepare(sql)?;
    let lines = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(lines.collect::<Result<_, _>>()?)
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
        View { db: &self.db, key: self.signer.public(), is_test: self.is_test }
    }

    /// The act that erases a person, after those in which each line here got its own noes. Another
    /// copy of the database can have calls that this one does not. There the acts about the person
    /// are blank then, so this one says what was in them that such a line needs.
    pub(crate) fn erasure(&self, person: &str, code: String, keep: bool) -> Result<Act, Refusal> {
        let is_elsewhere = |session: &str| -> Result<bool, Error> {
            let sql = "SELECT NOT EXISTS (SELECT 1 FROM session WHERE id = ?1)";
            Ok(self.db.prepare_cached(sql)?.query_row([session], |row| row.get(0))?)
        };
        let (mut blanks, mut lines) = (Vec::new(), Vec::new());
        let mut noes = Vec::<TheirNo>::new();
        let mut add = |session: Option<String>, what: Refused, time, heard| -> Result<(), Error> {
            if !session.as_deref().map_or(Ok(true), is_elsewhere)? {
                return Ok(());
            }
            let said = said_of(&self.db, &what.handle)?;
            let heard = heard_of(&self.db, &what.handle)?.or(heard).map(|one| one.to_log());
            noes.push(TheirNo { session, what, time: Some(time), heard, said });
            Ok(())
        };
        for (number, act) in self.acts_naming(person)? {
            blanks.push(number);
            match act {
                Act::TakenFor { session, party, .. } if is_elsewhere(&session)? => {
                    lines.push((session, party));
                }
                Act::No { handle, time, about, purpose, recipient, said, heard, .. } => {
                    let time = said.unwrap_or(time);
                    let session = about.session().map(ToOwned::to_owned);
                    add(session, Refused { handle, purpose, recipient }, time, heard)?;
                }
                // A NO to a question is in the act of the dispute that it opened.
                Act::Dispute { session: Some(session), time, refused, heard, .. } => {
                    for what in refused {
                        add(Some(session.clone()), what, time, heard.clone())?;
                    }
                }
                _ => {}
            }
        }
        let sql = "SELECT EXISTS (SELECT 1 FROM objection WHERE person = ?1 AND overruled IS NULL)";
        let objects = self.db.query_row(sql, [person], |row| row.get(0))?;
        Ok(Act::Erase { person: code, keep, blanks, lines, noes, objects })
    }
}

impl Change<'_> {
    fn view(&self) -> View<'_> {
        View { db: &self.db, key: self.signer.public(), is_test: self.is_test }
    }

    /// Before a person is erased, each line with their name gets the noes that reach it through
    /// that. The lines that were here when it was done first have them already.
    pub(super) fn keep_noes(
        &mut self,
        person: &str,
        lines: &[(String, usize)],
        noes: &[TheirNo],
        objects: bool,
    ) -> Result<(), Refusal> {
        for (session, place) in lines {
            let sql = "UPDATE party SET person = ?3 WHERE session = ?1 AND place = ?2
                AND person IS NULL";
            self.db.execute(sql, params![session, place, person])?;
        }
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
        for (session, party) in lines_of(&self.db, person)? {
            let call = self.session(&session)?;
            for act in noes_of_line(&self.view(), &call, party, person, None)? {
                self.apply(&act)?;
            }
            let sql = "SELECT EXISTS (SELECT 1 FROM objection WHERE session = ?1 AND party = ?2)";
            if objects && !self.db.query_row(sql, params![session, party], |row| row.get(0))? {
                let about = About::Participant { session, party };
                self.object(&random_name("obj_")?, self.now, &about)?;
            }
        }
        Ok(())
    }
}
