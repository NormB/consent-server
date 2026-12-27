// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! How a no reaches a line: as its own one, or through the name on it. Whoever takes a name off a
//! line or does not file a no again asks here, so that none is lost on the way.

use rusqlite::OptionalExtension as _;

use super::party;
use crate::crypto::random_name;
use crate::error::Refusal;
use crate::model::{About, Act, Proof};
use crate::store::{Filed, Session, Store, is_yes};

fn is_staff(store: &Store, person: &str) -> Result<bool, Refusal> {
    let sql = "SELECT staff FROM person WHERE id = ?1";
    Ok(store.db().query_row(sql, [person], |row| row.get(0)).optional()?.unwrap_or(false))
}

/// The person whom a line was taken for, if a stop from this line reaches them. A
/// member of staff is reached only with a login.
pub(super) fn reached<'a>(
    store: &Store,
    session: &'a Session,
    place: usize,
) -> Result<Option<&'a str>, Refusal> {
    let line = party(session, place)?;
    let Some(person) = line.person.as_deref() else { return Ok(None) };
    let is_reached = !is_staff(store, person)? || line.link.contains(&Proof::StaffLogin);
    Ok(is_reached.then_some(person))
}

/// The noes that reach a line only through the name on it, as acts that make them noes of this
/// line. They name nobody, so they stay when the name goes. With `of_call_alone` those for all
/// calls of the person are left out: it was somebody else on the line, who has not said them.
///
/// Each has the time of the first one, and its place before what this line agreed to later. One
/// that cannot be read is a no, to all recipients.
pub(super) fn noes_of_line(
    store: &Store,
    session: &Session,
    place: usize,
    person: &str,
    of_call_alone: bool,
) -> Result<Vec<Act>, Refusal> {
    let records = store.records_in_doubt(session)?;
    let line = About::Participant { session: session.id.clone(), party: place };
    let is_no = |one: &&Filed| !is_yes(one.body.answer);
    let yeses = records.iter().filter(|one| one.about == line && is_yes(one.body.answer));
    let last_yes = yeses.map(|one| one.seq).max().unwrap_or_default();
    let reaches = |no: &&Filed| {
        no.about.person() == Some(person)
            && no.about.session().map_or(!of_call_alone, |call| call == session.id)
    };
    // In the same answer the line said it for itself too.
    let is_said = |no: &Filed| {
        records.iter().filter(is_no).any(|one| {
            one.about == line
                && one.body.answer() == no.body.answer()
                && one.body.purpose == no.body.purpose
                && (one.body.recipient.is_none() || one.body.recipient == no.body.recipient)
        })
    };
    let mut acts = Vec::new();
    for no in records.iter().filter(is_no).filter(reaches).filter(|no| !is_said(no)) {
        acts.push(Act::No {
            handle: random_name("rec_")?,
            time: no.body.time,
            about: line.clone(),
            purpose: no.body.purpose.clone(),
            recipient: no.body.recipient.clone(),
            answer: no.body.answer,
            prompt: None,
            by: "name-removed".to_owned(),
            answer_id: no.body.answer().map(ToOwned::to_owned),
            stands_at: (last_yes > no.seq).then_some(no.seq),
        });
    }
    Ok(acts)
}

/// What is on file for a line and its person, for whoever wants to know whether a no says anything
/// new.
#[derive(Default)]
pub(super) struct Said {
    records: Vec<Filed>,
    /// The last yes of this call or person, the last one that a no for this line can have to end
    /// once it is known who is on it, and the last one that a no for all calls of the person can.
    own: u64,
    of_line: u64,
    of_all: u64,
}

impl Said {
    /// It is empty if a record cannot be read, or if the stop log may lack something: then the
    /// stop is filed again.
    pub(super) fn read(
        store: &Store,
        session: &Session,
        place: usize,
        person: Option<&str>,
    ) -> Self {
        if store.closed.is_some() {
            return Self::default();
        }
        let read = || {
            let records = store.records(session, None)?;
            let yeses = records.iter().filter(|one| is_yes(one.body.answer)).map(|one| one.seq);
            let own = yeses.max().unwrap_or_default();
            let own = own.max(person.map_or(Ok(0), |person| store.last_yes_of(person))?);
            // It can still be said who is on a line, here or in another call. A yes from after the
            // last no would count for them then.
            let has_name = session.parties.get(place).is_some_and(|line| line.person.is_some());
            Ok::<_, crate::Error>(Self {
                own,
                of_line: if has_name { own } else { own.max(store.last_yes.for_all) },
                of_all: own.max(store.last_yes.nobodys),
                records,
            })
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

    /// The no that says all that this one would.
    pub(super) fn find(
        &self,
        about: &About,
        purpose: &str,
        recipient: Option<&str>,
    ) -> Option<&Filed> {
        let last_yes = if about.session().is_some() { self.of_line } else { self.of_all };
        self.records.iter().find(|one| {
            one.seq > last_yes
                && !is_yes(one.body.answer)
                && one.about == *about
                && one.body.purpose == purpose
                && (one.body.recipient.is_none() || one.body.recipient.as_deref() == recipient)
                && (about.session().is_some() || one.since == Some(0))
        })
    }
}
