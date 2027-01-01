// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What is written: the signed record, and the acts of the stop log. Every time is
//! in milliseconds since 1970, UTC.

use std::collections::BTreeMap;

use consent::{
    Answer, AnswerId, Attestation, Channel, Contact, ConversationId, Detail, Evidence, PartyKind,
    PersonId, Prompt, Purpose, Recipient, Record, Scope, Subject, Time,
};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};

use crate::Error;
use crate::place::Place;
use crate::store::FORMAT;

/// Of a time at which something begins: in whole seconds it is never too early.
pub(crate) const fn secs_up(ms: u64) -> u64 {
    ms.div_ceil(1000)
}

/// What the library counts in. It only compares times and takes their difference, so
/// for the question *when* it can have milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unit {
    Seconds,
    Milliseconds,
}

impl Unit {
    /// When something begins.
    pub(crate) fn from(self, ms: u64) -> Time {
        Time::from_unix(if self == Self::Seconds { secs_up(ms) } else { ms })
    }

    /// When something ends.
    fn until(self, ms: u64) -> Time {
        Time::from_unix(if self == Self::Seconds { ms / 1000 } else { ms })
    }
}

pub(crate) const DAY_MS: u64 = 24 * 60 * 60 * 1000;
/// How long after a message its NO still says "that was not me".
pub(crate) const NO_MS: u64 = DAY_MS;

macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($word:ident => $value:expr),+ $(,)? } of $type:ty) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub(crate) enum $name { $($word),+ }

        impl From<$name> for $type {
            fn from(word: $name) -> Self {
                match word { $($name::$word => $value),+ }
            }
        }
    };
}

words!(DetailWord { Summary => Detail::Summary, Full => Detail::Full } of Detail);
words!(KindWord {
    Human => PartyKind::Human,
    Machine => PartyKind::Machine,
    Unknown => PartyKind::Unknown,
} of PartyKind);
words!(ChannelWord {
    App => Channel::App,
    TextMessage => Channel::TextMessage,
    NewCall => Channel::NewCall,
} of Channel);

/// What the signer of a number says of it, as it is in a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum AttestationWord {
    A,
    B,
    C,
}

impl AttestationWord {
    pub(crate) const fn of(attestation: Attestation) -> Self {
        match attestation {
            Attestation::Full => Self::A,
            Attestation::Partial => Self::B,
            _ => Self::C,
        }
    }
}

impl From<AttestationWord> for Attestation {
    fn from(word: AttestationWord) -> Self {
        match word {
            AttestationWord::A => Self::Full,
            AttestationWord::B => Self::Partial,
            AttestationWord::C => Self::Gateway,
        }
    }
}

/// Why the data of a conversation has to stay. Whoever asks for its deletion gets this word, so
/// it is never a text that somebody wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum HoldWord {
    LegalHold,
    Dispute,
    Billing,
    /// A release found two stories about this call.
    TwoStories,
    /// The call was deleted, and a release gave up acts: one of them can have been a hold of it.
    CanBeLost,
}

/// What a member of staff found about a dispute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Found {
    /// It was that person after all.
    SamePerson,
    /// It was somebody else.
    OtherPerson,
}

/// The longest time for any yes, in days.
pub(crate) const MAX_DAYS: u64 = 365;

