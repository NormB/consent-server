// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Conversations, the people in them, and the records of what they answered.

use std::fmt;
use std::str::FromStr;

use crate::evidence::Evidence;

/// A moment, in seconds since the start of 1970, UTC. The library has no
/// clock: the caller says what time it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Time(u64);

impl Time {
    /// The moment this many seconds after the start of 1970.
    #[must_use]
    pub fn from_unix(seconds: u64) -> Self {
        Self(seconds)
    }

    /// The seconds since the start of 1970.
    #[must_use]
    pub fn unix(self) -> u64 {
        self.0
    }
}

/// One use of a conversation, such as `record` or `share`: 1 to 64 of the
/// characters `a-z`, `0-9`, `_`, `.` and `-`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Purpose(String);

/// The text is not a [`Purpose`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct BadPurpose;

impl fmt::Display for BadPurpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a purpose is 1 to 64 of the characters a-z, 0-9, '_', '.' and '-'")
    }
}

impl std::error::Error for BadPurpose {}

impl FromStr for Purpose {
    type Err = BadPurpose;

    fn from_str(text: &str) -> Result<Self, BadPurpose> {
        let good = |b: u8| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-');
        if (1..=64).contains(&text.len()) && text.bytes().all(good) {
            Ok(Self(text.to_owned()))
        } else {
            Err(BadPurpose)
        }
    }
}

impl Purpose {
    /// The purpose as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Purpose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

macro_rules! name_types {
    ($($(#[$doc:meta])* $name:ident)*) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            /// Takes the text as it is: it is compared, never read.
            #[must_use]
            pub fn new(text: impl Into<String>) -> Self {
                Self(text.into())
            }

            /// The text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
    )*};
}

name_types! {
    /// Names a conversation, for example by the `uuid` of its vCon.
    ConversationId
    /// Names somebody whom the operator knew before the call. It should say
    /// nothing by itself: a random id, no telephone number.
    PersonId
    /// Names whom something is shared with.
    Recipient
    /// Names one answer, in which somebody can say yes and no to more than one purpose: a
    /// random word.
    AnswerId
}

/// Who is on a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PartyKind {
    /// A person, or several: nothing here can tell voices apart. They have to
    /// agree.
    Human,
    /// A program. It needs no consent and can give none.
    Machine,
    /// Not known. As long as one party is unknown, the answer is no.
    Unknown,
}

/// Which person a participant is taken for, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PersonLink {
    /// The person.
    pub person: PersonId,
    /// What speaks for it. Nothing is a mere claim, level 0. A confirmation
    /// belongs here only if the message said "treat this call as yours": one of
    /// anything else links nobody.
    pub evidence: Vec<Evidence>,
}

/// One participant of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Party {
    /// Person or program.
    pub kind: PartyKind,
    /// When this participant joined.
    pub joined: Time,
    /// When this participant left, if they have. Whoever comes back is a new party. What counts
    /// then is in [`Question::is_from_now_on`](crate::Question::is_from_now_on).
    pub left: Option<Time>,
    /// Somebody said that this is a child. Then every answer is no. Nothing
    /// guesses an age from a voice.
    pub stated_child: bool,
    /// Somebody disputes that it was this participant, or the person whom it is taken for, who
    /// answered here, and nobody has looked at it yet. Then every answer is no, also if there is
    /// no [record](Record::disputed) of this participant.
    pub disputed: bool,
    /// The person that this participant is taken for, if any.
    pub link: Option<PersonLink>,
}

impl Party {
    /// A participant of whom nothing else is known.
    #[must_use]
    pub fn new(kind: PartyKind, joined: Time) -> Self {
        Self { kind, joined, left: None, stated_child: false, disputed: false, link: None }
    }

    /// The same participant, taken for `person` because of `evidence`.
    #[must_use]
    pub fn taken_for(mut self, person: PersonId, evidence: Vec<Evidence>) -> Self {
        self.link = Some(PersonLink { person, evidence });
        self
    }
}

/// A conversation as it is now. When somebody joins, it has one party more.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Conversation {
    /// Its name.
    pub id: ConversationId,
    /// When it began.
    pub began: Time,
    /// Everybody in it. A record names a party by the place in this list, so
    /// new parties are added at the end.
    pub parties: Vec<Party>,
}

impl Conversation {
    /// A conversation between these parties.
    #[must_use]
    pub fn new(id: ConversationId, began: Time, parties: Vec<Party>) -> Self {
        Self { id, began, parties }
    }
}

/// How much of a conversation may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Detail {
    /// A summary only.
    Summary,
    /// All of it.
    Full,
}

