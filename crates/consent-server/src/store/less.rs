// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What a yes for less takes away in a copy that lacks it.

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;

use super::{Change, Session, Store};
use crate::Error;
use crate::crypto::random_name;
use crate::error::Refusal;
use crate::model::{
    About, Act, AnswerWord, Body, DAY_MS, DetailWord, Hearings, LessWord, MAX_DAYS, Refused, word,
};

/// What is told by a no that stands for a yes for less.
pub(crate) const CUT_DOWN: &str = "cut-down";

/// The yeses for more that an act reaches. One for all calls reaches the calls that began since then,
/// and that of a release, which has no such time, only what was for all calls and this recipient.
const FOR_MORE: &str = "SELECT r.seq FROM record r JOIN event e USING (seq)
    LEFT JOIN party p ON p.session = r.session AND p.place = r.party
    WHERE r.seq IN (
            SELECT seq FROM record WHERE session = ?1
            UNION ALL SELECT seq FROM record WHERE person = ?3
            UNION ALL SELECT o.seq FROM party q JOIN record o
                ON o.session = q.session AND o.party = q.place WHERE q.person = ?3)
        AND r.purpose = ?4
        AND e.body ->> '$.record.answer' = 'given'
        AND (e.body ->> '$.record.recipient' IS ?5 OR (?8 > 0
            AND (?5 IS NULL OR e.body ->> '$.record.recipient' IS NULL)))
        AND (coalesce(e.body ->> '$.record.until', ?6 + 1) > ?6
            OR (?7 AND e.body ->> '$.record.detail' IS NOT 'summary'))
        AND CASE WHEN ?1 IS NULL
            THEN (r.session IS NULL AND r.person = ?3) OR (?8 > 0 AND ?3 IN (r.person, p.person)
                AND EXISTS (SELECT 1 FROM session s WHERE s.id = r.session AND s.began >= ?8))
            ELSE coalesce(r.session = ?1, true)
                AND (coalesce(r.party = ?2, false) OR coalesce(r.person = ?3, false)
                    OR (?2 IS NULL AND coalesce(p.person = ?3, false)))
            END";

/// Who is taken to be on a line.
fn name_of(db: &Connection, session: &str, party: usize) -> Result<Option<String>, Error> {
    let sql = "SELECT person FROM party WHERE session = ?1 AND place = ?2";
    let name = db.prepare_cached(sql)?.query_row(params![session, party], |row| row.get(0));
    Ok(name.optional()?.flatten())
}