/// What the file of a person said about a contact when it was used. The exact times would
/// say when the contact was filed, so a record has only what the level asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredTimes")]
pub(crate) struct Times {
    /// How long the contact had been on file when the call began.
    unchanged: Unchanged,
    /// How long ago it was confirmed to be the person's.
    confirmed: Confirmed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Unchanged {
    #[serde(rename = "at-least-7-days")]
    Long,
    #[serde(rename = "less-than-7-days")]
    Short,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Confirmed {
    #[serde(rename = "within-a-year")]
    Lately,
    #[serde(rename = "more-than-a-year-ago")]
    LongAgo,
}

/// As they are written now, and as 0.2 wrote them.
#[derive(Deserialize)]
#[serde(untagged)]
enum StoredTimes {
    Words { unchanged: Unchanged, confirmed: Confirmed },
    Exact { unchanged_s: u64, confirmed_ago_s: u64 },
}

impl From<StoredTimes> for Times {
    fn from(stored: StoredTimes) -> Self {
        match stored {
            StoredTimes::Words { unchanged, confirmed } => Self { unchanged, confirmed },
            StoredTimes::Exact { unchanged_s, confirmed_ago_s } => {
                Self::new(unchanged_s, confirmed_ago_s)
            }
        }
    }
}

const UNCHANGED_S: u64 = 7 * DAY_MS / 1000;
const CONFIRMED_S: u64 = 365 * DAY_MS / 1000;

impl Times {
    pub(crate) const fn new(unchanged_s: u64, confirmed_ago_s: u64) -> Self {
        Self {
            unchanged: if unchanged_s >= UNCHANGED_S { Unchanged::Long } else { Unchanged::Short },
            confirmed: if confirmed_ago_s <= CONFIRMED_S {
                Confirmed::Lately
            } else {
                Confirmed::LongAgo
            },
        }
    }

    /// As the library judges it.
    const fn contact(self) -> Contact {
        Contact::Personal {
            unchanged_s: match self.unchanged {
                Unchanged::Long => UNCHANGED_S,
                Unchanged::Short => 0,
            },
            confirmed_ago_s: match self.confirmed {
                Confirmed::Lately => CONFIRMED_S,
                Confirmed::LongAgo => u64::MAX,
            },
        }
    }
}

/// Evidence as it is stored. Each kind has been checked by the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub(crate) enum Proof {
    StaffLogin,
    /// A telephone company signed the calling number, every check passed, and the number
    /// is the person's alone.
    SignedNumber {
        attestation: AttestationWord,
        #[serde(flatten)]
        times: Times,
        /// A code over the token: if it comes in a second call, it counts in neither.
        token: String,
        /// It comes from an emulation. It counts only for a server that runs with one.
        test: bool,
    },
    /// The code of the call and the word of the message came back from a contact
    /// that is the person's alone.
    Confirmation {
        channel: ChannelWord,
        #[serde(flatten)]
        times: Times,
        same_number: bool,
    },
}

impl From<&Proof> for Evidence {
    fn from(proof: &Proof) -> Self {
        match *proof {
            Proof::StaffLogin => Self::StaffLogin,
            Proof::SignedNumber { attestation, times, .. } => Self::SignedNumber {
                attestation: attestation.into(),
                checks_passed: true,
                contact: times.contact(),
            },
            Proof::Confirmation { channel, times, same_number } => Self::Confirmation {
                channel: channel.into(),
                contact: times.contact(),
                code_from_call: true,
                reached_contact: true,
                same_number,
            },
        }
    }
}

pub(crate) fn evidence(proofs: &[Proof]) -> Vec<Evidence> {
    proofs.iter().map(Evidence::from).collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PromptWord {
    pub(crate) id: String,
    pub(crate) version: u32,
    pub(crate) language: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AnswerWord {
    Given,
    Refused,
    Withdrawn,
}

/// Whom a record is about. It is in the working tables, and in the signed record
/// only behind a salt that an erasure removes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "about", rename_all = "lowercase")]
pub(crate) enum About {
    Participant {
        session: String,
        party: usize,
    },
    /// Without a session: all conversations that began at `since` or later.
    Person {
        person: String,
        session: Option<String>,
    },
}

impl About {
    pub(crate) fn session(&self) -> Option<&str> {
        match self {
            Self::Participant { session, .. } => Some(session),
            Self::Person { session, .. } => session.as_deref(),
        }
    }

    pub(crate) const fn party(&self) -> Option<usize> {
        match self {
            Self::Participant { party, .. } => Some(*party),
            Self::Person { .. } => None,
        }
    }

    pub(crate) fn person(&self) -> Option<&str> {
        match self {
            Self::Participant { .. } => None,
            Self::Person { person, .. } => Some(person),
        }
    }
}

/// A record as it is signed: a consent, a refusal or a withdrawal. It names no
/// person, no number and no call: `subject` is a code over them with a salt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Body {
    pub(crate) handle: String,
    pub(crate) time: u64,
    /// `participant` or `person`.
    pub(crate) about: String,
    pub(crate) subject: String,
    /// Only in records of 0.2: for a person all conversations that began at this time or
    /// later. It is the start of a call, so now only the working tables have it.
    #[serde(default, skip_serializing)]
    pub(crate) since: Option<u64>,
    pub(crate) purpose: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) recipient: Option<String>,
    pub(crate) answer: AnswerWord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) detail: Option<DetailWord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) until: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) prompt: Option<PromptWord>,
    /// On which way the answer came, such as `key-press`.
    pub(crate) by: String,
    pub(crate) evidence: Vec<Proof>,
    /// What the evidence was worth when it was filed. A decision works it out again.
    pub(crate) level: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) replaces: Option<String>,
    /// A random word that all records of one answer have. Those of 0.2 have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) answer_id: Option<String>,
    /// For a no that was filed a second time, for a line whose name went: the number of the first
    /// one in this journal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stands_at: Option<u64>,
    /// For a no of a line: it was said for all calls of the person whom the line was taken for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) all: bool,
    /// It was filed while the server ran with an emulation of signed numbers. Such a yes
    /// is none for a server that does not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) test: bool,
}

impl Body {
    /// The answer that this is from. A no of 0.2 names none and then is one of its own, so that a
    /// later yes can end it. Of a yes nobody can tell: it could be older than it looks.
    pub(crate) fn answer(&self) -> Option<&str> {
        let own = (self.answer != AnswerWord::Given).then_some(self.handle.as_str());
        self.answer_id.as_deref().or(own)
    }

    /// A no, or a yes that was taken back.
    pub(crate) fn no(what: Refused, answer: AnswerWord, time: u64, by: String) -> Self {
        let Refused { handle, purpose, recipient } = what;
        Self {
            handle,
            time,
            about: String::new(),
            subject: String::new(),
            since: None,
            purpose,
            recipient,
            answer,
            detail: None,
            until: None,
            prompt: None,
            by,
            evidence: Vec::new(),
            level: 0,
            replaces: None,
            answer_id: None,
            stands_at: None,
            all: false,
            test: false,
        }
    }

    /// The record as the library judges it. `since` is from when on it counts for all
    /// conversations of a person, and `replaces` the number of the record that this one
    /// names.
    pub(crate) fn record(
        &self,
        number: u64,
        about: &About,
        since: Option<u64>,
        replaces: Option<u64>,
        disputed: bool,
        unit: Unit,
    ) -> Result<Record, Error> {
        let damaged = || Error::new(format!("record {} is damaged", self.handle));
        let subject = match about {
            About::Participant { session, party } => {
                Subject::Participant { conversation: ConversationId::new(session), party: *party }
            }
            About::Person { person, session } => Subject::Person {
                person: PersonId::new(person),
                scope: match (session, since) {
                    (Some(session), _) => Scope::One(ConversationId::new(session)),
                    (None, Some(since)) => Scope::Since(unit.from(since)),
                    (None, None) => return Err(damaged()),
                },
            },
        };
        let answer = match self.answer {
            AnswerWord::Given => Answer::Given {
                detail: self.detail.ok_or_else(damaged)?.into(),
                from: unit.from(self.time),
                until: unit.until(self.until.ok_or_else(damaged)?),
            },
            AnswerWord::Refused => Answer::Refused,
            AnswerWord::Withdrawn => Answer::Withdrawn,
        };
        let purpose: Purpose = self.purpose.parse().map_err(|_| damaged())?;
        let mut record = Record::new(number, subject, purpose, answer);
        record.replaces = replaces;
        record.given_in = self.answer().map(AnswerId::new);
        record.recipient = self.recipient.as_deref().map(Recipient::new);
        record.prompt =
            self.prompt.as_ref().map(|p| Prompt::new(p.id.clone(), p.version, p.language.clone()));
        record.evidence = evidence(&self.evidence);
        record.disputed = disputed;
        Ok(record)
    }
}