/// Which conversations of a person a record is about.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Scope {
    /// This one. It is a yes for the participant on whose [line](Record::line) it was asked, and
    /// for another one only with evidence of its own that it is this person.
    One(ConversationId),
    /// Each one that began at this moment or later, and in which a participant
    /// was linked to the person at the level that the rule asks for.
    Since(Time),
}

/// Whom a record is about. The two are never mixed: a yes of a line is no yes
/// of the person whose name was given on it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Subject {
    /// One line of one conversation, whoever speaks on it.
    Participant {
        /// The conversation. The record covers its data only, until the end that
        /// the answer has, and never joins the file of a person.
        conversation: ConversationId,
        /// The place in [`Conversation::parties`].
        party: usize,
    },
    /// A person whom the operator knew before.
    Person {
        /// The person.
        person: PersonId,
        /// Which conversations.
        scope: Scope,
    },
}

/// The exact text that was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Prompt {
    /// Its name in the operator's list.
    pub id: String,
    /// Its version.
    pub version: u32,
    /// Its language, as a tag of BCP 47.
    pub language: String,
}

impl Prompt {
    /// The text with this name, version and language.
    #[must_use]
    pub fn new(id: impl Into<String>, version: u32, language: impl Into<String>) -> Self {
        Self { id: id.into(), version, language: language.into() }
    }
}

/// What was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Answer {
    /// Yes. It always has an end.
    Given {
        /// How much may be used.
        detail: Detail,
        /// From this moment on.
        from: Time,
        /// Until just before this moment.
        until: Time,
    },
    /// No.
    Refused,
    /// The yes was good until now.
    Withdrawn,
}

/// One answer to one purpose. It is never changed: a new answer is a new
/// record.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Record {
    /// Its place in the order in which records were filed. No two have the
    /// same, but for a no that was said again and is filed once: it can have
    /// that of the last record from before that. Between a yes and a no with
    /// one number, the no wins.
    pub number: u64,
    /// The number of the earlier yes that this one takes the place of, for each participant for
    /// whom this one counts.
    pub replaces: Option<u64>,
    /// A yes for less limits each yes that it reaches, up to the one with this number: a larger one
    /// than its own if it is not sure that that one was said later, and 0 if it limits no other one.
    /// Without it, its own number counts. If it is not sure either that it was said before or after a no
    /// to the same purpose, it is at least the number of that no.
    pub limits_until: Option<u64>,
    /// A yes that has ended, and still limits the other ones. It is no yes any more.
    pub only_limits: bool,
    /// The answer in which it was given. A yes to what is made from a source ends a no to the
    /// source only if both are named and not the same: in one answer, and in doubt, the no wins.
    pub given_in: Option<AnswerId>,
    /// Whom it is about.
    pub subject: Subject,
    /// For a yes of a person to one conversation: the place in [`Conversation::parties`] of the
    /// participant on whose line it was asked. Without it, it counts for the one participant who
    /// is taken for this person, and if there are more for none of them without evidence of its
    /// own.
    pub line: Option<usize>,
    /// The use.
    pub purpose: Purpose,
    /// For sharing: with whom. A yes without a name covers no named
    /// recipient; a no without one stops them all.
    pub recipient: Option<Recipient>,
    /// What was asked. Nobody may have asked before a withdrawal.
    pub prompt: Option<Prompt>,
    /// What was answered.
    pub answer: Answer,
    /// What was seen or checked for this very answer: this purpose, scope,
    /// recipient and text. Evidence for another request does not belong here,
    /// not even from the same call.
    pub evidence: Vec<Evidence>,
    /// Somebody said "that was not me", and no member of staff has closed it.
    pub disputed: bool,
}

impl Record {
    /// An answer of the subject, with no evidence but the word.
    #[must_use]
    pub fn new(number: u64, subject: Subject, purpose: Purpose, answer: Answer) -> Self {
        Self {
            number,
            replaces: None,
            limits_until: None,
            only_limits: false,
            given_in: None,
            subject,
            line: None,
            purpose,
            recipient: None,
            prompt: None,
            answer,
            evidence: Vec::new(),
            disputed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_purpose_has_1_to_64_characters_of_a_small_set() {
        let longest = "a".repeat(64);
        for good in ["record", "a", "0_9.x-y", &longest] {
            assert_eq!(good.parse::<Purpose>().map(|p| p.to_string()), Ok(good.to_owned()));
        }
        let too_long = "a".repeat(65);
        for bad in ["", "Record", "to share", "é", "a/b", "a\n", &too_long] {
            assert_eq!(bad.parse::<Purpose>(), Err(BadPurpose), "{bad:?}");
        }
    }
}
