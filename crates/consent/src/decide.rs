// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The question "may I?" and its answer.

use crate::evidence::{Evidence, Level};
use crate::model::{
    Answer, Conversation, Detail, Party, PartyKind, PersonId, Purpose, Recipient, Record, Scope,
    Subject, Time,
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
    /// It is only about what comes from this moment on, as for a recording that goes on. Then
    /// nobody who has [left](Party::left) has to have agreed, and their yes is not the one that
    /// is enough. Their no still counts, until they say yes on another line, if both lines are
    /// surely theirs. For everything else they are in what is used, and have to have agreed.
    pub is_from_now_on: bool,
    /// A yes up to this [number](Record::number) needs no yes to the source, whatever
    /// [`PurposeRule::needs_source`] says: it was given before that was asked for. 0: each one needs it.
    pub old_until: u64,
}

impl<'a> Question<'a> {
    /// The question about all of a conversation, with no recipient.
    #[must_use]
    pub fn new(purpose: &'a Purpose, conversation: &'a Conversation) -> Self {
        Self {
            purpose,
            conversation,
            recipient: None,
            detail: Detail::Full,
            is_from_now_on: false,
            old_until: 0,
        }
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
    /// No to something that this is [made from](PurposeRule::from), and no yes to this in a
    /// later answer.
    SourceRefused,
    /// A yes to something that this is made from was taken back, with no yes to this in a later
    /// answer.
    SourceWithdrawn,
    /// An answer to something that this is made from is disputed.
    SourceDisputed,
    /// The purpose is about a person, and nobody said who this is.
    NoPerson,
    /// Nothing is on file.
    NoRecord,
    /// They agreed to this and not to what it is [made from](PurposeRule::needs_source).
    SourceMissing,
    /// The yes has ended.
    Expired,
    /// The yes to something that this is made from has ended.
    SourceExpired,
    /// The yes has not begun.
    NotYetValid,
    /// There is a yes, but for less, for another conversation or for another
    /// recipient.
    NotCovered,
    /// There is a yes of the person, for all their conversations or asked on another line of this
    /// one, but the evidence that this participant is that person is too weak.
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
            Self::SourceRefused => "source-refused",
            Self::SourceWithdrawn => "source-withdrawn",
            Self::SourceDisputed => "source-disputed",
            Self::NoPerson => "no-person",
            Self::NoRecord => "no-record",
            Self::SourceMissing => "source-missing",
            Self::Expired => "expired",
            Self::SourceExpired => "source-expired",
            Self::NotYetValid => "not-yet-valid",
            Self::NotCovered => "not-covered",
            Self::LevelTooLow { .. } => "level-too-low",
            Self::NotLinked => "not-linked",
            Self::StatedChild => "stated-child",
        }
    }

    /// Whether it is a no for everybody, also where the yes of one party is enough.
    fn stops_all(self) -> bool {
        matches!(
            self,
            Self::Refused
                | Self::Withdrawn
                | Self::Disputed
                | Self::SourceRefused
                | Self::SourceWithdrawn
                | Self::SourceDisputed
                | Self::StatedChild
        )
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
    /// The records that it rests on, one for each party that agreed and has to.
    pub basis: Vec<Basis>,
    /// The records of what this is [made from](PurposeRule::from), whose end is its end too.
    pub sources: Vec<Basis>,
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
/// they are left out. Those to the purposes that this one is made from, see
/// [`Rules::sources`], have to be there. What is unknown, missing or unclear is a no.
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
    let has = |kind| parties.iter().any(|one| one.kind == kind && !has_gone(one, question));
    if has(PartyKind::Unknown) || !has(PartyKind::Human) {
        return whole(Code::PartiesNotKnown);
    }

    let (mut agreed, mut agreed_sources) = (Vec::new(), Vec::new());
    let mut reasons = Vec::new();
    let mut max_age_s = rule.max_age_s;
    let began = question.conversation.began;
    // When the last of them agreed, or joined, and when the first one did.
    let (mut last, mut first) = (began, None::<Time>);
    // When the last no ended that a newer yes took the place of.
    let mut last_no_ended = began;
    for (place, party) in parties.iter().enumerate() {
        if party.disputed {
            // Whatever is on file, and whoever else agreed.
            reasons.push(Reason { code: Code::Disputed, party: Some(place) });
            continue;
        }
        if party.stated_child {
            reasons.push(Reason { code: Code::StatedChild, party: Some(place) });
        }
        let side = Side { rule, purpose: question.purpose, question, records, place, party };
        let judged = judge_all(rules, &side, now);
        last_no_ended = last_no_ended.max(judged.no_ended.unwrap_or(began));
        let gone = party.left.filter(|_| question.is_from_now_on);
        // A program is not asked, and nobody of an unknown kind is here who has not left. But a no
        // that was said on such a line is one.
        if party.kind != PartyKind::Human || gone.is_some() {
            match judge_gone(rules, &side, judged, gone.unwrap_or(began), now) {
                Ok((since, again)) => {
                    let ended = again.unwrap_or(began);
                    let (since, ended) = match party.kind {
                        PartyKind::Human => (since, ended),
                        PartyKind::Machine => (ended, ended),
                        // Until they left, nobody knew who that was, and no yes was enough.
                        PartyKind::Unknown => {
                            let since = since.max(gone.unwrap_or(began));
                            (since, since)
                        }
                    };
                    last = last.max(since);
                    last_no_ended = last_no_ended.max(ended);
                }
                Err(codes) => reasons
                    .extend(codes.into_iter().map(|code| Reason { code, party: Some(place) })),
            }
            continue;
        }
        last = last.max(party.joined);
        match judged.answer {
            Ok(agreement) => {
                max_age_s = max_age_s.min(agreement.left_s);
                last = last.max(agreement.from);
                let from = agreement.from.max(party.joined);
                first = Some(first.map_or(from, |first| first.min(from)));
                agreed.push(agreement.basis);
                agreed_sources.extend(agreement.sources);
            }
            Err(codes) => {
                reasons.extend(codes.into_iter().map(|code| Reason { code, party: Some(place) }));
            }
        }
    }
    // With `Parties::One`, a party that did not answer does not matter, but
    // one that said no does, and so does a child.
    let stopped = reasons.iter().any(|reason| reason.code.stops_all());
    let enough = match rule.parties {
        Parties::All => reasons.is_empty(),
        Parties::One => !agreed.is_empty() && !stopped,
    };
    let agreed_since = match rule.parties {
        Parties::All => last,
        Parties::One => first.unwrap_or(last).max(last_no_ended),
    };
    if enough {
        Decision::Yes(Yes {
            rules: rules.version(),
            max_age_s,
            agreed_since,
            basis: agreed,
            sources: agreed_sources,
        })
    } else {
        no(reasons)
    }
}