/// When somebody said a yes or a no. A yes ends a no only if it was said after the last time of
/// that. For what was recorded, a no counts from its first time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Heard {
    /// In an answer of a call: when its switchboard saw it, and a code of that call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) here: Option<(u64, String)>,
    /// In any other way: by the clock of this server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) apart: Option<u64>,
    /// The first time by the clock of this server, if it was said more than once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) first: Option<u64>,
    /// The clock waited for somebody to confirm it, or was earlier than the last entry. So the time
    /// says nothing, and no yes ends this no until somebody has confirmed the clock.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) unsure: bool,
}

impl Heard {
    /// A clock that reports something can differ from ours by so much, and two of them by twice that.
    const APART_MS: u64 = 10_000;

    /// By the clock of this server.
    pub(crate) fn at(now: u64) -> Self {
        Self { apart: Some(now), ..Self::default() }
    }

    /// The first time that is sure, by the clock of this server.
    pub(crate) fn earliest(&self) -> Option<u64> {
        self.first.or(self.apart.filter(|_| !self.unsure))
    }

    /// The last time by the clock of this server before which no yes from elsewhere ends it: it can
    /// be written down without the code of a call.
    fn latest(&self) -> Option<u64> {
        self.apart.max(self.here.as_ref().map(|(at, _)| at.saturating_add(Self::APART_MS)))
    }

    /// Whether the time says nothing. No clock that was right is so far ahead of `now`.
    pub(crate) fn is_wrong(&self, now: u64) -> bool {
        self.is_later_than(now.saturating_add(2 * Self::APART_MS))
    }

    fn is_later_than(&self, now: u64) -> bool {
        self.unsure || self.apart.max(self.here.as_ref().map(|(at, _)| *at)) > Some(now)
    }

    /// It was said at these times too. The last one only gets later, and the first one earlier.
    fn add(&mut self, other: &Self) {
        let first = [self.earliest(), other.earliest()].into_iter().flatten().min();
        self.unsure |= other.unsure;
        let mut apart = [self.apart, other.apart];
        match (&mut self.here, &other.here) {
            (Some((at, call)), Some((later, other))) if call == other => *at = (*at).max(*later),
            (Some(here), Some(other)) => {
                // Of another call, so its clock can be another one too.
                let last = here.clone().max(other.clone());
                let before = here.0.min(other.0).saturating_add(Self::APART_MS);
                apart = [apart[0].max(apart[1]), Some(before)];
                *here = last;
            }
            (here @ None, Some(other)) => *here = Some(other.clone()),
            (_, None) => {}
        }
        self.apart = apart[0].max(apart[1]);
        // Only if it says more than the last one, so that the same time once more changes nothing.
        self.first = first.filter(|first| self.unsure || self.apart > Some(*first));
    }

    /// Whether this no holds against each yes against which the other one does, whichever call that is
    /// said in. A no holds for a shorter time in its own call than in another one.
    pub(crate) fn holds_all_of(&self, other: &Self) -> bool {
        // Their own calls, any other one, and a yes without a call.
        let calls = [self.call(), other.call(), None, Some("")];
        (self.unsure || !other.unsure)
            && calls.iter().all(|call| self.holds_until(*call) >= other.holds_until(*call))
    }

    fn call(&self) -> Option<&str> {
        self.here.as_ref().map(|(_, call)| call.as_str())
    }

    /// The last time at which a yes of this call does not end it, if each time is sure. None is any call
    /// of which it knows nothing.
    fn holds_until(&self, call: Option<&str>) -> Option<u64> {
        let here = self.here.as_ref().map(|(no, other)| {
            no.saturating_add(Self::apart_from(call.is_some_and(|call| call == other), call))
        });
        here.max(self.apart.map(|no| no.saturating_add(Self::APART_MS)))
    }

    /// How much later a yes of this call has to be than what was said in an answer.
    fn apart_from(is_same: bool, call: Option<&str>) -> u64 {
        match call {
            _ if is_same => 0,
            Some("") => Self::APART_MS,
            _ => 2 * Self::APART_MS,
        }
    }

    /// The same, if all of it was said before this time of a clock that was right then.
    fn before(&self, right: u64) -> Self {
        let is_right = |at: u64| !self.unsure && at <= right;
        let here = self.here.clone().filter(|(at, _)| is_right(*at));
        let is_moved = self.unsure || here.is_some() != self.here.is_some();
        let apart = if is_moved { Some(right) } else { self.apart.map(|at| at.min(right)) };
        let first = self.earliest().map_or(right, |first| first.min(right));
        Self { here, apart, first: Some(first), unsure: false }
    }

    /// Whether a yes that was said `at` this time in this `call` was said later. Without a call it is
    /// a time of our own clock.
    pub(crate) fn is_before(&self, at: u64, call: &str) -> bool {
        let is_before = |no: u64, apart: u64| !self.unsure && at > no.saturating_add(apart);
        self.apart.is_none_or(|no| is_before(no, Self::APART_MS))
            && self.here.as_ref().is_none_or(|(no, other)| {
                is_before(*no, Self::apart_from(other == call, Some(call)))
            })
    }

    /// Whether this no was surely said later than a yes, in the same way. A time by the clock of this
    /// server can be one of a call to which ten seconds were added.
    pub(crate) fn is_after(&self, at: u64, call: &str) -> bool {
        let is_later = |no: u64, apart: u64| !self.unsure && no > at.saturating_add(apart);
        self.apart.is_some_and(|no| is_later(no, 2 * Self::APART_MS))
            || self.here.as_ref().is_some_and(|(no, other)| {
                is_later(*no, if other == call { 0 } else { 2 * Self::APART_MS })
            })
    }
}

