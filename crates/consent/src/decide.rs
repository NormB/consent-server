// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The question "may I?" and its answer.

use crate::evidence::{Evidence, Level};
use crate::model::{
    Answer, Conversation, Detail, Party, PartyKind, Purpose, Recipient, Record, Scope, Subject,
    Time,
};
use crate::rules::{About, Parties, PurposeRule, Rules};

/// May this be done, with this conversation?
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct Question<'a> {
    /// The use.
    pub purpose: &'a Purpose,
    /// The conversation as it is now.
    pub conversation: &'a Conversation,
    /// For sharing: with whom.
    pub recipient: Option<&'a Recipient>,
    /// How much of it.
    pub detail: Detail,
}

impl<'a> Question<'a> {
    /// The question about all of a conversation, with no recipient.
    #[must_use]
    pub fn new(purpose: &'a Purpose, conversation: &'a Conversation) -> Self {
        Self { purpose, conversation, recipient: None, detail: Detail::Full }
    }
}

/// Why the answer is no. The order is the order of the checks: the first one
/// that holds is the main reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Code {
    /// The rules do not name the purpose.
    PurposeNotConfigured,
    /// Somebody in the conversation is not known to be a person or a program,
    /// or no person is in it.
    PartiesNotKnown,
    /// The last answer is no.
    Refused,
    /// A yes was taken back.
    Withdrawn,
    /// Somebody said "that was not me", and it is not settled.
    Disputed,
    /// The purpose is about a person, and nobody said who this is.
    NoPerson,
    /// Nothing is on file.
    NoRecord,
    /// The yes has ended.
    Expired,
    /// The yes has not begun.
    NotYetValid,
    /// There is a yes, but for less, for another conversation or for another
    /// recipient.
    NotCovered,
    /// There is a yes of the person for all their conversations, but the
    /// evidence that this participant is that person is too weak.
    NotLinked,
    /// The evidence is too weak.
    LevelTooLow {
        /// The level that it reaches.
        has: Level,
        /// The level that the rule asks for.
        needs: Level,
    },
    /// Somebody said that this participant is a child.
    StatedChild,
}

impl Code {
    /// The fixed name of the reason.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PurposeNotConfigured => "purpose-not-configured",
            Self::PartiesNotKnown => "parties-not-known",
            Self::Refused => "refused",
            Self::Withdrawn => "withdrawn",
            Self::Disputed => "disputed",
            Self::NoPerson => "no-person",
            Self::NoRecord => "no-record",
            Self::Expired => "expired",
            Self::NotYetValid => "not-yet-valid",
            Self::NotCovered => "not-covered",
            Self::LevelTooLow { .. } => "level-too-low",
            Self::NotLinked => "not-linked",
            Self::StatedChild => "stated-child",
        }
    }
}

/// One reason for a no.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub struct Reason {
    /// What is missing or wrong.
    pub code: Code,
    /// The place of the party in the conversation, if it is about one.
    pub party: Option<usize>,
}

/// What a yes rests on, for one party.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Basis {
    /// The place of the party in the conversation.
    pub party: usize,
    /// The [number](Record::number) of the record with the yes.
    pub record: u64,
    /// The level that was reached.
    pub level: Level,
    /// The [way](Evidence::method) on which it was reached.
    pub method: &'static str,
}

/// Consent of the required quality is on file. It does not say that the act
/// is lawful.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Yes {
    /// The version of the rules.
    pub rules: u64,
    /// For how many seconds after the question it may be used. 0: for one act.
    pub max_age_s: u64,
    /// The moment from which the consent that the rule needs was there. With
    /// [`Parties::All`] everybody who is there now had agreed. With
    /// [`Parties::One`] somebody had, and nobody else has said no since. Nothing
    /// that was taken before it is covered.
    pub agreed_since: Time,
    /// The records that it rests on.
    pub basis: Vec<Basis>,
}

/// Consent of the required quality is not on file. It does not say that the
/// act is unlawful.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct No {
    /// The version of the rules.
    pub rules: u64,
    /// Every reason, the main one first. There is always one.
    pub reasons: Vec<Reason>,
}

/// The answer to a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a no has to stop the act"]
#[expect(clippy::exhaustive_enums, reason = "there will never be a third answer")]
pub enum Decision {
    /// Yes.
    Yes(Yes),
    /// No.
    No(No),
}