/// Whether somebody is in nothing of what the question is about, because they left before.
fn has_gone(party: &Party, question: &Question<'_>) -> bool {
    question.is_from_now_on && party.left.is_some()
}

/// What one party said to a purpose and to all that it is made from.
fn judge_all<'a>(rules: &'a Rules, side: &Side<'a>, now: Time) -> Judged<'a> {
    let mut judged = judge(side, now);
    let is_old = |(yes, _): &(&Record, Time)| yes.number <= side.question.old_until;
    let is_exempt = judged.last_yes.as_ref().is_some_and(is_old);
    let mut is_needed = side.rule.needs_source;
    for (purpose, rule) in rules.sources(side.purpose) {
        judged.limit(&Side { rule, purpose, ..*side }, is_needed && !is_exempt, now);
        is_needed = rule.needs_source;
    }
    judged
}

/// What counts of somebody who `left`: only what stops it for the others. If nothing does, from
/// when on that is so, and since when a yes on another line has ended their no.
fn judge_gone(
    rules: &Rules,
    side: &Side<'_>,
    judged: Judged<'_>,
    left: Time,
    now: Time,
) -> Result<(Time, Option<Time>), Vec<Code>> {
    let codes = match judged.answer {
        Ok(agreement) => return Ok((agreement.from.max(side.party.joined), None)),
        Err(codes) => codes,
    };
    let stops: Vec<_> = codes.into_iter().filter(|code| code.stops_all()).collect();
    if stops.is_empty() {
        return Ok((left, None));
    }
    agreed_again(rules, side, &stops, now).map(|from| (left.max(from), Some(from))).ok_or(stops)
}