/// All times at which somebody said a no, for each clock by which they were heard: a new one
/// begins with each start of a server, and when somebody confirms the time. So only one database
/// hears by it, and of two copies of that the one with more times has all that the other one has.
/// The order in which copies are put together does not matter.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct Hearings(BTreeMap<String, Hearing>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Hearing {
    #[serde(flatten)]
    heard: Heard,
    /// How many times it was said by then.
    #[serde(default = "once", skip_serializing_if = "is_once")]
    times: u64,
    /// A clock that was right had this time after all of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<u64>,
}

const fn once() -> u64 {
    1
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde asks with a reference")]
const fn is_once(times: &u64) -> bool {
    *times == 1
}

impl Hearing {
    fn told(&self) -> Heard {
        self.before.map_or_else(|| self.heard.clone(), |right| self.heard.before(right))
    }
}

impl Hearings {
    pub(crate) fn one(clock: &str, heard: Heard) -> Self {
        Self(BTreeMap::from([(clock.to_owned(), Hearing { heard, times: 1, before: None })]))
    }

    /// One of 0.3, which does not say by which clock.
    pub(crate) fn old(time: u64) -> Self {
        Self::one("", Heard::at(time))
    }

    /// It is said again now. `now` has one clock, by which nobody but this server hears.
    pub(crate) fn hear(&mut self, now: &Self) {
        for (clock, one) in &now.0 {
            let Some(known) = self.0.get_mut(clock) else {
                self.0.insert(clock.clone(), one.clone());
                continue;
            };
            let mut heard = known.heard.clone();
            heard.add(&one.heard);
            // The same request once more says nothing new.
            if heard != known.heard {
                (known.heard, known.times) = (heard, known.times + 1);
            }
        }
    }

    /// Puts in what another copy knows.
    pub(crate) fn add(&mut self, other: &Self) {
        for (clock, one) in &other.0 {
            let known = self.0.entry(clock.clone()).or_insert_with(|| one.clone());
            // The form of the stop log lacks the call, so of two that are as late the other counts.
            let rank = |one: &Hearing| (one.times, one.heard.here.is_some());
            let before = [known.before, one.before].into_iter().flatten().min();
            if rank(one) > rank(known) {
                *known = one.clone();
            }
            known.before = before;
        }
    }

    /// All that was heard by this clock was said before the time of one that is right.
    pub(crate) fn settle(&mut self, clock: &str, right: u64) {
        if let Some(one) = self.0.get_mut(clock) {
            one.before = Some(one.before.map_or(right, |before| before.min(right)));
        }
    }

    pub(crate) fn told(&self) -> Heard {
        let mut all = self.0.values().map(Hearing::told);
        let first = all.next().unwrap_or_default();
        all.fold(first, |mut told, one| {
            told.add(&one);
            told
        })
    }

    pub(crate) fn clocks(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// The one clock by which it was said, if the time of that said nothing then. All such noes of one
    /// clock hold against the same yeses: first against each, and then they get the same time together.
    pub(crate) fn unsure_clock(&self) -> Option<&str> {
        let (clock, one) = self.0.first_key_value()?;
        (self.0.len() == 1 && one.heard.unsure).then_some(clock)
    }

    /// The clocks by which it was said later than `now`, or at a time that says nothing.
    pub(crate) fn wrong(&self, now: u64) -> impl Iterator<Item = &str> {
        let wrong = self.0.iter().filter(move |(_, one)| one.told().is_later_than(now));
        wrong.map(|(clock, _)| clock.as_str())
    }

    /// The same without the code of a call.
    pub(crate) fn to_log(&self) -> Self {
        let flat = |Hearing { heard, times, before }: &Hearing| {
            let first =
                heard.earliest().filter(|first| heard.unsure || heard.latest() > Some(*first));
            let heard = Heard { here: None, apart: heard.latest(), first, unsure: heard.unsure };
            Hearing { heard, times: *times, before: *before }
        };
        Self(self.0.iter().map(|(clock, one)| (clock.clone(), flat(one))).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Refused {
    pub(crate) handle: String,
    pub(crate) purpose: String,
    pub(crate) recipient: Option<String>,
}

/// A no of a person, as an erasure says it: for all calls, or for one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TheirNo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) session: Option<String>,
    #[serde(flatten)]
    pub(crate) what: Refused,
    /// When it was said. An act from before 0.4 does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) time: Option<u64>,
    /// When it was heard. One from before 0.4 does not say it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) heard: Option<Hearings>,
    /// Where it was said again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) said: Option<Place>,
}

/// The lines of a person in one call, as an erasure says it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TheirCall {
    pub(crate) session: String,
    pub(crate) lines: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) recorder: Option<String>,
}

/// What waits for a person whom a release took off file, or of whom it could not tell what is
/// theirs. They said no to each of these purposes, and to those of the rules.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::struct_excessive_bools, reason = "each of them is a member in the stop log")]
pub(crate) struct Mark {
    /// There is an open dispute.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) dispute: bool,
    /// They objected to call data.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) objection: bool,
    /// They want no more messages. That has no end.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) stopped: bool,
    #[serde(default)]
    pub(crate) purposes: Vec<String>,
    /// When they said no to a purpose. One that is not in it was refused at a time that nobody knows.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) heard: BTreeMap<String, Hearings>,
    /// Each yes for less for all calls that could not be filed, as the act that says so, with the code in
    /// place of the person. It reaches a line that gets the name later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) less: Vec<Act>,
    /// The lines that this name was refused for while they were off file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) lines: Vec<(String, usize)>,
    /// A closed server heard this name for the lines and did not know it. They said no to nothing by
    /// that.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) name_only: bool,
    /// An objection of theirs can be lost since a backup that was put back (SRV-267).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) unsure: bool,
}

impl Mark {
    /// Nothing of them waits, and an objection can be lost.
    pub(crate) fn unsure() -> Self {
        Self { name_only: true, unsure: true, ..Self::default() }
    }
}

/// Why an act ends each yes for more.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum LessWord {
    /// A yes for less was filed, and a copy can lack it.
    #[default]
    Filed,
    /// Somebody said a yes for less that could not be filed.
    Refused,
    /// The line with a yes for less loses its name next.
    NameGoes,
}

/// What a recorder says it did with a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DoneWord {
    /// The recording is gone, as a deletion asked for.
    Removed,
    /// Somebody in it was erased, and the operator did what follows from that.
    Erased,
}

