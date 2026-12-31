// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Every short sequence of answers of two people, against the meaning of the rules in a few lines
//! each. `CONSENT_LENGTH` is how many answers a sequence has at most: 2 without it, which takes a
//! few seconds, and with 3 it is for a release build.

use std::collections::BTreeMap;

use consent::{
    About, Answer, AnswerId, Channel, Contact, Conversation, ConversationId, Detail, Evidence,
    Level, Parties, Party, PartyKind, PersonId, Purpose, PurposeRule, Question, Recipient, Record,
    Rules, Scope, Subject, Time, may_i,
};

const DAY: u64 = 86_400;
const START: u64 = 1_800_000_000;
/// When each of the two calls began.
const BEGAN: [u64; 2] = [START, START + 10];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Word {
    No,
    Summary,
    All,
    /// All of it, for one day.
    Day,
    /// All of it, and somebody says that it was somebody else. Nobody has looked at that yet.
    Disputed,
    /// In one answer: no to the recording, and all of the transcript.
    OnlyTheTranscript,
    /// In one answer: all of the recording, and no to the transcript.
    OnlyTheRecording,
    // The same without the proof that the rules ask for in `Setting::is_strict`.
    WeakSummary,
    WeakAll,
    WeakDay,
}

impl Word {
    fn is_weak(self) -> bool {
        matches!(self, Self::WeakSummary | Self::WeakAll | Self::WeakDay)
    }

    /// What it says about this use, at this time. None is a no.
    fn left(self, what: Use, time: u64) -> Option<Left> {
        let is_for_all_of_it = !matches!(self, Self::Summary | Self::WeakSummary);
        let days = if matches!(self, Self::Day | Self::WeakDay) { 1 } else { 90 };
        let is_no = match self {
            Self::No => true,
            Self::OnlyTheTranscript => what == Use::Record,
            Self::OnlyTheRecording => what == Use::Transcribe,
            _ => false,
        };
        (!is_no).then_some(Left { is_for_all_of_it, until: time + days * DAY })
    }
}

/// The transcript is made from the recording, and the training has nothing to do with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Use {
    Record,
    Transcribe,
    Train,
}

const USES: [Use; 3] = [Use::Record, Use::Transcribe, Use::Train];

/// What one of the two says in one answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Said {
    who: usize,
    call: usize,
    word: Word,
    is_for_all_calls: bool,
    what: Use,
    /// Also for the transcript.
    is_for_both: bool,
    to: Option<&'static str>,
    /// At which second it was said. They come in the order of the sequence.
    second: u8,
}

impl Said {
    fn is_about(&self, what: Use) -> bool {
        self.what == what || (self.is_for_both && what == Use::Transcribe)
    }

