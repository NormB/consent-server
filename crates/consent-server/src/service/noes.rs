// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Whom a no reaches: a line, and the person whose name it has. Whoever does not file a no again
//! asks here, so that none is lost on the way.

use rusqlite::OptionalExtension as _;

use super::party;
use crate::error::Refusal;
use crate::model::{About, Act, Body, DetailWord, Hearings, Proof};
use crate::store::{Filed, NAME_REMOVED, Session, Store, is_yes};

fn is_staff(store: &Store, person: &str) -> Result<bool, Refusal> {
    let sql = "SELECT staff FROM person WHERE id = ?1";
    Ok(store.db().query_row(sql, [person], |row| row.get(0)).optional()?.unwrap_or(false))
}

/// The person whom a line was taken for, if a stop from this line reaches them. A
/// member of staff is reached only with a login. A closed server stores none, and gives no yes.
pub(super) fn reached<'a>(
    store: &Store,
    session: &'a Session,
    place: usize,
) -> Result<Option<&'a str>, Refusal> {
    let line = party(session, place)?;
    let Some(person) = line.person.as_deref() else { return Ok(None) };
    let is_reached = store.closed.is_some()
        || !is_staff(store, person)?
        || line.link.contains(&Proof::StaffLogin);
    Ok(is_reached.then_some(person))
}

/// The persons for whom a no of a line is one too: in this call each line with the same name, and
/// in all of them if it is `for_all` and the person is reached.
pub(super) fn person_of(
    store: &Store,
    session: &Session,
    place: usize,
    for_all: bool,
) -> Result<Option<About>, Refusal> {
    let is_reached = for_all && reached(store, session, place)?.is_some();
    let person = party(session, place)?.person.clone();
    Ok(person
        .map(|person| About::Person { person, session: (!is_reached).then(|| session.id.clone()) }))
}

/// A yes that is about to be filed.
pub(super) struct NewYes<'a> {
    pub(super) about: &'a About,
    pub(super) line: usize,
    pub(super) purpose: &'a str,
    pub(super) recipient: Option<&'a str>,
    /// When it was said. For one by a code: when it was asked for.
    pub(super) at: u64,
}

impl NewYes<'_> {
    fn is_same(&self, one: &Filed) -> bool {
        is_yes(one.body.answer)
            && one.about == *self.about
            && one.body.purpose == self.purpose
            && one.body.recipient.as_deref() == self.recipient
    }

    /// It was said at the same time in the same call. The request can have come twice, or with other
    /// words.
    fn is_as_late(&self, one: &Filed, call: &str) -> bool {
        let here = one.heard.here.as_ref();
        self.is_same(one) && here.is_some_and(|(at, own)| *at == self.at && own == call)
    }

    /// What it and each other yes of the same time allow: nobody can say which was the last one.
    pub(super) fn narrowed(
        &self,
        records: &[Filed],
        call: &str,
        until: u64,
        detail: DetailWord,
    ) -> (u64, DetailWord) {
        let others = records.iter().filter(|one| self.is_as_late(one, call));
        others.fold((until, detail), |(until, detail), one| {
            let is_summary = one.body.detail == Some(DetailWord::Summary);
            let detail = if is_summary { DetailWord::Summary } else { detail };
            (one.body.until.map_or(until, |other| other.min(until)), detail)
        })
    }

    /// The record of it, if one that says the same came before.
    pub(super) fn known<'a>(
        &self,
        records: &'a [Filed],
        call: &str,
        says_the_same: impl Fn(&Body) -> bool,
    ) -> Option<&'a Filed> {
        records.iter().find(|one| self.is_as_late(one, call) && says_the_same(&one.body))
    }

    /// Whether something was said after it, or can have been, that it must not end: a no to its
    /// purpose or one of the `sources`, or a later yes in its place.
    pub(super) fn is_too_early(
        &self,
        records: &[Filed],
        session: &Session,
        sources: &[&str],
        call: &str,
    ) -> bool {
        records.iter().any(|one| {
            if is_yes(one.body.answer) {
                let here = one.heard.here.as_ref();
                return self.is_same(one) && here.is_some_and(|(at, _)| *at > self.at);
            }
            let recipient = one.body.recipient.as_deref();
            sources.contains(&one.body.purpose.as_str())
                && (recipient.is_none() || recipient == self.recipient)
                && one.is_near_line(Some(self.line), self.about.person(), session)
                && !one.heard.is_before(self.at, call)
        })
    }
}