/// From when on somebody who said no and left has agreed on another line of the conversation. Both
/// lines have to be surely theirs. A dispute, a child and a no to a source are not ended by it.
fn agreed_again(rules: &Rules, gone: &Side<'_>, codes: &[Code], now: Time) -> Option<Time> {
    if !codes.iter().all(|code| matches!(code, Code::Refused | Code::Withdrawn)) {
        return None;
    }
    let no = gone.last_no()?;
    gone.person()?;
    let is_sure = |side: &Side<'_>| side.link().level() >= gone.sure_level();
    let parties = gone.question.conversation.parties.iter().enumerate();
    let sides = parties
        .filter(|(_, party)| party.kind == PartyKind::Human && !has_gone(party, gone.question))
        .map(|(place, party)| Side { place, party, ..*gone })
        .filter(|side| side.person() == gone.person() && is_sure(side) && is_sure(gone));
    sides
        .filter_map(|side| judge_all(rules, &side, now).answer.ok())
        .filter(|agreement| agreement.basis.record > no.number)
        .map(|agreement| agreement.from)
        .min()
}

/// The yes of one party.
struct Agreement {
    basis: Basis,
    /// What it is made from, as far as this party answered to it.
    sources: Vec<Basis>,
    /// From when on it holds.
    from: Time,
    /// For how many seconds more it holds.
    left_s: u64,
}

/// What one party said.
struct Judged<'a> {
    /// Their yes, or every reason why there is none.
    answer: Result<Agreement, Vec<Code>>,
    /// The record that counts, if it is a yes to as much as is asked, also one that has ended. From when
    /// on it holds.
    last_yes: Option<(&'a Record, Time)>,
    /// They had said no before their last yes. From when on that yes holds.
    no_ended: Option<Time>,
}

impl From<Code> for Judged<'_> {
    fn from(code: Code) -> Self {
        Self { answer: Err(vec![code]), last_yes: None, no_ended: None }
    }
}

impl<'a> Judged<'a> {
    fn refuse(&mut self, code: Code) {
        match &mut self.answer {
            Ok(_) => self.answer = Err(vec![code]),
            Err(codes) => codes.push(code),
        }
    }