/// The number of a format, if this version knows it.
fn known_format<'de, D: Deserializer<'de>>(from: D) -> Result<u32, D::Error> {
    let version = u32::deserialize(from)?;
    if version > FORMAT.unsigned_abs() {
        return Err(D::Error::custom("this file is one of a later version of consent-server"));
    }
    Ok(version)
}

/// An act that ends a yes, or could. It is in the stop log before anybody hears that
/// it is done, and after a restore it is done again. So each of them does no harm
/// when it is done twice, or when what it is about is not there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "act", rename_all = "kebab-case")]
pub(crate) enum Act {
    /// A refusal or a withdrawal.
    No {
        handle: String,
        time: u64,
        #[serde(flatten)]
        about: About,
        purpose: String,
        recipient: Option<String>,
        answer: AnswerWord,
        prompt: Option<PromptWord>,
        by: String,
        #[serde(default)]
        answer_id: Option<String>,
        /// For one that stays with a line whose name went: where the no is that reached it. One of
        /// 0.3 has a number instead, and nobody knows of which journal. It is later then than all
        /// that a restored copy has.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        place: Option<Place>,
        /// Whether a line said it for all calls of the person whom it was taken for. One of 0.3 does
        /// not say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        all: Option<bool>,
        /// When it was said. One of 0.3 does not say it: at the time of this act.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heard: Option<Hearings>,
        /// The time of its record, if it was said before it was filed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        said: Option<u64>,
    },
    /// Every use of what was filed for a person, or in one call for them.
    Dispute {
        id: String,
        time: u64,
        person: Option<String>,
        session: Option<String>,
        party: usize,
        /// What was asked for in this call, and is refused.
        refused: Vec<Refused>,
        /// Lines that were taken for somebody who was erased since.
        #[serde(default)]
        lines: Vec<(String, usize)>,
        /// When that was refused. One of 0.3 does not say it: at the time of this act.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heard: Option<Hearings>,
        /// The line through which it came, also if it is about all of a person. One of 0.4 does not
        /// say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        through: Option<(String, usize)>,
    },
    /// A member of staff has looked at a dispute. It is no stop, but without it a restore would
    /// open the dispute again, and that would keep what was deleted since.
    DisputeClosed {
        id: String,
        time: u64,
        outcome: Found,
        /// The calls in which it was somebody else.
        calls: Vec<String>,
        /// Whom they were taken for, as a code over the id like that of an erasure: this act stays
        /// when the person is gone. An older one has none.
        #[serde(default)]
        person: Option<String>,
        /// The lines of these calls that had the name, and lose it. One from before 0.4 does not
        /// say it, and then they are all.
        #[serde(default)]
        lines: Option<Vec<(String, usize)>>,
        /// Whose mark says no more that there is an open dispute, as a code like that in `person`. It
        /// was the last open one about all that somebody said. The act that opened it can be gone with
        /// an erasure, so a copy that lacks this end could not tell.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ends_mark: Option<String>,
    },
    /// Somebody does not want that the operator keeps call data for its own interest: of this
    /// call, or of all calls of a person.
    Objection {
        id: String,
        time: u64,
        #[serde(flatten)]
        about: About,
    },
    /// Whoever keeps the recordings of this conversation has to delete them, and its data here
    /// goes too, unless something keeps it.
    Delete {
        session: String,
        /// The numbers of the acts about it, which are blank now.
        #[serde(default)]
        blanks: Vec<u64>,
        /// Nothing kept the data, and it is gone. In an older act only the numbers show that, if
        /// there are any.
        #[serde(default)]
        gone: bool,
        /// Who recorded it, if the report named a program. One of 0.4 does not say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recorder: Option<String>,
    },
    /// A recorder has done what the entry of the journal at this place asked for. It is filed only
    /// while that is the last word on this conversation.
    RecordingRemoved {
        session: String,
        time: u64,
        what: DoneWord,
        place: Place,
    },
    /// Nothing about this conversation is removed, for this reason.
    Hold {
        session: String,
        reason: HoldWord,
        /// Since when. An act of 0.3 does not say it.
        #[serde(default)]
        since: Option<u64>,
    },
    HoldEnded {
        session: String,
        /// Only for one that can be lost: another hold can be beside it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<HoldWord>,
    },
    /// These acts are older than any yes that a copy of the database from before them can have,
    /// and are blank now.
    Aged {
        blanks: Vec<u64>,
    },
    /// `person` is a code over the id: this act stays when the person is gone.
    Erase {
        person: String,
        keep: bool,
        /// The numbers of the acts that named the person, and are blank now. A blank one
        /// that no erasure lists was removed by somebody else.
        blanks: Vec<u64>,
        /// The lines that were taken for the person, in calls that the database of then did not
        /// have. A newer copy can have them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        lines: Vec<(String, usize)>,
        /// What the person said no to in all calls, or in one of those.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        noes: Vec<TheirNo>,
        /// The calls that the database of then had, for whoever recorded them. An older copy can lack
        /// them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        calls: Vec<TheirCall>,
        /// The person objected to that call data is kept.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        objects: bool,
        /// Each yes for less of theirs, as the act that says so, with the code in place of the person: of
        /// all calls, or of one that is elsewhere.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        less: Vec<Act>,
        /// An objection of theirs can be lost since a backup that was put back (SRV-418). An older copy
        /// can have nothing else that says so.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unsure: bool,
    },
    ContactAdded {
        id: String,
        person: String,
        kind: ContactKind,
        search: String,
        time: u64,
    },
    ContactEnded {
        id: String,
        time: u64,
    },
    /// No more messages to this contact.
    ContactStopped {
        id: String,
        /// Whose it is. One from before 0.4 does not say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        person: Option<String>,
    },
    /// Messages to this contact again: START came from its number. Only that ends a STOP.
    ContactStarted {
        id: String,
        person: String,
    },
    /// Nobody can tell who said what in this call, so each answer about it is no for good. If it is
    /// `held` since a time, nothing of it is removed until staff have looked.
    InDoubt {
        session: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        held: Option<u64>,
    },
    /// Staff have looked at such a call. It stays in doubt.
    StoriesEnded {
        session: String,
    },
    /// What a release could not do for somebody who is not on file. It is done each time that a person
    /// with this code is put on file. It names nobody, so no erasure blanks it.
    Mark {
        person: String,
        #[serde(flatten)]
        mark: Mark,
    },
    /// A STOP or a NO to a server that was closed. The stop log alone can have a contact with this
    /// number, so the release does it for each that is there. Then it blanks this act, which has a
    /// code of the number.
    FromNumber {
        search: String,
        time: u64,
        /// It is a NO.
        no: bool,
    },
    NoStaff {
        person: String,
    },
    Joined {
        session: String,
        party: usize,
        kind: KindWord,
        time: u64,
    },
    /// Somebody left. It lets the others go on, but what they agreed to is no more enough for that,
    /// so a restore must not forget it.
    Left {
        session: String,
        party: usize,
        time: u64,
        /// When that was, if it was reported later.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        said: Option<u64>,
    },
    Child {
        session: String,
        party: usize,
    },
    /// The token of a signed number came in a second call.
    Replayed {
        token: String,
    },
    /// Somebody said who is on this line. What that person took back counts for it now.
    TakenFor {
        session: String,
        party: usize,
        person: String,
        /// The line had this name already.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        again: bool,
    },
    /// The last yes was only for this much. In a copy that lacks it, each one for more ends: for all
    /// calls that began since then, if it is about more than one.
    CutDown {
        #[serde(flatten)]
        about: About,
        purpose: String,
        recipient: Option<String>,
        detail: DetailWord,
        until: u64,
        since: u64,
        #[serde(default)]
        why: LessWord,
        /// When that yes was said. One of 0.4 does not say it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        heard: Option<Hearings>,
        /// When the call of a refused one for all calls began, if `since` is later: a line of a call from
        /// then on that gets the name later is reached too.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        began: Option<u64>,
    },
    /// The first act of 0.4. An earlier version cannot read it, so it does not go on with these
    /// files: it would leave out what it does not know.
    Format {
        version: u32,
    },
    /// The same for each later format. 0.4 reads the number in the act above and goes on, so this is
    /// one that it does not know. From here on a version refuses a number that is not its own.
    NewFormat {
        #[serde(deserialize_with = "known_format")]
        version: u32,
    },
    /// The database was a backup, and nobody knows what was taken back after it. So whatever it
    /// allowed before this has ended.
    Restored {
        time: u64,
    },
    /// The clock is right at `time`, and each no that was heard by one of these `clocks` was said
    /// before.
    Settled {
        time: u64,
        clocks: Vec<String>,
    },
}