/// The numbers of the yeses for more that this one reaches.
fn for_more(db: &Connection, act: &Act) -> Result<Vec<u64>, Error> {
    let Act::CutDown { about, purpose, recipient, detail, until, since, .. } = act else {
        return Ok(Vec::new());
    };
    let person = match about {
        About::Participant { session, party } => name_of(db, session, *party)?,
        About::Person { person, .. } => Some(person.clone()),
    };
    let (session, party) = (about.session(), about.party());
    let is_part = *detail == DetailWord::Summary;
    let values = params![session, party, person, purpose, recipient, until, is_part, since];
    let mut statement = db.prepare_cached(FOR_MORE)?;
    let found = statement.query_map(values, |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok(found)
}

impl Store {
    /// What was asked on a line that has the name of a person who was not there, for less than all: in
    /// this name, or of the line itself. The line has said it all the same, and a copy from before that
    /// has to know it without the name. What the line said later to the same counts in its place.
    pub(crate) fn less_of_line(
        &self,
        session: &Session,
        party: usize,
        person: &str,
    ) -> Result<Vec<Act>, Error> {
        let sql = "SELECT r.purpose, e.body ->> '$.record.recipient',
                e.body ->> '$.record.detail', e.body ->> '$.record.until'
            FROM record r JOIN event e USING (seq)
            WHERE NOT r.void
                AND ((r.person = ?3 AND r.origin = ?1 AND r.line = ?2)
                    OR (r.person IS NULL AND r.session = ?1 AND r.party = ?2))
                AND NOT EXISTS (SELECT 1 FROM record l JOIN event n USING (seq)
                    WHERE l.session = ?1 AND l.party = ?2 AND l.person IS NULL
                        AND r.person IS NULL AND l.seq > r.seq AND l.purpose = r.purpose
                        AND n.body ->> '$.record.recipient' IS e.body ->> '$.record.recipient')
                AND e.body ->> '$.record.answer' = 'given'
                AND (e.body ->> '$.record.detail' = 'summary'
                    OR e.body ->> '$.record.until' < e.time + ?4)
            ORDER BY r.seq";
        let mut statement = self.db.prepare_cached(sql)?;
        let values = params![session.id, party, person, MAX_DAYS * DAY_MS];
        let acts = statement.query_map(values, |row| {
            let is_whole = row.get::<_, String>(2)? == "full";
            Ok(Act::CutDown {
                about: About::Participant { session: session.id.clone(), party },
                purpose: row.get(0)?,
                recipient: row.get(1)?,
                detail: if is_whole { DetailWord::Full } else { DetailWord::Summary },
                until: row.get(3)?,
                since: session.began,
                why: LessWord::Filed,
                heard: None,
            })
        })?;
        Ok(acts.collect::<Result<_, _>>()?)
    }

    /// Whether a yes on file is for more than the yes of this act, and is reached by it.
    pub(crate) fn has_yes_for_more(&self, act: &Act) -> Result<bool, Error> {
        Ok(!for_more(&self.db, act)?.is_empty())
    }
}

impl Change<'_> {
    /// Each yes for more that this one reached ends, for each call from its own on. Those for this call
    /// alone, if it was for this call alone.
    pub(super) fn end_for_more(&mut self, act: &Act) -> Result<(), Refusal> {
        let Act::CutDown { about, since, .. } = act else { return Ok(()) };
        let is_here = if about.session().is_some() { "session IS NOT NULL" } else { "true" };
        let sql = format!(
            "UPDATE record SET ends_for = min(coalesce(ends_for, ?2), ?2)
            WHERE seq = ?1 AND {is_here}"
        );
        let mut count = 0;
        for seq in for_more(&self.db, act)? {
            count += self.db.prepare_cached(&sql)?.execute([seq, *since])?;
        }
        if count > 0 {
            self.event(CUT_DOWN, &json!({}))?;
            self.touch(about.session(), about.person())?;
        }
        Ok(())
    }

    /// The yes for less is not in this copy, so what was for more ends. One for this call alone is a
    /// no in its place: what it reached can be for other calls too, and there it goes on.
    pub(super) fn cut_down(&mut self, act: &Act) -> Result<(), Refusal> {
        let Act::CutDown { about, purpose, recipient, detail, until, since, .. } = act else {
            return Ok(());
        };
        let Some(session) = about.session() else { return self.end_for_more(act) };
        // The act can come from a closing, and then the yes itself can be here: it says the same.
        let sql = "SELECT EXISTS (SELECT 1 FROM record r JOIN event e USING (seq)
            WHERE ((r.session = ?1 AND r.party = ?2) OR (r.origin = ?1 AND r.line = ?2))
                AND r.purpose = ?3 AND e.body ->> '$.record.answer' = 'given'
                AND e.body ->> '$.record.recipient' IS ?4
                AND e.body ->> '$.record.detail' = ?5 AND e.body ->> '$.record.until' = ?6)";
        let values = params![session, about.party(), purpose, recipient, word(detail), until];
        if self.db.prepare_cached(sql)?.query_row(values, |row| row.get(0))? {
            return Ok(());
        }
        // Whoever gets the name of this line has said it too.
        let is_without_name = match about.party() {
            Some(party) => name_of(&self.db, session, party)?.is_none(),
            None => false,
        };
        let is_needed = is_without_name || !for_more(&self.db, act)?.is_empty();
        if !is_needed || !self.has_data_of(session)? {
            return Ok(());
        }
        let handle = random_name("rec_")?;
        let what = Refused { handle, purpose: purpose.clone(), recipient: recipient.clone() };
        // When it was said the act does not tell, but it was in this call.
        let body = Body::no(what, AnswerWord::Withdrawn, *since, CUT_DOWN.to_owned());
        self.file_no(about.clone(), body, &Hearings::old(*since))
    }
}