/// Why such a yes is not filed.
pub(super) fn too_early() -> Refusal {
    let text = "a no or another answer was said after this yes, or in another way less than 10 \
                seconds before it, or 20 in another call, so the yes is not filed. Ask again: a \
                later yes counts";
    Refusal::new(409, "said-before", text)
}

/// Puts what a line says itself after what its person says with it. Then the line has a no that is
/// as late, and needs no other one when the name goes.
pub(super) fn line_last(acts: &mut [Act]) {
    acts.sort_by_key(|act| matches!(act, Act::No { about, .. } if about.party().is_some()));
}

/// What is on file for a line and its person, for whoever wants to know whether a no says anything
/// new.
#[derive(Default)]
pub(super) struct Said {
    records: Vec<Filed>,
    /// The last yes of this call or person, and the last one of all.
    own: u64,
    last_yes: u64,
}

impl Said {
    /// It is empty if a record cannot be read, or if the stop log may lack something: then the
    /// stop is filed again.
    pub(super) fn read(store: &Store, session: &Session, person: Option<&str>) -> Self {
        if store.closed.is_some() {
            return Self::default();
        }
        let read = || {
            let records = store.records(session, None)?;
            let yeses = records.iter().filter(|one| is_yes(one.body.answer)).map(|one| one.seq);
            let own = yeses.max().unwrap_or_default();
            let own = own.max(person.map_or(Ok(0), |person| store.last_yes_of(person))?);
            Ok::<_, crate::Error>(Self { records, own, last_yes: store.last_yes })
        };
        read().unwrap_or_else(|error| {
            eprintln!("consent-server: {error}. The stop is filed all the same");
            Self::default()
        })
    }

    /// The noes from after the last yes of this line or person.
    pub(super) fn noes(&self) -> impl Iterator<Item = &Filed> {
        self.records.iter().filter(|one| one.seq > self.own)
    }

    /// Whether there was a yes since a no, whoever gave it. It can still be said who is on a line,
    /// here or in another call, and a name can turn out to be wrong. So this no has to be later
    /// than that yes if it is said again.
    pub(super) const fn is_older(&self, no: &Filed) -> bool {
        no.seq < self.last_yes
    }

    /// Whether the stop log has to have that this no was said again: it is later now than some yes,
    /// or than a question whose answer can still come.
    pub(super) fn is_later(&self, no: &Filed, heard: &Hearings) -> bool {
        let mut all = no.hearings.clone();
        all.hear(heard);
        self.is_older(no) || all != no.hearings
    }

    /// The no that says all that this one would. One to all recipients does so only if there was no
    /// yes since: that it is said again to one of them does not say it to the others. One of a line
    /// for `all` calls says more than one for its own. One that a name left behind can be from a
    /// restore, and then the stop log does not know it.
    ///
    /// One of a person for all calls that was said on another line than this one is not the same: if
    /// this line turns out to be somebody else, that is theirs and stays with them.
    pub(super) fn find(
        &self,
        line: usize,
        about: &About,
        purpose: &str,
        recipient: Option<&str>,
        all: bool,
    ) -> Option<&Filed> {
        let is_other = |one: &Filed| recipient != one.body.recipient.as_deref();
        let is_said_here = |one: &Filed| {
            self.records.iter().any(|own| {
                own.about.party() == Some(line)
                    && own.body.by != NAME_REMOVED
                    && own.body.answer().is_some()
                    && own.body.answer() == one.body.answer()
            })
        };
        let found = |is_wider: bool| {
            self.noes().filter(move |one| {
                let is_same = one.about == *about;
                // One of a person for all calls is also one for this call.
                let is_for_all = one.about.person().is_some()
                    && one.about.person() == about.person()
                    && one.since == Some(0);
                // One that a name left behind is not enough. Which lines get one depends on the copy
                // in which an erasure is done, so another copy can lack it. That it was said again
                // would be lost there, and a yes of that copy would count.
                !is_yes(one.body.answer)
                    && one.body.by != NAME_REMOVED
                    && one.body.purpose == purpose
                    && (is_same || (is_wider && is_for_all))
                    && (about.session().is_some() || (is_for_all && is_said_here(one)))
                    && (one.body.all || !all || about.party().is_none())
            })
        };
        found(false).filter(|one| !is_other(one)).last().or_else(|| {
            let mut wider = found(true).filter(|one| !self.is_older(one));
            wider.find(|one| one.body.recipient.is_none() || !is_other(one))
        })
    }
}