impl Act {
    /// Whether staff found with this act that somebody else was on this line than the person with this
    /// code, or than whoever had the name.
    pub(crate) fn takes_name_from(&self, code: &str, (session, place): (&str, usize)) -> bool {
        let Self::DisputeClosed { outcome: Found::OtherPerson, calls, person, lines, .. } = self
        else {
            return false;
        };
        person.as_deref().is_none_or(|person| person == code)
            && lines.as_ref().map_or_else(
                || calls.iter().any(|call| call == session),
                |lines| lines.iter().any(|(call, line)| call == session && *line == place),
            )
    }

    /// The person whom it names, if it does.
    pub(crate) fn person(&self) -> Option<&str> {
        match self {
            Self::No { about, .. }
            | Self::Objection { about, .. }
            | Self::CutDown { about, .. } => about.person(),
            Self::Dispute { person, .. } | Self::ContactStopped { person, .. } => person.as_deref(),
            Self::ContactAdded { person, .. }
            | Self::ContactStarted { person, .. }
            | Self::NoStaff { person }
            | Self::TakenFor { person, .. } => Some(person),
            Self::Delete { .. }
            | Self::Hold { .. }
            | Self::HoldEnded { .. }
            | Self::DisputeClosed { .. }
            | Self::Aged { .. }
            | Self::Erase { .. }
            | Self::ContactEnded { .. }
            | Self::InDoubt { .. }
            | Self::StoriesEnded { .. }
            | Self::Mark { .. }
            | Self::FromNumber { .. }
            | Self::RecordingRemoved { .. }
            | Self::Joined { .. }
            | Self::Left { .. }
            | Self::Child { .. }
            | Self::Format { .. }
            | Self::NewFormat { .. }
            | Self::Restored { .. }
            | Self::Settled { .. }
            | Self::Replayed { .. } => None,
        }
    }

