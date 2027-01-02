// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What a yes for less ends when it cannot be filed: somebody said "only a summary", and the yes to
//! all of it is over, whatever was wrong with the report.

use super::noes::NewYes;
use super::party;
use crate::crypto::{base64url, random_name};
use crate::error::Refusal;
use crate::model::{
    About, Act, AnswerWord, DAY_MS, DetailWord, Hearings, KindWord, LessWord, MAX_DAYS, PromptWord,
};
use crate::store::{Session, Store};

/// What a no says that stands for such a yes.
const REFUSED_YES: &str = "refused-yes";

/// A yes that is not filed and says for how much or for how long it is.
#[derive(Clone, Copy)]
pub(super) struct RefusedYes<'a> {
    pub(super) session: &'a Session,
    pub(super) line: usize,
    /// The code of this call, as a hearing has it.
    pub(super) code: &'a str,
    pub(super) purpose: &'a str,
    /// What is made from that purpose.
    pub(super) made: &'a [String],
    pub(super) recipient: Option<&'a str>,
    pub(super) detail: Option<DetailWord>,
    pub(super) days: Option<u64>,
    /// It is for all calls, and reaches this person in them.
    pub(super) all: bool,
    /// When it was said, as the report has it.
    pub(super) at: Option<u64>,
    /// The same, as far as it can be right.
    pub(super) said_at: u64,
    pub(super) heard: &'a Hearings,
    pub(super) prompt: Option<&'a PromptWord>,
    pub(super) answer_id: &'a str,
}

