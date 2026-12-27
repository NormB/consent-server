// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What is written: the signed record, and the acts of the stop log. Every time is
//! in milliseconds since 1970, UTC.

use consent::{
    Answer, AnswerId, Attestation, Channel, Contact, ConversationId, Detail, Evidence, PartyKind,
    PersonId, Prompt, Purpose, Recipient, Record, Scope, Subject, Time,
};
use serde::{Deserialize, Serialize};

use crate::Error;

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
    /// one, if the line agreed to anything since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stands_at: Option<u64>,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Refused {
    pub(crate) handle: String,
    pub(crate) purpose: String,
    pub(crate) recipient: Option<String>,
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
        #[serde(default)]
        stands_at: Option<u64>,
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
        /// when the person is gone. One from before 0.3.3 has none.
        #[serde(default)]
        person: Option<String>,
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
        /// Nothing kept the data, and it is gone. Before 0.3.2 only the numbers showed that, if
        /// there were any.
        #[serde(default)]
        gone: bool,
    },
    /// Nothing about this conversation is removed, for this reason.
    Hold {
        session: String,
        reason: HoldWord,
    },
    HoldEnded {
        session: String,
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
    },
}

impl Act {
    /// The person whom it names, if it does.
    pub(crate) fn person(&self) -> Option<&str> {
        match self {
            Self::No { about, .. } | Self::Objection { about, .. } => about.person(),
            Self::Dispute { person, .. } => person.as_deref(),
            Self::ContactAdded { person, .. }
            | Self::NoStaff { person }
            | Self::TakenFor { person, .. } => Some(person),
            Self::Delete { .. }
            | Self::Hold { .. }
            | Self::HoldEnded { .. }
            | Self::DisputeClosed { .. }
            | Self::Aged { .. }
            | Self::Erase { .. }
            | Self::ContactEnded { .. }
            | Self::ContactStopped { .. }
            | Self::Joined { .. }
            | Self::Child { .. }
            | Self::Replayed { .. } => None,
        }
    }

    /// The conversation that it is about, if it is one.
    pub(crate) fn session(&self) -> Option<&str> {
        match self {
            Self::No { about, .. } | Self::Objection { about, .. } => about.session(),
            Self::Dispute { session, .. } => session.as_deref(),
            Self::Delete { session, .. }
            | Self::Hold { session, .. }
            | Self::HoldEnded { session }
            | Self::Joined { session, .. }
            | Self::Child { session, .. }
            | Self::TakenFor { session, .. } => Some(session),
            Self::Erase { .. }
            | Self::DisputeClosed { .. }
            | Self::Aged { .. }
            | Self::ContactAdded { .. }
            | Self::ContactEnded { .. }
            | Self::ContactStopped { .. }
            | Self::NoStaff { .. }
            | Self::Replayed { .. } => None,
        }
    }

    /// When it was done, if it says so. That of a contact is not one of these: it is the time of a
    /// clock that nobody has confirmed.
    pub(crate) const fn time(&self) -> Option<u64> {
        match self {
            Self::No { time, .. }
            | Self::Dispute { time, .. }
            | Self::DisputeClosed { time, .. }
            | Self::Objection { time, .. }
            | Self::Joined { time, .. } => Some(*time),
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
                | Self::Child { .. }
                | Self::TakenFor { .. }
                | Self::Objection { about: About::Participant { .. }, .. }
        )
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
