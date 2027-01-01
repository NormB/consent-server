// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What a yes for less takes away in a copy that lacks it.

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::json;

use super::{Change, Session, Store, person_code};
use crate::Error;
use crate::crypto::random_name;
use crate::error::Refusal;
use crate::json_error;
use crate::model::{
    About, Act, AnswerWord, Body, DAY_MS, DetailWord, Hearings, LessWord, MAX_DAYS, Mark, Refused,
    word,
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
                why: LessWord::NameGoes,
                heard: None,
                began: None,
            })
        })?;
        Ok(acts.collect::<Result<_, _>>()?)
    }

    /// Whether a yes on file is for more than the yes of this act, and is reached by it.
    pub(crate) fn has_yes_for_more(&self, act: &Act) -> Result<bool, Error> {
        Ok(!for_more(&self.db, act)?.is_empty())
    }

    /// Whether this act takes something away: a yes for more counts where it reaches, and no later one on
    /// file is for as little there already.
    pub(crate) fn takes_away(&self, act: &Act) -> Result<bool, Error> {
        let Act::CutDown { about, since, .. } = act else { return Ok(false) };
        let mut left = for_more(&self.db, act)?;
        let sql = "SELECT void OR ends_for IS 0 FROM record WHERE seq = ?1";
        let mut is_over = self.db.prepare_cached(sql)?;
        for at in (0..left.len()).rev() {
            if is_over.query_row([left[at]], |row| row.get(0))? {
                left.remove(at);
            }
        }
        if left.is_empty() {
            return Ok(false);
        }
        let sql = "SELECT began FROM session WHERE id = ?1";
        let first = about.session().map_or(Ok(Some(*since)), |call| {
            self.db.prepare_cached(sql)?.query_row([call], |row| row.get(0)).optional()
        })?;
        for (number, less) in self.as_little(act)? {
            let Act::CutDown { about: of, since, .. } = &less else { continue };
            // One for a call alone says nothing of another call, and one for all calls nothing of an
            // earlier one.
            let is_as_far = match of.session() {
                Some(call) => about.session() == Some(call),
                None => first.is_some_and(|first: u64| *since <= first),
            };
            if !is_as_far {
                continue;
            }
            let limited = for_more(&self.db, &less)?;
            left.retain(|seq| *seq > number || !limited.contains(seq));
        }
        Ok(!left.is_empty())
    }

    /// Whether a yes on file says no more than this act, for the same line or person.
    pub(crate) fn says_less(&self, act: &Act) -> Result<bool, Error> {
        Ok(!self.as_little(act)?.is_empty())
    }

    /// The yeses that say no more than this act, each with its number and as an act of its own.
    fn as_little(&self, act: &Act) -> Result<Vec<(u64, Act)>, Error> {
        let Act::CutDown { about, purpose, detail, until, .. } = act else {
            return Ok(Vec::new());
        };
        let person = match about {
            About::Participant { session, party } => name_of(&self.db, session, *party)?,
            About::Person { person, .. } => Some(person.clone()),
        };
        let sql = "SELECT r.seq, r.session, r.party, r.person, e.body ->> '$.record.recipient',
                e.body ->> '$.record.detail', e.body ->> '$.record.until', coalesce(r.since, s.began, 0)
            FROM record r JOIN event e USING (seq)
            LEFT JOIN session s ON s.id = coalesce(r.session, r.origin)
            WHERE r.seq IN (SELECT seq FROM record WHERE session = ?1
                    UNION SELECT seq FROM record WHERE person = ?3)
                AND (r.person = ?3 OR r.person IS NULL AND (?2 IS NULL OR r.party = ?2))
                AND NOT r.void AND r.purpose = ?4
                AND e.body ->> '$.record.answer' = 'given'
                AND e.body ->> '$.record.until' <= ?5
                AND (NOT ?6 OR e.body ->> '$.record.detail' = 'summary')";
        let is_part = *detail == DetailWord::Summary;
        let values = params![about.session(), about.party(), person, purpose, until, is_part];
        let mut statement = self.db.prepare_cached(sql)?;
        let found = statement.query_map(values, |row| {
            let session: Option<String> = row.get(1)?;
            let about = match (row.get(3)?, &session, row.get(2)?) {
                (None, Some(session), Some(party)) => {
                    About::Participant { session: session.clone(), party }
                }
                (person, ..) => About::Person { person: person.unwrap_or_default(), session },
            };
            let is_summary = row.get::<_, Option<String>>(5)?.is_some_and(|it| it == "summary");
            let act = Act::CutDown {
                about,
                purpose: purpose.clone(),
                recipient: row.get(4)?,
                detail: if is_summary { DetailWord::Summary } else { DetailWord::Full },
                until: row.get(6)?,
                since: row.get(7)?,
                why: LessWord::Filed,
                heard: None,
                began: None,
            };
            Ok((row.get(0)?, act))
        })?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// The other calls with this person that began when this one did, or later.
    pub(crate) fn calls_since(&self, person: &str, call: &Session) -> Result<Vec<String>, Error> {
        let sql = "SELECT DISTINCT s.id FROM party p JOIN session s ON s.id = p.session
            WHERE p.person = ?1 AND s.began >= ?2 AND s.id IS NOT ?3 ORDER BY s.began, s.id";
        let mut statement = self.db.prepare_cached(sql)?;
        let calls = statement.query_map(params![person, call.began, call.id], |row| row.get(0))?;
        Ok(calls.collect::<Result<_, _>>()?)
    }

    pub(crate) fn has_record(&self, handle: &str) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM record WHERE handle = ?1)";
        Ok(self.db.prepare_cached(sql)?.query_row([handle], |row| row.get(0))?)
    }
}