    /// Takes in what the same party said to something that the purpose is made from. If that `is_needed`,
    /// it has to be a yes.
    fn limit(&mut self, source: &Side<'a>, is_needed: bool, now: Time) {
        if source.is_disputed() {
            return self.refuse(Code::SourceDisputed);
        }
        let last_no = source.last_no();
        let stop = |no: &Record| match no.answer {
            Answer::Withdrawn => Code::SourceWithdrawn,
            _ => Code::SourceRefused,
        };
        if let Some(no) = last_no {
            let Some((_, from)) = self.last_yes.filter(|(yes, _)| is_later(yes, no)) else {
                return self.refuse(stop(no));
            };
            // Nothing from before that yes is covered.
            self.no_ended = Some(self.no_ended.map_or(from, |ended| ended.max(from)));
        }
        let Some((_, from)) = self.last_yes else { return };
        // What was over when they agreed to this says nothing, and what the no was surely after. With
        // one number for both nobody can tell: it is no yes, and it still says for how much.
        let is_open = |one: &Given<'_>, number: u64| {
            one.until > from && last_no.is_none_or(|no| number >= no.number)
        };
        let is_after_no = |r: &'a Record| last_no.is_none_or(|no| r.number > no.number);
        // If they were asked for the source, both hold, or neither.
        let recipient = source.question.recipient;
        let newest = |is_it: fn(Option<&Recipient>, Option<&Recipient>) -> bool| {
            let mine = source.good_yeses().filter(|r| is_it(r.recipient.as_ref(), recipient));
            mine.filter_map(given)
                .max_by_key(|yes| yes.record.number)
                .filter(|yes| is_open(yes, yes.record.number) && is_after_no(yes.record))
        };
        let last_yes = newest(|theirs, asked| theirs.is_none() || theirs == asked);
        let exact = newest(|theirs, asked| theirs == asked);
        if is_needed && last_yes.is_none() {
            // One that was over when they agreed to this is no yes to both.
            let reaches = |r: &&Record| r.recipient.is_none() || r.recipient.as_ref() == recipient;
            let was_there = source.good_yeses().filter(reaches).any(is_after_no);
            return self.refuse(if was_there { Code::SourceExpired } else { Code::SourceMissing });
        }
        // One that is no yes to it still says for how much.
        let left = source.left_of(last_yes.as_ref(), exact.map(|yes| yes.record.number), is_open);
        let Some((detail, until)) = left else { return };
        let left_s = until.unix().saturating_sub(now.unix());
        if detail < source.question.detail {
            // The no to the source ended only as far as that.
            self.refuse(last_no.map_or(Code::NotCovered, stop));
        } else if left_s == 0 {
            self.refuse(Code::SourceExpired);
        } else if last_yes.as_ref().is_some_and(|yes| now < yes.from) {
            self.refuse(Code::NotYetValid);
        } else if let Ok(agreement) = &mut self.answer {
            agreement.left_s = agreement.left_s.min(left_s);
            if let Some(yes) = last_yes {
                agreement.from = agreement.from.max(yes.from);
                agreement.sources.push(source.basis(yes.record));
            }
        }
    }
}

/// Whether a yes was given in a later answer than a no. If nobody can tell, it was not.
fn is_later(yes: &Record, no: &Record) -> bool {
    yes.number > no.number
        && matches!((&yes.given_in, &no.given_in), (Some(one), Some(other)) if one != other)
}

/// A yes with what it says.
struct Given<'a> {
    record: &'a Record,
    detail: Detail,
    from: Time,
    until: Time,
}

fn given(record: &Record) -> Option<Given<'_>> {
    match record.answer {
        Answer::Given { detail, from, until } => Some(Given { record, detail, from, until }),
        _ => None,
    }
}

/// The records to one purpose, as they concern one party and its rule reads them.
#[derive(Clone, Copy)]
struct Side<'a> {
    rule: &'a PurposeRule,
    purpose: &'a Purpose,
    question: &'a Question<'a>,
    records: &'a [Record],
    place: usize,
    party: &'a Party,
}