impl RefusedYes<'_> {
    /// The noes for what it takes away, with the names of those in this call. In a call in which
    /// nobody agreed to more it changes nothing.
    pub(super) fn acts(&self, store: &Store, now: u64) -> Result<(Vec<Act>, Vec<String>), Refusal> {
        let nothing = || Ok((Vec::new(), Vec::new()));
        let person = party(self.session, self.line)?.person.as_deref();
        let filed = store.act_time(now);
        let most = MAX_DAYS * DAY_MS;
        let detail = self.detail.unwrap_or(DetailWord::Full);
        // A plain yes takes nothing away: that it is for fewer days than another one nobody said.
        let until = filed + self.days.map_or(most, |days| days.min(MAX_DAYS) * DAY_MS);
        let is_for_less = detail == DetailWord::Summary || until < filed + most;
        if !is_for_less || self.is_filed(store, detail)? {
            return nothing();
        }
        // The same report again is not said once more.
        let first = self.handle(store, &self.session.id, "line")?;
        if store.has_record(&first)? {
            return Ok((Vec::new(), vec![first]));
        }
        // One that was cut off after its first no goes on.
        let is_begun = store.has_record(&self.handle(store, &self.session.id, "person")?)?;
        if !is_begun && self.is_overtaken(store)? {
            return nothing();
        }
        let less_of = |purpose: &str, about: About, since| Act::CutDown {
            about,
            purpose: purpose.to_owned(),
            recipient: self.recipient.map(ToOwned::to_owned),
            detail,
            until,
            since,
            why: LessWord::Refused,
            heard: Some(self.heard.clone()),
            began: None,
        };
        let less = |about, since| less_of(self.purpose, about, since);
        let is_program = |line| -> Result<bool, Refusal> {
            let kind = party(self.session, line)?.kind;
            Ok(!matches!(kind, KindWord::Human | KindWord::Unknown))
        };
        // Another copy can have a yes for more that this one lacks.
        let can_lack =
            store.closed.is_some() || store.was_restored_since(filed.saturating_sub(most))?;
        // A program can never agree again, so a no on its line stays. If nobody agreed to more, the report
        // can only mean somebody whose name is not known yet, or whose yes another copy has.
        if is_program(self.line)?
            && !self
                .somebody_said_more(store, |one, about| less_of(one, about, self.session.began))?
        {
            let (mut acts, mut handles) = nothing()?;
            for (line, party) in self.session.parties.iter().enumerate() {
                if !is_program(line)? && (party.person.is_none() || can_lack) {
                    let (more, names) = self.on(line).acts(store, now)?;
                    acts.extend(more);
                    handles.extend(names);
                }
            }
            return Ok((acts, handles));
        }
        let mut calls = vec![self.session.id.clone()];
        if let Some(person) = person.filter(|_| self.all) {
            calls.extend(store.calls_since(person, self.session)?);
        }
        let (mut acts, mut handles) = (Vec::new(), Vec::new());
        for call in calls {
            let is_here = call == self.session.id;
            let of_line =
                is_here.then(|| About::Participant { session: call.clone(), party: self.line });
            let of_person = person
                .map(|person| About::Person { person: person.to_owned(), session: Some(call) });
            let began = self.session.began;
            let mut is_needed = false;
            for about in of_person.iter().chain(&of_line) {
                // The no to this one is one to what is made from it.
                for purpose in self.purposes() {
                    is_needed |= store.takes_away(&less_of(purpose, about.clone(), began))?;
                }
            }
            // One that was cut off after its first no goes on.
            if let Some(about) = &of_person {
                let handle = self.handle(store, about.session().unwrap_or_default(), "person")?;
                is_needed |= store.has_record(&handle)?;
            }
            if let (Some(about), None) = (&of_line, person) {
                // Whoever gets the name of this line later can have agreed to more. On the line of a
                // program it can mean each other line, and somebody did there.
                is_needed |=
                    is_program(self.line)? || !store.says_less(&less(about.clone(), began))?;
            }
            // The line comes last, as for each other no.
            for about in of_person.into_iter().chain(of_line) {
                if is_needed {
                    let whose = if about.party().is_some() { "line" } else { "person" };
                    let handle = self.handle(store, about.session().unwrap_or_default(), whose)?;
                    if is_here {
                        handles.push(handle.clone());
                    }
                    if !store.has_record(&handle)? {
                        acts.push(self.no(handle, about, filed));
                    }
                } else if can_lack {
                    acts.extend(self.purposes().map(|one| less_of(one, about.clone(), began)));
                }
            }
        }
        if let Some(person) = person.filter(|_| self.all) {
            acts.extend(self.for_all(person, |one, about| less_of(one, about, filed)));
        }
        // The no of this line says that all of it is filed.
        let (last, mut acts): (Vec<_>, Vec<_>) = acts
            .into_iter()
            .partition(|act| matches!(act, Act::No { handle, .. } if *handle == first));
        acts.extend(last);
        Ok((acts, handles))
    }

    /// The purpose, and each one that is made from it.
    fn purposes(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.purpose).chain(self.made.iter().map(String::as_str))
    }

    /// What it ends for all calls of this person: each yes for more to this purpose, and to what is made
    /// from it. A line that gets the name later can have one, so it is said if nobody has one yet.
    fn for_all(
        &self,
        person: &str,
        less: impl Fn(&str, About) -> Act,
    ) -> impl Iterator<Item = Act> {
        let about = || About::Person { person: person.to_owned(), session: None };
        self.purposes().map(move |purpose| {
            let mut act = less(purpose, about());
            if let Act::CutDown { began, .. } = &mut act {
                *began = Some(self.session.began);
            }
            act
        })
    }

    /// The same, said on another line of this call.
    const fn on(&self, line: usize) -> Self {
        Self { line, all: false, ..*self }
    }

    /// Whether it would take something away on any line of this call on which nothing was said after it.
    fn somebody_said_more(
        &self,
        store: &Store,
        less: impl Fn(&str, About) -> Act,
    ) -> Result<bool, Refusal> {
        for party in 0..self.session.parties.len() {
            let about = About::Participant { session: self.session.id.clone(), party };
            for purpose in self.purposes() {
                if store.takes_away(&less(purpose, about.clone()))?
                    && !self.on(party).is_overtaken(store)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Whom it is about in this call, and in all calls.
    fn abouts(&self) -> Result<Vec<About>, Refusal> {
        let session = &self.session.id;
        let person = party(self.session, self.line)?.person.as_ref();
        let of_person = |session| person.map(|id| About::Person { person: id.clone(), session });
        let of_line = About::Participant { session: session.clone(), party: self.line };
        let of_person = [of_person(Some(session.clone())), of_person(None)];
        Ok(std::iter::once(of_line).chain(of_person.into_iter().flatten()).collect())
    }

    /// Whether they said something else after it. A time from before the call says nothing, and what was
    /// for another call alone says nothing of this one.
    fn is_overtaken(&self, store: &Store) -> Result<bool, Refusal> {
        let Some(at) = self.at.filter(|at| *at >= self.session.began) else { return Ok(false) };
        let mut records = store.records(self.session, Some(&[self.purpose]))?;
        records.retain(|one| one.about.session().is_none_or(|call| call == self.session.id));
        let (line, purpose, recipient) = (self.line, self.purpose, self.recipient);
        Ok(self.abouts()?.iter().any(|about| {
            NewYes { about, line, purpose, recipient, at }.is_too_early(
                &records,
                self.session,
                &[purpose],
                self.code,
            )
        }))
    }

    /// Whether it is on file already, and only the report came again.
    fn is_filed(&self, store: &Store, detail: DetailWord) -> Result<bool, Refusal> {
        let Some(at) = self.at else { return Ok(false) };
        let records = store.records(self.session, Some(&[self.purpose]))?;
        let (line, purpose, recipient) = (self.line, self.purpose, self.recipient);
        Ok(self.abouts()?.iter().any(|about| {
            let new = NewYes { about, line, purpose, recipient, at };
            new.known(&records, self.code, |body| body.detail == Some(detail)).is_some()
        }))
    }

    /// One report has one name for each no. Without its time nobody can tell it from another one.
    fn handle(&self, store: &Store, call: &str, whose: &str) -> Result<String, Refusal> {
        let Some(at) = self.at else { return Ok(random_name("rec_")?) };
        let detail = if self.detail == Some(DetailWord::Summary) { "summary" } else { "full" };
        let (line, at) = (self.line.to_string(), at.to_string());
        let days = self.days.map(|days| days.to_string()).unwrap_or_default();
        let recipient = self.recipient.map(|to| format!("to {to}")).unwrap_or_default();
        let parts =
            [&self.session.id, &line, self.purpose, &recipient, detail, &days, &at, call, whose];
        let code = store.keys.search("refused-yes", &parts);
        Ok(format!("rec_{}", base64url(&code[..16])))
    }

    fn no(&self, handle: String, about: About, filed: u64) -> Act {
        Act::No {
            handle,
            time: filed,
            about,
            purpose: self.purpose.to_owned(),
            recipient: self.recipient.map(ToOwned::to_owned),
            answer: AnswerWord::Withdrawn,
            prompt: self.prompt.cloned(),
            by: REFUSED_YES.to_owned(),
            answer_id: Some(self.answer_id.to_owned()),
            place: None,
            all: Some(false),
            heard: Some(self.heard.clone()),
            said: Some(self.said_at).filter(|at| *at < filed),
        }
    }
}