impl Decision {
    /// Whether the answer is yes.
    #[must_use]
    pub fn is_yes(&self) -> bool {
        matches!(self, Self::Yes(_))
    }
}

/// May I?
///
/// `records` can hold records about other people, conversations and purposes:
/// they are left out. What is unknown, missing or unclear is a no.
pub fn may_i(rules: &Rules, question: &Question<'_>, records: &[Record], now: Time) -> Decision {
    let no = |mut reasons: Vec<Reason>| {
        reasons.sort_unstable();
        Decision::No(No { rules: rules.version(), reasons })
    };
    let whole = |code| no(vec![Reason { code, party: None }]);

    let Some(rule) = rules.get(question.purpose) else {
        return whole(Code::PurposeNotConfigured);
    };
    let parties = &question.conversation.parties;
    if parties.iter().any(|party| party.kind == PartyKind::Unknown)
        || !parties.iter().any(|party| party.kind == PartyKind::Human)
    {
        return whole(Code::PartiesNotKnown);
    }

    let mut agreed = Vec::new();
    let mut reasons = Vec::new();
    let mut max_age_s = rule.max_age_s;
    let began = question.conversation.began;
    // When the last of them agreed, or joined, and when the first one did.
    let (mut last, mut first) = (began, None::<Time>);
    // When the last no ended that a newer yes took the place of.
    let mut last_no_ended = began;
    for (place, party) in parties.iter().enumerate() {
        if party.kind != PartyKind::Human {
            continue;
        }
        last = last.max(party.joined);
        if party.stated_child {
            reasons.push(Reason { code: Code::StatedChild, party: Some(place) });
        }
        let judged = judge(rule, question, records, now, place, party);
        last_no_ended = last_no_ended.max(judged.no_ended.unwrap_or(began));
        match judged.answer {
            Ok(agreement) => {
                max_age_s = max_age_s.min(agreement.left_s);
                last = last.max(agreement.from);
                let from = agreement.from.max(party.joined);
                first = Some(first.map_or(from, |first| first.min(from)));
                agreed.push(agreement.basis);
            }
            Err(codes) => {
                reasons.extend(codes.into_iter().map(|code| Reason { code, party: Some(place) }));
            }
        }
    }
    // With `Parties::One`, a party that did not answer does not matter, but
    // one that said no does, and so does a child.
    let stopped = reasons.iter().any(|reason| {
        matches!(reason.code, Code::Refused | Code::Withdrawn | Code::Disputed | Code::StatedChild)
    });
    let enough = match rule.parties {
        Parties::All => reasons.is_empty(),
        Parties::One => !agreed.is_empty() && !stopped,
    };
    let agreed_since = match rule.parties {
        Parties::All => last,
        Parties::One => first.unwrap_or(last).max(last_no_ended),
    };
    if enough {
        Decision::Yes(Yes { rules: rules.version(), max_age_s, agreed_since, basis: agreed })
    } else {
        no(reasons)
    }
}

/// The yes of one party.
struct Agreement {
    basis: Basis,
    /// From when on it holds.
    from: Time,
    /// For how many seconds more it holds.
    left_s: u64,
}

/// What one party said.
struct Judged {
    /// Their yes, or every reason why there is none.
    answer: Result<Agreement, Vec<Code>>,
    /// They had said no before their last yes. From when on that yes holds.
    no_ended: Option<Time>,
}

impl From<Code> for Judged {
    fn from(code: Code) -> Self {
        Self { answer: Err(vec![code]), no_ended: None }
    }
}