impl<'a> Side<'a> {
    fn person(&self) -> Option<&'a PersonId> {
        self.party.link.as_ref().map(|link| &link.person)
    }

    fn strongest(&self, evidence: &[Evidence]) -> Evidence {
        Evidence::strongest(evidence, self.rule.refuse_same_number)
    }

    /// How sure it is that this participant is that person.
    fn link(&self) -> Evidence {
        self.strongest(self.party.link.as_ref().map_or(&[][..], |link| &link.evidence))
    }

    /// Whether a record is about this party, and as whom.
    fn about(&self, record: &Record) -> Option<About> {
        match &record.subject {
            Subject::Participant { conversation, party } => {
                (*conversation == self.question.conversation.id && *party == self.place)
                    .then_some(About::Participant)
            }
            Subject::Person { person, .. } => {
                (Some(person) == self.person()).then_some(About::Person)
            }
        }
    }

    fn mine(&self) -> impl Iterator<Item = &'a Record> {
        self.records.iter().filter(move |r| r.purpose == *self.purpose && self.about(r).is_some())
    }

    fn is_disputed(&self) -> bool {
        self.mine().any(|record| record.disputed && stops(record, self.question))
    }

    fn last_no(&self) -> Option<&'a Record> {
        self.mine().filter(|r| !is_yes(r) && stops(r, self.question)).max_by_key(|r| r.number)
    }

    /// A line cannot agree for the person whose name was given on it. That person can agree
    /// for the line only if it is surely them who is on it.
    fn may_agree(&self, record: &Record) -> bool {
        match self.about(record) {
            Some(About::Person) => {
                self.rule.about == About::Person || self.link().level() >= Level::ContactConfirmed
            }
            Some(About::Participant) => self.rule.about == About::Participant,
            None => false,
        }
    }

    fn yeses(&self) -> impl Iterator<Item = &'a Record> {
        self.mine().filter(move |r| is_yes(r) && !r.only_limits && self.may_agree(r))
    }

    /// Whether a later yes that counts for this party and this conversation took the place of this
    /// one, or of one that did.
    fn is_replaced(&self, record: &Record) -> bool {
        let counts = |newer: &&Record| self.is_linked(newer) && in_scope(newer, self.question);
        self.yeses().filter(counts).any(|newer| {
            let mut last = newer;
            while let Some(number) = last.replaces.filter(|number| *number < last.number) {
                if number == record.number {
                    return true;
                }
                let Some(earlier) = self.yeses().find(|one| one.number == number) else { break };
                last = earlier;
            }
            false
        })
    }

    /// Those that count here, to whomever they are. One that is too weak for the rule is no yes.
    fn good_yeses(&self) -> impl Iterator<Item = &'a Record> {
        self.yeses().filter(move |r| {
            in_scope(r, self.question)
                && self.is_linked(r)
                && self.evidence(r).level() >= self.rule.level
        })
    }

    /// What is left of a yes, or of all that can be agreed to if there is none, after each one for less.
    /// That reaches as far as a no in its place, also where it is no yes: without a recipient it is
    /// about all of them, and it needs no level. Those that are not open say nothing: that is asked with
    /// the number of the last one that they limit.
    ///
    /// `exact` is the number of the last yes to exactly what is asked, and what came before that is over.
    /// Without one it is over if it was said anew to the same recipient: by a yes that counts here, or
    /// by one for the same conversations that has the proof too, if this one had it.
    fn left_of(
        &self,
        yes: Option<&Given<'a>>,
        exact: Option<u64>,
        is_open: impl Fn(&Given<'a>, u64) -> bool,
    ) -> Option<(Detail, Time)> {
        let said = || self.mine().filter(|r| is_yes(r) && stops(r, self.question));
        let has_proof = |r: &Record| self.strongest(&r.evidence).level() >= self.rule.level;
        let is_said_anew = |one: &Record, last: u64| {
            let is_later = |r: &&Record| r.number > last && r.recipient == one.recipient;
            let is_like_it = |r: &Record| {
                !r.only_limits && r.subject == one.subject && (has_proof(r) || !has_proof(one))
            };
            self.good_yeses().any(|r| is_later(&r)) || said().filter(is_later).any(is_like_it)
        };
        let reach = |one: &Record| one.limits_until.unwrap_or(one.number);
        let is_over = |one: &Record| {
            let last = reach(one);
            last == 0 || exact.map_or_else(|| is_said_anew(one, last), |number| last < number)
        };
        let others = said()
            .filter(|r| yes.is_none_or(|yes| yes.record.number != r.number) && !is_over(r))
            .filter_map(given)
            .filter(|one| is_open(one, reach(one.record)))
            .map(|one| (one.detail, one.until));
        let least = |(detail, until): (Detail, Time), one: (Detail, Time)| {
            (detail.min(one.0), until.min(one.1))
        };
        yes.map(|yes| (yes.detail, yes.until)).into_iter().chain(others).reduce(least)
    }

    /// The level at which a line is surely that of a person, also under a rule that asks for none.
    fn sure_level(&self) -> Level {
        self.rule.level.max(Level::NumberAttested)
    }

    /// Whether another line is taken for the same person.
    fn shares_person(&self) -> bool {
        let is_theirs = |party: &&Party| {
            party.kind == PartyKind::Human
                && party.link.as_ref().map(|link| &link.person) == self.person()
        };
        self.person().is_some()
            && self.question.conversation.parties.iter().filter(is_theirs).count() > 1
    }

    /// Whether a yes of the person to this conversation was asked on this line. One that does not
    /// say on which line it was is for the only one that is taken for the person.
    fn is_asked_here(&self, record: &Record) -> bool {
        record.line.map_or_else(|| !self.shares_person(), |line| line == self.place)
    }

    /// A yes to one conversation was asked for in it. One to all conversations of a person
    /// reaches this one only if it is surely that person's, and one to this conversation
    /// reaches another line than its own only if that line is surely that person's.
    fn is_linked(&self, record: &Record) -> bool {
        let needs = if is_standing(record) {
            self.rule.level
        } else if self.about(record) == Some(About::Person) && !self.is_asked_here(record) {
            self.sure_level()
        } else {
            return true;
        };
        self.link().level() >= needs
    }

    /// What a yes is worth. A standing one rests on two proofs: the weaker one counts.
    fn evidence(&self, record: &Record) -> Evidence {
        let evidence = self.strongest(&record.evidence);
        let link = self.link();
        if is_standing(record) && link.level() < evidence.level() { link } else { evidence }
    }

    fn basis(&self, record: &Record) -> Basis {
        let evidence = self.evidence(record);
        let (level, method) = (evidence.level(), evidence.method());
        Basis { party: self.place, record: record.number, level, method }
    }
}