impl Change<'_> {
    /// Each yes for more that this one reached ends, for each call from its own on. Those for this call
    /// alone, if it was for this call alone.
    pub(super) fn end_for_more(&mut self, act: &Act) -> Result<(), Refusal> {
        let Act::CutDown { about, since, why, .. } = act else { return Ok(()) };
        let is_here = if about.session().is_some() { "session IS NOT NULL" } else { "true" };
        let sql = format!(
            "UPDATE record SET ends_for = ?2
            WHERE seq = ?1 AND {is_here} AND (ends_for IS NULL OR ends_for > ?2)"
        );
        let mut count = 0;
        for seq in for_more(&self.db, act)? {
            count += self.db.prepare_cached(&sql)?.execute([seq, *since])?;
        }
        if count > 0 {
            self.event(CUT_DOWN, &json!({}))?;
            self.touch(about.session(), about.person())?;
        }
        if *why == LessWord::Refused {
            self.keep_less(act)?;
        }
        Ok(())
    }

    /// Nothing on file here says this one for all calls, and a line can get the name later.
    fn keep_less(&mut self, act: &Act) -> Result<(), Refusal> {
        let mut less = act.clone();
        // One that ends at 0 is no yes: it ends what came by a clock that was ahead.
        let Act::CutDown { about, until: 1.., heard, .. } = &mut less else { return Ok(()) };
        let About::Person { person, session: None } = &*about else { return Ok(()) };
        let code = person_code(self.keys, person);
        *about = About::Person { person: code.clone(), session: None };
        heard.get_or_insert_with(|| Hearings::old(self.now));
        let mark = Mark { less: vec![less], name_only: true, ..Mark::default() };
        self.mark(&code, &mark)
    }

    /// Before the name of an erased person goes: what they said for less ends what was for more and is older.
    /// A database that has the yes for less itself needs nothing of it.
    pub(super) fn end_by_erased(&mut self, act: &Act, person: &str) -> Result<(), Refusal> {
        let mut less = act.clone();
        let Act::CutDown { about: About::Person { person: id, session }, .. } = &mut less else {
            return Ok(());
        };
        person.clone_into(id);
        if session.is_some() {
            return self.cut_down(&less).map(drop);
        }
        let Act::CutDown { purpose, recipient, detail, until, since, heard, .. } = &less else {
            return Ok(());
        };
        let sql = "SELECT EXISTS (SELECT 1 FROM record r JOIN event e USING (seq)
            WHERE r.session IS NULL AND r.person = ?1 AND r.purpose = ?2
                AND e.body ->> '$.record.answer' = 'given'
                AND e.body ->> '$.record.recipient' IS ?3
                AND e.body ->> '$.record.detail' = ?4 AND e.body ->> '$.record.until' = ?5)";
        let values = params![person, purpose, recipient, word(detail), until];
        if self.db.prepare_cached(sql)?.query_row(values, |row| row.get(0))? {
            return Ok(());
        }
        let said = heard.as_ref().and_then(|heard| heard.told().earliest()).unwrap_or(self.now);
        let sql = "UPDATE record SET ends_for = min(coalesce(ends_for, ?2), ?2)
            WHERE seq = ?1 AND (SELECT e.time FROM event e WHERE e.seq = ?1) <= ?3";
        for seq in for_more(&self.db, &less)? {
            self.db.prepare_cached(sql)?.execute(params![seq, since, said])?;
        }
        Ok(())
    }

    /// This line got the name of a person who said before, in a yes that could not be filed, that it is
    /// for less in all calls. What the line itself agreed to until then ends with it.
    pub(super) fn end_for_name(
        &self,
        (session, party): (&str, usize),
        person: &str,
        code: &str,
    ) -> Result<(), Refusal> {
        let sql = "SELECT words FROM mark WHERE person = ?1 AND words ->> '$.less' IS NOT NULL";
        let words: Option<String> = self.db.query_row(sql, [code], |row| row.get(0)).optional()?;
        let Some(words) = words else { return Ok(()) };
        let mark: Mark = serde_json::from_str(&words)
            .map_err(|error| Error::new(json_error::problem(&error)))?;
        let sql = "UPDATE record SET ends_for = min(coalesce(ends_for, ?2), ?2)
            WHERE seq = ?1 AND session = ?3 AND party = ?4 AND person IS NULL
                AND (SELECT e.time FROM event e WHERE e.seq = ?1) <= ?5";
        for mut less in mark.less {
            let Act::CutDown { about, since, heard, began, .. } = &mut less else { continue };
            *since = began.unwrap_or(*since);
            *about = About::Person { person: person.to_owned(), session: None };
            let (since, said) = (*since, heard.as_ref().and_then(|one| one.told().earliest()));
            let said = said.unwrap_or(self.now);
            for seq in for_more(&self.db, &less)? {
                self.db.execute(sql, params![seq, since, session, party, said])?;
            }
        }
        Ok(())
    }

    /// The call stays as long as with the yes for less, if somebody filed that. This copy can need no no in
    /// its place, and then nothing else says so.
    pub(super) fn keep_end(&self, act: &Act) -> Result<(), Refusal> {
        if let Act::CutDown { about, until, why: LessWord::Filed | LessWord::NameGoes, .. } = act {
            let sql = "UPDATE session SET ends = max(ends, ?2) WHERE id = ?1";
            self.db.execute(sql, params![about.session(), until])?;
        }
        Ok(())
    }

    /// The yes for less is not in this copy, so what was for more ends. One for this call alone is a
    /// no in its place: what it reached can be for other calls too, and there it goes on. Returns
    /// whether a line that gets the name of the person later still needs it.
    pub(super) fn cut_down(&mut self, act: &Act) -> Result<bool, Refusal> {
        let Act::CutDown { about, purpose, recipient, detail, until, since, why, heard, .. } = act
        else {
            return Ok(false);
        };
        let Some(session) = about.session() else {
            self.end_for_more(act)?;
            self.keep_less(act)?;
            return Ok(true);
        };
        // The act can come from a closing, and then the yes itself can be here: it says the same.
        let sql = "SELECT EXISTS (SELECT 1 FROM record r JOIN event e USING (seq)
            WHERE ((r.session = ?1 AND r.party = ?2) OR (r.origin = ?1 AND r.line = ?2))
                AND r.purpose = ?3 AND e.body ->> '$.record.answer' = 'given'
                AND e.body ->> '$.record.recipient' IS ?4
                AND e.body ->> '$.record.detail' = ?5 AND e.body ->> '$.record.until' = ?6)";
        let values = params![session, about.party(), purpose, recipient, word(detail), until];
        if self.db.prepare_cached(sql)?.query_row(values, |row| row.get(0))? {
            return Ok(false);
        }
        // Whoever gets the name of this line has said it too.
        let is_without_name = match about.party() {
            Some(_) if *why == LessWord::NameGoes => true,
            Some(party) => name_of(&self.db, session, party)?.is_none(),
            None => false,
        };
        let is_needed = is_without_name || !for_more(&self.db, act)?.is_empty();
        if !is_needed || !self.has_data_of(session)? {
            return Ok(about.person().is_some());
        }
        let handle = random_name("rec_")?;
        let what = Refused { handle, purpose: purpose.clone(), recipient: recipient.clone() };
        // When it was said the act of a filed one does not tell, but it was in this call.
        let heard = heard.clone().filter(|_| *why == LessWord::Refused);
        let time = heard.as_ref().and_then(|heard| heard.told().earliest()).unwrap_or(*since);
        let body = Body::no(what, AnswerWord::Withdrawn, time, CUT_DOWN.to_owned());
        self.file_no(about.clone(), body, &heard.unwrap_or_else(|| Hearings::old(*since)))?;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::SigningAlgorithm;

    /// A yes of John to the recording of all calls: its number, how much, and until when.
    fn says(store: &Store, number: u64, detail: &str, until: u64) {
        let body = json!({"record": {"answer": "given", "detail": detail, "until": until}});
        let sql =
            "INSERT INTO event (seq, time, body, code, chain) VALUES (?1, 1000, ?2, x'00', x'00')";
        store.db.execute(sql, params![number, body.to_string()]).expect("an entry");
        let sql = "INSERT INTO record (seq, handle, purpose, person, salt, since)
            VALUES (?1, ?1, 'record', 'john', x'00', 0)";
        store.db.execute(sql, [number]).expect("a record");
    }

    /// A yes for less takes something away if one for more counts, and no later one says as little.
    #[test]
    fn a_yes_for_less_takes_away_what_no_other_one_has_taken() {
        let place = std::env::temp_dir().join(format!("consent-takes-away-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        super::super::init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let less = Act::CutDown {
            about: About::Person { person: "john".to_owned(), session: None },
            purpose: "record".to_owned(),
            recipient: None,
            detail: DetailWord::Summary,
            until: 9000,
            since: 0,
            why: LessWord::Filed,
            heard: None,
            began: None,
        };
        let asks = |store: &Store| {
            let says_less = store.says_less(&less).expect("an answer");
            (store.takes_away(&less).expect("an answer"), says_less)
        };
        assert_eq!(asks(&store), (false, false));
        // All of it for a shorter time is more than a summary.
        says(&store, 101, "full", 5000);
        assert_eq!(asks(&store), (true, false));
        says(&store, 102, "summary", 9000);
        assert_eq!(asks(&store), (false, true));
        says(&store, 103, "full", 9000);
        assert_eq!(asks(&store), (true, true));

        // It waits for a line that gets the name later, and says no to nothing.
        store.stop(1000, &[], |change| change.cut_down(&less)).expect("filed");
        let sql = "SELECT words FROM mark WHERE person = ?1";
        let code = person_code(&store.keys, "john");
        let words: String = store.db.query_row(sql, [code], |row| row.get(0)).expect("a mark");
        let mark: Mark = serde_json::from_str(&words).expect("a mark");
        assert!(mark.name_only && mark.less.len() == 1 && mark.purposes.is_empty(), "{mark:?}");
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }
}