/// Whether one party agrees, or every reason why not.
fn judge(
    rule: &PurposeRule,
    question: &Question<'_>,
    records: &[Record],
    now: Time,
    place: usize,
    party: &Party,
) -> Judged {
    let person = party.link.as_ref().map(|link| &link.person);
    let strongest = |evidence| Evidence::strongest(evidence, rule.refuse_same_number);
    // How sure it is that this participant is that person.
    let link = strongest(party.link.as_ref().map_or(&[][..], |link| &link.evidence));
    // Whether a record is about this party, and as whom.
    let about = |record: &Record| match &record.subject {
        Subject::Participant { conversation, party } => (*conversation == question.conversation.id
            && *party == place)
            .then_some(About::Participant),
        Subject::Person { person: subject, .. } => {
            (Some(subject) == person).then_some(About::Person)
        }
    };
    let mine = || records.iter().filter(|r| r.purpose == *question.purpose && about(r).is_some());

    if mine().any(|record| record.disputed && stops(record, question)) {
        return Code::Disputed.into();
    }
    let last_no = mine().filter(|r| !is_yes(r) && stops(r, question)).max_by_key(|r| r.number);
    // A line cannot agree for the person whose name was given on it. That
    // person can agree for the line only if it is surely them who is on it.
    let may_agree = |record: &Record| match about(record) {
        Some(About::Person) => {
            rule.about == About::Person || link.level() >= Level::ContactConfirmed
        }
        Some(About::Participant) => rule.about == About::Participant,
        None => false,
    };
    let yeses = || mine().filter(|r| is_yes(r) && may_agree(r));
    let replaced = |record: &Record| yeses().any(|newer| newer.replaces == Some(record.number));
    // A yes to one conversation was asked for in it. One to all conversations
    // of a person reaches this one only if it is surely that person's.
    let standing =
        |record: &Record| matches!(record.subject, Subject::Person { scope: Scope::Since(_), .. });
    let linked = |record: &Record| !standing(record) || link.level() >= rule.level;
    let covering = || yeses().filter(|r| covers(r, question) && !replaced(r));
    let last_yes = covering()
        .filter(|r| linked(r))
        .filter_map(|r| match r.answer {
            Answer::Given { from, until, .. } => Some((r, from, until)),
            _ => None,
        })
        .max_by_key(|(r, ..)| r.number);

    if let Some(no) = last_no.filter(|no| last_yes.is_none_or(|(yes, ..)| yes.number < no.number)) {
        let is_withdrawn = no.answer == Answer::Withdrawn;
        return if is_withdrawn { Code::Withdrawn } else { Code::Refused }.into();
    }
    let Some((record, from, until)) = last_yes else {
        let code = if rule.about == About::Person && person.is_none() {
            Code::NoPerson
        } else if covering().next().is_some() {
            Code::NotLinked
        } else if yeses().next().is_some() {
            Code::NotCovered
        } else {
            Code::NoRecord
        };
        return code.into();
    };
    let no_ended = last_no.map(|_| from);

    let mut codes = Vec::new();
    let left_s = until.unix().saturating_sub(now.unix());
    if left_s == 0 {
        codes.push(Code::Expired);
    } else if now < from {
        codes.push(Code::NotYetValid);
    }
    let mut evidence = strongest(&record.evidence);
    // A standing yes rests on two proofs: the weaker one counts.
    if standing(record) && link.level() < evidence.level() {
        evidence = link;
    }
    let level = evidence.level();
    if level < rule.level {
        codes.push(Code::LevelTooLow { has: level, needs: rule.level });
    }
    let answer = if codes.is_empty() {
        let basis = Basis { party: place, record: record.number, level, method: evidence.method() };
        Ok(Agreement { basis, from, left_s })
    } else {
        Err(codes)
    };
    Judged { answer, no_ended }
}

fn is_yes(record: &Record) -> bool {
    matches!(record.answer, Answer::Given { .. })
}

/// Whether the conversation asked about is one of those of the record.
fn in_scope(record: &Record, question: &Question<'_>) -> bool {
    match &record.subject {
        Subject::Participant { conversation, .. }
        | Subject::Person { scope: Scope::One(conversation), .. } => {
            *conversation == question.conversation.id
        }
        Subject::Person { scope: Scope::Since(time), .. } => question.conversation.began >= *time,
    }
}

/// Whether a no or a dispute reaches the question. In doubt it does.
fn stops(record: &Record, question: &Question<'_>) -> bool {
    in_scope(record, question)
        && match (&record.recipient, question.recipient) {
            (Some(theirs), Some(asked)) => theirs == asked,
            _ => true,
        }
}

/// Whether a yes reaches the question. In doubt it does not.
fn covers(record: &Record, question: &Question<'_>) -> bool {
    in_scope(record, question)
        && record.recipient.as_ref() == question.recipient
        && matches!(record.answer, Answer::Given { detail, .. } if detail >= question.detail)
}