    /// The conversation that it is about, if it is one.
    pub(crate) fn session(&self) -> Option<&str> {
        match self {
            Self::No { about, .. }
            | Self::Objection { about, .. }
            | Self::CutDown { about, .. } => about.session(),
            Self::Dispute { session, .. } => session.as_deref(),
            Self::Delete { session, .. }
            | Self::Hold { session, .. }
            | Self::HoldEnded { session, .. }
            | Self::InDoubt { session, .. }
            | Self::StoriesEnded { session }
            | Self::RecordingRemoved { session, .. }
            | Self::Joined { session, .. }
            | Self::Left { session, .. }
            | Self::Child { session, .. }
            | Self::TakenFor { session, .. } => Some(session),
            Self::Erase { .. }
            | Self::DisputeClosed { .. }
            | Self::Aged { .. }
            | Self::ContactAdded { .. }
            | Self::ContactEnded { .. }
            | Self::ContactStopped { .. }
            | Self::ContactStarted { .. }
            | Self::Mark { .. }
            | Self::FromNumber { .. }
            | Self::NoStaff { .. }
            | Self::Format { .. }
            | Self::NewFormat { .. }
            | Self::Restored { .. }
            | Self::Settled { .. }
            | Self::Replayed { .. } => None,
        }
    }

    /// Whether it removes something, or changes what a no needs to find its line. A server that is
    /// closed does none of these.
    pub(crate) const fn removes(&self) -> bool {
        match self {
            Self::Delete { gone, .. } => *gone,
            Self::Erase { .. }
            | Self::Aged { .. }
            | Self::ContactAdded { .. }
            | Self::ContactEnded { .. }
            | Self::NoStaff { .. } => true,
            _ => false,
        }
    }

    /// Whether the deletion of this conversation takes the act out of the stop log. Four kinds
    /// stay, because a copy of the database can need them: a hold that can be lost, the end of a hold,
    /// what a recorder did, and a dispute of a person, which also reaches what was agreed to for other calls.
    pub(crate) fn goes_with(&self, session: &str) -> bool {
        let stays = matches!(
            self,
            Self::HoldEnded { .. }
                | Self::Hold { reason: HoldWord::CanBeLost, .. }
                | Self::StoriesEnded { .. }
                | Self::RecordingRemoved { .. }
                | Self::Dispute { person: Some(_), .. }
        );
        !stays && self.session() == Some(session)
    }

    /// When it was done, if it says so. That of a contact is not one of these: it is the time of a
    /// clock that nobody has confirmed.
    pub(crate) const fn time(&self) -> Option<u64> {
        match self {
            Self::No { time, .. }
            | Self::Dispute { time, .. }
            | Self::DisputeClosed { time, .. }
            | Self::Objection { time, .. }
            | Self::Joined { time, .. }
            | Self::Left { time, .. }
            | Self::FromNumber { time, .. }
            | Self::RecordingRemoved { time, .. }
            | Self::Restored { time } => Some(*time),
            _ => None,
        }
    }

    /// Whether it only concerns answers that end, or one call, and so can go when they have. What
    /// is known of a contact counts for a yes of tomorrow too, and an objection to all calls of a
    /// person for the next one. In a very old copy a hold or a dispute can still be open, so what
    /// ended it stays.
    pub(crate) const fn ages(&self) -> bool {
        matches!(
            self,
            Self::No { .. }
                | Self::Dispute { .. }
                | Self::Delete { .. }
                | Self::Hold { .. }
                | Self::Joined { .. }
                | Self::Left { .. }
                | Self::Child { .. }
                | Self::TakenFor { .. }
                | Self::CutDown { .. }
                | Self::FromNumber { .. }
                | Self::Objection { about: About::Participant { .. }, .. }
        )
    }

    /// Whether other numbers are waiting for whoever has them next after it.
    pub(crate) fn changes_kept_numbers(&self) -> bool {
        matches!(self, Self::FromNumber { .. }) || !self.blanks().is_empty()
    }

    /// The acts that it says are blank.
    pub(crate) fn blanks(&self) -> &[u64] {
        match self {
            Self::Delete { blanks, .. } | Self::Erase { blanks, .. } | Self::Aged { blanks } => {
                blanks
            }
            _ => &[],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ContactKind {
    App,
    PersonalMobile,
    Landline,
    Household,
    Business,
}

impl ContactKind {
    /// How to write to it, if it is one person's alone.
    pub(crate) const fn channel(self) -> Option<ChannelWord> {
        match self {
            Self::App => Some(ChannelWord::App),
            Self::PersonalMobile => Some(ChannelWord::TextMessage),
            Self::Landline | Self::Household | Self::Business => None,
        }
    }
}

/// A word of an enumeration as it is in a column of the database.
pub(crate) fn word<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(text)) => text,
        _ => unreachable!("it is a word"),
    }
}