    fn says_yes(&self, what: Use) -> bool {
        self.is_about(what) && self.word.left(what, 0).is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Asked {
    call: usize,
    what: Use,
    is_for_all_of_it: bool,
    to: Option<&'static str>,
    is_a_day_later: bool,
}

/// Who is on the lines, what the rules ask for, and how the answers come.
#[expect(clippy::struct_excessive_bools, reason = "none of them says anything of another one")]
#[derive(Debug, Clone, Copy)]
struct Setting {
    parties: Parties,
    /// If not, the name of the first one is a mere claim.
    is_sure: bool,
    /// A yes needs a proof.
    is_strict: bool,
    /// How many seconds there are between two answers.
    apart: u64,
    /// What was said within ten seconds can have been said in either order.
    is_unsure: bool,
    /// Of one answer, what it says about the transcript is filed first.
    is_backwards: bool,
}

impl Setting {
    /// Whether this yes to it came after the other one, and maybe was said before it.
    fn is_in_doubt(&self, one: &Said, yes: &Said, what: Use) -> bool {
        yes.says_yes(what) && self.can_be_before(yes, one)
    }

    /// Whether this one can have been said before the other one, of the same person and about the
    /// same recipient.
    fn can_be_before(&self, one: &Said, other: &Said) -> bool {
        self.is_unsure
            && one.who == other.who
            && (one.to.is_none() || other.to.is_none() || one.to == other.to)
            && one.second <= other.second + 10
    }

    /// Whether the yes in this place was not surely said before the no in the other one, whichever
    /// of them came first.
    fn is_after(&self, yes: usize, no: usize, what: Use, said: &[Said]) -> bool {
        said[no].is_about(what)
            && !said[no].says_yes(what)
            && said[yes].says_yes(what)
            && self.can_be_before(&said[no], &said[yes])
    }

    /// Up to which place the no in this one ends each yes: that of the last one in doubt with it,
    /// to the same or to what the question is about.
    fn reach_of_no(&self, at: usize, what: Use, asked: Use, said: &[Said]) -> usize {
        let is_in_doubt = |later: &usize| {
            [what, asked].iter().any(|what| self.is_in_doubt(&said[at], &said[*later], *what))
        };
        (at + 1..said.len()).rev().find(is_in_doubt).unwrap_or(at)
    }

    /// Up to which place the yes in this one says for how much: that of the last yes in doubt with
    /// it, and as far as each no goes that was not surely said after it.
    fn reach_of_yes(&self, at: usize, what: Use, asked: Use, said: &[Said]) -> usize {
        let later = (at + 1..said.len())
            .rev()
            .find(|later| self.is_in_doubt(&said[at], &said[*later], what));
        let noes = (0..said.len()).filter(|no| self.is_after(at, *no, what, said));
        let noes = noes.map(|no| self.reach_of_no(no, what, asked, said));
        noes.max().max(later).max(Some(at)).unwrap_or(at)
    }

    /// When the answer in this place was given.
    fn time(&self, at: usize) -> u64 {
        START + self.apart * (at as u64 + 1)
    }

    /// When the question is asked, an hour after the last of so many answers.
    fn now(&self, asked: &Asked, answers: usize) -> u64 {
        let days = u64::from(asked.is_a_day_later);
        START + self.apart * answers as u64 + 3600 + days * DAY
    }
}

// The meaning.

/// What a yes is still good for.
#[derive(Debug, Clone, Copy)]
struct Left {
    is_for_all_of_it: bool,
    until: u64,
}

#[derive(Debug, Default)]
struct Heard {
    /// Up to where somebody's no reaches.
    no: Option<usize>,
    /// Something of it is disputed, and no yes ends that.
    is_disputed: bool,
    /// Each yes to this question that came after the no.
    yeses: Vec<Yes>,
    /// Each yes that is about this question, also if it is none to it.
    all: Vec<Any>,
}

#[derive(Debug)]
struct Yes {
    /// Its place.
    at: usize,
    /// How much it was for by itself.
    said: Left,
    /// What the later ones left of it.
    left: Left,
    /// Nobody said yes after it without the proof that the rules ask for.
    is_enough: bool,
}

#[derive(Debug)]
struct Any {
    at: usize,
    /// Up to which place it says for how much.
    reach: usize,
    said: Left,
    /// There is one of the same kind that was surely said later.
    is_taken_back: bool,
}

impl Heard {
    /// Whether what is made from this, and was agreed to at this time, is for no more than somebody
    /// said here. What was over by then counts as none.
    fn leaves(&self, agreed: u64, holds: impl Fn(&Left) -> bool) -> bool {
        let last = self.yeses.last();
        let is_there = last.is_some_and(|last| last.said.until > agreed);
        // What was surely said before the last yes, or before the no, says nothing any more.
        let since = last.map(|last| last.at).or(self.no);
        let is_open = |one: &&Any| since.is_none_or(|since| one.reach >= since);
        self.all.iter().filter(is_open).all(|one| {
            (one.is_taken_back && !is_there) || one.said.until <= agreed || holds(&one.said)
        })
    }
}

/// What somebody said about one use, as it is about this question.
fn heard(setting: Setting, who: usize, what: Use, asked: &Asked, said: &[Said]) -> Heard {
    let mut heard = Heard::default();
    for (at, one) in said.iter().enumerate().filter(|(_, one)| one.who == who && one.is_about(what))
    {
        // In its own call, or in each from that on. For one recipient, or for all.
        let is_reached = one.call == asked.call || (one.is_for_all_calls && asked.call > one.call);
        let is_same = one.to.is_none() || asked.to.is_none() || one.to == asked.to;
        if !is_reached || !is_same {
            continue;
        }
        let Some(left) = one.word.left(what, setting.time(at)) else {
            heard.no = heard.no.max(Some(setting.reach_of_no(at, what, asked.what, said)));
            continue;
        };
        let reach = setting.reach_of_yes(at, what, asked.what, said);
        heard.is_disputed |= one.word == Word::Disputed;
        // As a yes it has to name the recipient, and to be surely theirs.
        let is_theirs = !one.is_for_all_calls || setting.is_sure || who == 1;
        let is_enough = !one.word.is_weak();
        let is_about_it = one.to == asked.to && is_theirs;
        if is_about_it && !is_enough {
            heard.yeses.iter_mut().for_each(|yes| yes.is_enough = false);
        }
        if is_about_it && (is_enough || what == asked.what) {
            heard.yeses.push(Yes { at, said: left, left, is_enough });
        }
        // One without the proof takes nothing back that had it, or that was said for other calls.
        let scope = |one: &Said| (one.is_for_all_calls, one.call);
        for other in heard.all.iter_mut().filter(|other| other.reach < at) {
            let before = &said[other.at];
            other.is_taken_back |= before.to == one.to
                && ((is_theirs && is_enough) || scope(before) == scope(one))
                && (is_enough || before.word.is_weak());
        }
        heard.all.push(Any { at, reach, said: left, is_taken_back: false });
    }
    let no = heard.no;
    heard.yeses.retain(|yes| no.is_none_or(|no| yes.at > no));
    // Whatever was agreed to before is for no more than what is said later.
    for yes in &mut heard.yeses {
        for other in heard.all.iter().filter(|other| other.reach >= yes.at) {
            yes.left.is_for_all_of_it &= other.said.is_for_all_of_it;
            yes.left.until = yes.left.until.min(other.said.until);
        }
    }
    heard
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Says {
    Yes,
    No,
    Nothing,
}

/// What one of the two says to the question.
fn says(setting: Setting, who: usize, asked: &Asked, said: &[Said]) -> Says {
    let covers = |left: &Left| left.is_for_all_of_it || !asked.is_for_all_of_it;
    let holds = |left: &Left| covers(left) && left.until > setting.now(asked, said.len());
    let own = heard(setting, who, asked.what, asked, said);
    // A no ends as far as a yes goes, and for good.
    let is_no = own.no.is_some() && !own.yeses.iter().any(|yes| covers(&yes.left));
    if own.is_disputed || is_no {
        return Says::No;
    }
    let mut source = Heard::default();
    if asked.what == Use::Transcribe {
        source = heard(setting, who, Use::Record, asked, said);
        // A no to the recording ends with a yes to the transcript in a later answer, as far as
        // that goes.
        let ends = |yes: &Yes| {
            source.no.is_none_or(|no| yes.at > no)
                && covers(&yes.left)
                && source.leaves(setting.time(yes.at), covers)
        };
        if source.is_disputed || (source.no.is_some() && !own.yeses.iter().any(ends)) {
            return Says::No;
        }
    }
    let is_yes =
        |yes: &Yes| yes.is_enough && holds(&yes.left) && source.leaves(setting.time(yes.at), holds);
    if own.yeses.iter().any(is_yes) { Says::Yes } else { Says::Nothing }
}

fn is_meant(setting: Setting, asked: &Asked, said: &[Said]) -> bool {
    let both = [0, 1].map(|who| says(setting, who, asked, said));
    match setting.parties {
        Parties::One => both.contains(&Says::Yes) && !both.contains(&Says::No),
        _ => both == [Says::Yes; 2],
    }
}

// The library.

struct Library {
    setting: Setting,
    rules: Rules,
    calls: [Conversation; 2],
    uses: [Purpose; 3],
}

const CONFIRMED: Evidence = Evidence::Confirmation {
    channel: Channel::TextMessage,
    contact: Contact::Personal { unchanged_s: 400 * DAY, confirmed_ago_s: 30 * DAY },
    code_from_call: true,
    reached_contact: true,
    same_number: false,
};

fn person(who: usize) -> PersonId {
    PersonId::new(["per_john", "per_jane"][who])
}

fn conversation(call: usize) -> ConversationId {
    ConversationId::new(["call-1", "call-2"][call])
}

impl Library {
    fn new(setting: Setting) -> Self {
        let uses: [Purpose; 3] =
            ["record", "transcribe", "train"].map(|name| name.parse().expect("a purpose"));
        let mut rules = BTreeMap::new();
        for (one, purpose) in USES.iter().zip(&uses) {
            let mut rule = PurposeRule::new(About::Participant);
            rule.parties = setting.parties;
            if setting.is_strict {
                rule.level = Level::ContactConfirmed;
            }
            rule.from = (*one == Use::Transcribe).then(|| uses[0].clone());
            rules.insert(purpose.clone(), rule);
        }
        let rules = Rules::new(1, rules).expect("good rules");
        let calls = [0, 1].map(|call| {
            let began = Time::from_unix(BEGAN[call]);
            let line = |who: usize| {
                let is_sure = who == 1 || setting.is_sure;
                let evidence = if is_sure { CONFIRMED } else { Evidence::Claim };
                Party::new(PartyKind::Human, began).taken_for(person(who), vec![evidence])
            };
            Conversation::new(conversation(call), began, vec![line(0), line(1)])
        });
        Self { setting, rules, calls, uses }
    }

    /// The number of what the answer in this place says about this use.
    fn number(&self, at: usize, what: Use) -> u64 {
        let place = what as usize;
        let place = if self.setting.is_backwards { USES.len() - place } else { place + 1 };
        (at * USES.len() + place) as u64
    }

    /// The records that the server files for this answer.
    fn file(&self, at: usize, said: &Said, records: &mut Vec<Record>) {
        let time = self.setting.time(at);
        let mut uses = USES;
        if self.setting.is_backwards {
            uses.reverse();
        }
        for what in uses.iter().filter(|one| said.is_about(**one)) {
            let answer = match said.word.left(*what, time) {
                None => Answer::Refused,
                Some(left) => Answer::Given {
                    detail: if left.is_for_all_of_it { Detail::Full } else { Detail::Summary },
                    from: Time::from_unix(time),
                    until: Time::from_unix(left.until),
                },
            };
            let subject = if said.is_for_all_calls {
                let scope = Scope::Since(Time::from_unix(BEGAN[said.call]));
                Subject::Person { person: person(said.who), scope }
            } else {
                Subject::Participant { conversation: conversation(said.call), party: said.who }
            };
            let purpose = self.uses[*what as usize].clone();
            let mut record = Record::new(self.number(at, *what), subject, purpose, answer);
            record.recipient = said.to.map(Recipient::new);
            record.given_in = Some(AnswerId::new(format!("answer-{at}")));
            if self.setting.is_strict && !said.word.is_weak() {
                record.evidence = vec![CONFIRMED];
            }
            // One of the same kind takes the place of the last one.
            let is_same = |other: &&Record| {
                matches!((other.answer, answer), (Answer::Given { .. }, Answer::Given { .. }))
                    && other.subject == record.subject
                    && (&other.purpose, &other.recipient) == (&record.purpose, &record.recipient)
            };
            let replaced = records.iter().rev().find(is_same).map(|other| other.number);
            record.replaces = replaced;
            record.disputed = said.word == Word::Disputed;
            records.push(record);
        }
    }

    /// All records, as the server reads them for a question about this use.
    fn records(&self, said: &[Said], asked: Use) -> Vec<Record> {
        let mut records = Vec::new();
        said.iter().enumerate().for_each(|(at, one)| self.file(at, one, &mut records));
        if self.setting.is_unsure {
            self.put_in_doubt(said, asked, &mut records);
        }
        records
    }

    /// Of a no and each yes in doubt with it, the no wins, and what the yes is less for counts too.
    /// Of two yeses in doubt, that for less.
    fn put_in_doubt(&self, said: &[Said], asked: Use, records: &mut [Record]) {
        let place = |at: usize, what: Use| {
            let number = self.number(at, what);
            move |one: &Record| one.number == number && one.answer != Answer::Refused
        };
        let mut noes = Vec::new();
        for (at, one) in said.iter().enumerate() {
            for what in USES.into_iter().filter(|what| one.is_about(*what)) {
                let doubts = |what: Use| {
                    let later = (at + 1..said.len())
                        .filter(move |later| self.setting.is_in_doubt(one, &said[*later], what));
                    later.map(move |later| (later, what))
                };
                let last = |doubts: &mut dyn Iterator<Item = (usize, Use)>| {
                    doubts.map(|(later, what)| self.number(later, what)).max()
                };
                if one.says_yes(what) {
                    let until = last(&mut doubts(what));
                    let less = records.iter_mut().find(|one| place(at, what)(one));
                    let less = less.expect("filed");
                    less.limits_until = less.limits_until.max(until);
                    continue;
                }
                let own = self.number(at, what);
                let until = last(&mut doubts(what).chain(doubts(asked))).unwrap_or(own);
                noes.push((own, until));
                let is_after = |yes: &usize| self.setting.is_after(*yes, at, what, said);
                for yes in (0..said.len()).filter(is_after) {
                    let less = records.iter_mut().find(|one| place(yes, what)(one));
                    let less = less.expect("filed");
                    // Its own number counts if it is higher.
                    if less.number < until {
                        less.limits_until = less.limits_until.max(Some(until));
                    }
                }
            }
        }
        // Only now, as another record has this number already.
        for (own, until) in noes {
            let is_it = |one: &&mut Record| one.number == own && one.answer == Answer::Refused;
            records.iter_mut().find(is_it).expect("filed").number = until;
        }
    }

    fn is_allowed(&self, asked: &Asked, answers: usize, records: &[Record]) -> bool {
        let recipient = asked.to.map(Recipient::new);
        let mut question = Question::new(&self.uses[asked.what as usize], &self.calls[asked.call]);
        question.recipient = recipient.as_ref();
        question.detail = if asked.is_for_all_of_it { Detail::Full } else { Detail::Summary };
        let now = Time::from_unix(self.setting.now(asked, answers));
        may_i(&self.rules, &question, records, now).is_yes()
    }

    fn is_right(&self, asked: &Asked, said: &[Said]) -> bool {
        self.is_allowed(asked, said.len(), &self.records(said, asked.what))
            == is_meant(self.setting, asked, said)
    }
}

/// What is tried.
#[derive(Clone, Copy)]
struct Tried {
    /// How many people say something.
    people: usize,
    words: &'static [Word],
    calls: usize,
    recipients: &'static [Option<&'static str>],
    /// Each with whether it is said for both.
    uses: &'static [(Use, bool)],
    length: usize,
    is_strict: bool,
    apart: u64,
    seconds: &'static [u8],
    is_backwards: bool,
}

impl Tried {
    fn answers(&self) -> Vec<Said> {
        let mut answers = Vec::new();
        for who in 0..self.people {
            for call in 0..self.calls {
                for word in self.words.iter().copied() {
                    for is_for_all_calls in [false, true] {
                        for (what, is_for_both) in self.uses.iter().copied() {
                            let is_of_both =
                                matches!(word, Word::OnlyTheTranscript | Word::OnlyTheRecording);
                            if is_of_both && !is_for_both {
                                continue;
                            }
                            for to in self.recipients.iter().copied() {
                                answers.extend(self.seconds.iter().map(|second| Said {
                                    who,
                                    call,
                                    word,
                                    is_for_all_calls,
                                    what,
                                    is_for_both,
                                    to,
                                    second: *second,
                                }));
                            }
                        }
                    }
                }
            }
        }
        answers
    }

    fn questions(&self) -> Vec<Asked> {
        let is_said = |what: &Use| {
            self.uses
                .iter()
                .any(|(one, is_both)| one == what || (*is_both && *what == Use::Transcribe))
        };
        let mut questions = Vec::new();
        for call in 0..self.calls {
            for what in USES.into_iter().filter(is_said) {
                for is_for_all_of_it in [true, false] {
                    for to in self.recipients.iter().copied() {
                        questions.extend([false, true].map(|is_a_day_later| Asked {
                            call,
                            what,
                            is_for_all_of_it,
                            to,
                            is_a_day_later,
                        }));
                    }
                }
            }
        }
        questions
    }
}

/// Each shortest sequence for which the library says something else than is meant, and how many
/// questions there were.
fn differences(tried: &Tried, setting: Setting) -> (Vec<(Vec<Said>, Asked, bool)>, u64) {
    let library = Library::new(setting);
    let (answers, questions) = (tried.answers(), tried.questions());
    let (mut found, mut count) = (Vec::new(), 0);
    // The places of the answers of this sequence, like the digits of a number.
    for length in 0..=tried.length {
        let mut places = vec![0; length];
        'sequences: loop {
            let said: Vec<Said> = places.iter().map(|at: &usize| answers[*at]).collect();
            // If both are surely who they are, it is the same with the two exchanged.
            if !setting.is_sure || said.first().is_none_or(|one| one.who == 0) {
                let mut records = (Use::Record, library.records(&said, Use::Record));
                for asked in &questions {
                    count += 1;
                    if setting.is_unsure && records.0 != asked.what {
                        records = (asked.what, library.records(&said, asked.what));
                    }
                    let is_allowed = library.is_allowed(asked, said.len(), &records.1);
                    if is_allowed == is_meant(setting, asked, &said) {
                        continue;
                    }
                    let is_shortest = (0..said.len()).all(|left_out| {
                        let mut fewer = said.clone();
                        fewer.remove(left_out);
                        library.is_right(asked, &fewer)
                    });
                    if is_shortest {
                        found.push((said.clone(), *asked, is_allowed));
                    }
                }
            }
            for place in places.iter_mut().rev() {
                *place += 1;
                if *place < answers.len() {
                    continue 'sequences;
                }
                *place = 0;
            }
            break;
        }
    }
    (found, count)
}

#[expect(clippy::disallowed_methods, reason = "only the library may not read the environment")]
#[test]
fn each_short_sequence_of_answers_means_what_the_last_one_says() {
    let length = std::env::var("CONSENT_LENGTH").ok().and_then(|text| text.parse().ok());
    let length = length.unwrap_or(2);
    let of_source: &[_] = &[(Use::Record, false), (Use::Record, true), (Use::Transcribe, false)];
    let alone: &[_] = &[(Use::Record, false)];
    let beside: &[_] = &[(Use::Record, false), (Use::Train, false)];
    let words: &[_] = &[Word::No, Word::Summary, Word::All, Word::Day];
    let disputed: &[_] = &[Word::No, Word::Summary, Word::All, Word::Disputed];
    let in_one: &[_] =
        &[Word::No, Word::Summary, Word::All, Word::OnlyTheTranscript, Word::OnlyTheRecording];
    let in_one_and_a_day: &[_] = &[
        Word::No,
        Word::Summary,
        Word::All,
        Word::Day,
        Word::OnlyTheTranscript,
        Word::OnlyTheRecording,
    ];
    let weak: &[_] =
        &[Word::No, Word::Summary, Word::All, Word::WeakSummary, Word::WeakAll, Word::WeakDay];
    let two: &[_] = &[None, Some("acme")];
    let three: &[_] = &[None, Some("acme"), Some("globex")];
    let short = length.min(3);
    // The first and the last of them are more than ten seconds apart.
    let seconds: &[_] = &[0, 8, 16];
    let source = Tried {
        people: 2,
        words,
        calls: 1,
        recipients: &[None],
        uses: of_source,
        length,
        is_strict: false,
        apart: 60,
        seconds: &[0],
        is_backwards: false,
    };
    let of_one = Tried { people: 1, words: in_one_and_a_day, seconds, ..source };
    let of_one_and_recipients = Tried { words: in_one, recipients: two, length: short, ..of_one };
    let runs = [
        ("source", source),
        ("recipients", Tried { recipients: two, uses: alone, ..source }),
        ("source and recipients", Tried { recipients: two, length: short, ..source }),
        ("two calls", Tried { calls: 2, uses: alone, ..source }),
        ("beside", Tried { uses: beside, length: short, ..source }),
        ("three recipients", Tried { recipients: three, uses: alone, length: short, ..source }),
        ("a dispute", Tried { words: disputed, length: short, ..source }),
        (
            "a dispute and recipients",
            Tried { words: disputed, recipients: two, uses: alone, length: short, ..source },
        ),
        ("in one answer", Tried { words: in_one, length: short, ..source }),
        ("too weak", Tried { words: weak, length: short, is_strict: true, ..source }),
        ("two days apart", Tried { length: short, apart: 2 * DAY, ..source }),
        (
            "two days apart and recipients",
            Tried { recipients: two, uses: alone, length: short, apart: 2 * DAY, ..source },
        ),
        ("in either order", Tried { words: in_one, length: short, seconds, ..source }),
        ("in either order, one person", of_one),
        ("in either order, backwards", Tried { is_backwards: true, ..of_one }),
        ("in either order and recipients", of_one_and_recipients),
        (
            "in either order and recipients, backwards",
            Tried { is_backwards: true, ..of_one_and_recipients },
        ),
        (
            "in one answer, backwards",
            Tried { words: in_one, length: short, is_backwards: true, ..source },
        ),
    ];
    let mut all = 0;
    for (name, tried) in runs {
        for parties in [Parties::All, Parties::One] {
            // One person alone is never all of them.
            if tried.people == 1 && parties == Parties::All {
                continue;
            }
            for is_sure in [true, false] {
                let (is_strict, apart) = (tried.is_strict, tried.apart);
                let (is_unsure, is_backwards) = (tried.seconds.len() > 1, tried.is_backwards);
                let setting =
                    Setting { parties, is_sure, is_strict, apart, is_unsure, is_backwards };
                let (mut found, count) = differences(&tried, setting);
                eprintln!("{name}, {setting:?}: {count} questions, {} wrong", found.len());
                // A yes too many comes first.
                found.sort_by_key(|(said, _, is_allowed)| (!is_allowed, said.len()));
                for (said, asked, is_allowed) in &found {
                    eprintln!(
                        "DIFF|{name}|{parties:?}|sure {is_sure}|{is_allowed}|{asked:?}|{said:?}"
                    );
                }
                all += found.len();
            }
        }
    }
    assert_eq!(all, 0, "the library says something else than is meant");
}

/// One person says this in one call, where one yes is enough, and the question is for all of the
/// transcript: an hour after the last answer, and a day after that.
#[test]
fn what_is_said_about_the_recording_counts_for_the_transcript() {
    use Use::{Record as Sound, Transcribe as Text};
    use Word::{All, Day, No, OnlyTheTranscript, Summary, WeakAll, WeakDay, WeakSummary};
    let minute = Setting {
        parties: Parties::One,
        is_sure: true,
        is_strict: false,
        apart: 60,
        is_unsure: false,
        is_backwards: false,
    };
    let strict = Setting { is_strict: true, ..minute };
    let days = Setting { apart: 2 * DAY, ..minute };
    let acme = Some("acme");
    let by = |who, word, what, to| Said {
        who,
        call: 0,
        word,
        is_for_all_calls: false,
        what,
        is_for_both: word == OnlyTheTranscript,
        to,
        second: 0,
    };
    let john = |word, what, to| by(0, word, what, to);
    let of_jane = by(1, All, Text, None);
    let for_all_calls = |one| Said { is_for_all_calls: true, ..one };
    let cases = [
        (
            "the earlier one",
            minute,
            vec![john(Summary, Sound, None), john(All, Text, None)],
            None,
            0,
        ),
        ("the later one", minute, vec![john(All, Text, None), john(Summary, Sound, None)], None, 0),
        ("in one answer the no wins", minute, vec![john(OnlyTheTranscript, Sound, None)], None, 0),
        ("in two it does not", minute, vec![john(No, Sound, None), john(All, Text, None)], None, 2),
        ("over by then", days, vec![john(Day, Sound, None), john(All, Text, None)], None, 2),
        ("over since then", days, vec![john(All, Text, None), john(Day, Sound, None)], None, 1),
        ("an end for each", days, vec![john(All, Text, acme), john(Day, Sound, None)], acme, 1),
        (
            "it is for Acme",
            minute,
            vec![john(Summary, Sound, acme), john(All, Text, None)],
            None,
            0,
        ),
        (
            "nothing is taken back for Acme",
            minute,
            vec![john(Summary, Sound, acme), john(All, Sound, None), john(All, Text, acme)],
            acme,
            0,
        ),
        (
            "of the same kind it is",
            minute,
            vec![john(Summary, Sound, None), john(All, Sound, None), john(All, Text, acme)],
            acme,
            2,
        ),
        (
            "the name is a claim",
            Setting { is_sure: false, ..minute },
            vec![for_all_calls(john(Summary, Sound, None)), john(All, Text, None)],
            None,
            0,
        ),
        ("too weak", strict, vec![john(WeakSummary, Sound, None), john(All, Text, None)], None, 0),
        (
            "too weak to take it back",
            strict,
            vec![john(Summary, Sound, None), john(WeakAll, Sound, None), john(All, Text, None)],
            None,
            0,
        ),
        ("weak, a day", strict, vec![john(WeakDay, Sound, None), john(All, Text, None)], None, 1),
        (
            "the no is still there for the whole",
            minute,
            vec![of_jane, john(No, Sound, None), john(All, Text, None), john(Summary, Sound, None)],
            None,
            0,
        ),
    ];
    let mut wrong = Vec::new();
    for (name, setting, said, to, yeses) in cases {
        let library = Library::new(setting);
        for (at, is_a_day_later) in [false, true].into_iter().enumerate() {
            let asked = Asked { call: 0, what: Text, is_for_all_of_it: true, to, is_a_day_later };
            assert_eq!(is_meant(setting, &asked, &said), at < yeses, "{name}, {asked:?}");
            if !library.is_right(&asked, &said) {
                wrong.push((name, is_a_day_later));
            }
        }
    }
    assert!(wrong.is_empty(), "the library says something else than is meant: {wrong:?}");
}