/// Whether a record is for all conversations of a person.
fn is_standing(record: &Record) -> bool {
    matches!(record.subject, Subject::Person { scope: Scope::Since(_), .. })
}

/// Whether one party agrees, or every reason why not.
fn judge<'a>(side: &Side<'a>, now: Time) -> Judged<'a> {
    let (rule, question) = (side.rule, side.question);
    if side.is_disputed() {
        return Code::Disputed.into();
    }
    let last_no = side.last_no();
    let covering = || side.yeses().filter(|r| covers(r, question) && !side.is_replaced(r));
    let last_yes = covering()
        .filter(|r| side.is_linked(r))
        .filter_map(given)
        .max_by_key(|yes| yes.record.number)
        .map(|mut yes| {
            if let Some(left) = side.left_of(Some(&yes), Some(yes.record.number), |_, _| true) {
                (yes.detail, yes.until) = left;
            }
            yes
        });

    // A no ends only as far as the last yes goes.
    let is_ended = |no: &&Record| {
        let after = last_yes.as_ref().filter(|yes| yes.record.number > no.number);
        after.is_some_and(|yes| yes.detail >= question.detail)
    };
    if let Some(no) = last_no.filter(|no| !is_ended(no)) {
        let is_withdrawn = no.answer == Answer::Withdrawn;
        return if is_withdrawn { Code::Withdrawn } else { Code::Refused }.into();
    }
    let Some(Given { record, detail, from, until }) = last_yes else {
        let code = if rule.about == About::Person && side.person().is_none() {
            Code::NoPerson
        } else if covering().next().is_some() {
            Code::NotLinked
        } else if side.yeses().next().is_some() {
            Code::NotCovered
        } else {
            Code::NoRecord
        };
        return code.into();
    };

    let mut codes = Vec::new();
    let left_s = until.unix().saturating_sub(now.unix());
    if left_s == 0 {
        codes.push(Code::Expired);
    } else if now < from {
        codes.push(Code::NotYetValid);
    }
    let basis = side.basis(record);
    if detail < question.detail {
        codes.push(Code::NotCovered);
    }
    if basis.level < rule.level {
        codes.push(Code::LevelTooLow { has: basis.level, needs: rule.level });
    }
    let answer = if codes.is_empty() {
        Ok(Agreement { basis, sources: Vec::new(), from, left_s })
    } else {
        Err(codes)
    };
    // Nor does it end a no to the source for more than what is left of it.
    let last_yes = (detail >= question.detail).then_some((record, from));
    Judged { answer, last_yes, no_ended: last_no.map(|_| from) }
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