/// The other way round.
pub(crate) fn from_word<T: for<'a> Deserialize<'a>>(text: &str) -> Result<T, Error> {
    serde_json::from_value(serde_json::Value::String(text.to_owned()))
        .map_err(|_| Error::new(format!("the database has the word {text:?}, which is not known")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// These lines are in stop logs, and each later version has to read them and write them again.
    #[test]
    fn the_acts_of_format_5_keep_their_form() {
        for line in include_str!("../tests/acts-of-format-5.jsonl").lines() {
            let act: Act = serde_json::from_str(line).expect(line);
            let again = serde_json::to_value(&act).expect("an act");
            assert_eq!(again, serde_json::from_str::<serde_json::Value>(line).expect(line));
        }
    }

    /// A no that a sure clock heard too, or a second one, does not get its time with the others.
    #[test]
    fn only_a_no_of_one_unsure_clock_has_such_a_clock() {
        let unsure = Hearings::one("a", Heard { unsure: true, ..Heard::at(1) });
        assert_eq!(unsure.unsure_clock(), Some("a"));
        assert_eq!(Hearings::one("a", Heard::at(1)).unsure_clock(), None);
        let mut both = unsure.clone();
        both.add(&Hearings::one("b", Heard { unsure: true, ..Heard::at(2) }));
        assert_eq!(both.unsure_clock(), None);
    }

    /// Somebody says a no again and again, by clocks of which some are ahead or say nothing, and each
    /// of those is confirmed later. Copies are made in between, of which some have the form of the
    /// stop log. In whatever order they are put together, that comes to the times that the server
    /// itself has, to the millisecond. A yes from before the last no never ends it, one from after all
    /// of it does, and for the past the first no counts.
    #[test]
    fn the_first_and_the_last_time_of_a_no_do_not_depend_on_the_order() {
        // The numbers of a small generator, the same in each run.
        let mut state = 7_u64;
        let mut random = move |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        };
        for story in 0..3000 {
            let (mut live, mut copies, mut right) = (Hearings::default(), Vec::new(), Vec::new());
            let (mut said, mut now) = (Vec::new(), DAY_MS);
            for clock in 0..=random(4) {
                // The name of a clock says nothing about which was first.
                let name = format!("clock-{}", (clock + story) % 5);
                let (ahead, unsure) = (random(3) * DAY_MS, random(4) == 0);
                for _ in 0..=random(3) {
                    now += 1 + random(30_000);
                    said.push(now);
                    let time = now + ahead;
                    let here = (random(3) > 0).then(|| (time, format!("call-{}", random(2))));
                    let apart = here.is_none().then_some(time);
                    live.hear(&Hearings::one(&name, Heard { here, apart, first: None, unsure }));
                    let copy = live.clone();
                    copies.push(if random(2) == 0 { copy.to_log() } else { copy });
                    let is_open = live.told().is_before(u64::MAX, "call-0");
                    assert_eq!(is_open, !unsure, "{story}: {live:?}");
                }
                now += 1 + random(30_000);
                if ahead > 0 || unsure || random(2) == 0 {
                    live.settle(&name, now);
                    copies.push(live.clone());
                    // Another copy can have learned it later.
                    right.extend([(name.clone(), now), (name, now + random(30_000))]);
                }
            }
            let (first, last) = (said[0], said[said.len() - 1]);
            let told = live.told();
            for yes in said {
                assert!(!told.is_before(yes - 1, "call-0"), "{story}: {live:?}");
            }
            assert!(told.is_before(now + 20_001, "call-0"), "{story}: {live:?}");
            // The clocks of two calls can be apart.
            let latest = last.max(now) + Heard::APART_MS;
            assert!(told.earliest().is_none_or(|at| (first..=latest).contains(&at)));
            // One that has only the time of a call counts from when it was filed.
            let each: Vec<_> = live.0.values().map(Hearing::told).collect();
            if each.iter().all(|one| one.apart.is_some()) {
                let first = each.iter().filter_map(Heard::earliest).min();
                assert!(told.earliest() <= first, "{story}: {live:?}");
            }
            copies.push(live.clone());
            for _ in 0..4 {
                for at in (1..copies.len()).rev() {
                    copies.swap(at, usize::try_from(random(at as u64 + 1)).expect("a place"));
                }
                // A database has the times of the clocks in a table of its own, or only the copies do.
                let (mut all, known) = (Hearings::default(), random(copies.len() as u64 + 1));
                for (at, copy) in (0..).zip(&copies) {
                    all.add(copy);
                    if at >= known {
                        for (clock, time) in &right {
                            all.settle(clock, *time);
                        }
                    }
                }
                assert_eq!(all, live, "{story}: {copies:?}");
            }
        }
    }

    /// One no stands for another one exactly if each yes that is later than it is later than the other one
    /// too: a yes of the same call, of another one, or by a code, which has no call. Each no can be by a
    /// code too.
    #[test]
    fn a_no_holds_all_of_another_one_if_no_yes_is_later_than_it_alone() {
        const TIMES: [u64; 5] = [0, 5_000, 10_000, 15_000, 20_000];
        let here = |call: &'static str| TIMES.map(|at| Some((at, call.to_owned())));
        let all_here: Vec<_> =
            [None].into_iter().chain(["", "x", "y"].into_iter().flat_map(here)).collect();
        let all_apart: Vec<_> = [None].into_iter().chain(TIMES.map(Some)).collect();
        let noes: Vec<_> = all_here
            .iter()
            .flat_map(|here| all_apart.iter().map(move |apart| (here.clone(), *apart)))
            .filter(|(here, apart)| here.is_some() || apart.is_some())
            .map(|(here, apart)| Heard { here, apart, ..Heard::default() })
            .collect();
        // One moment before and after each time at which one of them can end.
        let yeses: Vec<_> = (0..=8)
            .flat_map(|step| [step * 5_000, step * 5_000 + 1])
            .flat_map(|at| ["", "x", "y", "z"].map(|call| (at, call)))
            .collect();
        for one in &noes {
            for other in &noes {
                let is_enough = yeses
                    .iter()
                    .all(|(at, call)| !one.is_before(*at, call) || other.is_before(*at, call));
                assert_eq!(one.holds_all_of(other), is_enough, "{one:?} {other:?}");
            }
        }
    }

    #[test]
    fn exact_times_of_0_2_are_read_and_not_written_again() {
        let day = DAY_MS / 1000;
        for (unchanged_s, confirmed_ago_s, level) in [
            (7 * day, 365 * day, 2),
            (400 * day, 0, 2),
            (7 * day - 1, 0, 0),
            (7 * day, 365 * day + 1, 0),
        ] {
            let old = serde_json::json!({
                "kind": "confirmation", "channel": "text-message", "unchanged_s": unchanged_s,
                "confirmed_ago_s": confirmed_ago_s, "same_number": false,
            });
            let proof: Proof = serde_json::from_value(old).expect("a proof");
            assert_eq!(Evidence::from(&proof).level().number(), level);
            let new = serde_json::to_value(&proof).expect("a text");
            assert!(new.get("unchanged_s").is_none() && new.get("confirmed_ago_s").is_none());
            assert_eq!(serde_json::from_value::<Proof>(new).expect("a proof"), proof);
        }
    }
}
