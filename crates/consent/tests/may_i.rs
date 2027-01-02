// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The decision, rule by rule. docs/spec.md names these tests.

use std::collections::BTreeMap;
use std::slice::from_ref;

use consent::{
    About, Answer, AnswerId, Attestation, Channel, Code, Contact, Conversation, ConversationId,
    Decision, Detail, Evidence, Level, Parties, Party, PartyKind, PersonId, Purpose, PurposeRule,
    Question, Recipient, Record, Rules, Scope, Subject, Time, may_i,
};

const NOW: u64 = 1_800_000_000;
const DAY: u64 = 86_400;

const HIS: Contact = Contact::Personal { unchanged_s: 400 * DAY, confirmed_ago_s: 30 * DAY };
/// John's phone was shown the request, and sent back its word and the code of
/// the call.
const CONFIRMED: Evidence = by_text(HIS, true, true);
/// The call came from the number on John's file, signed with A.
const FROM_HIS_NUMBER: Evidence =
    Evidence::SignedNumber { attestation: Attestation::Full, checks_passed: true, contact: HIS };

const fn by_text(contact: Contact, code_from_call: bool, reached_contact: bool) -> Evidence {
    Evidence::Confirmation {
        channel: Channel::TextMessage,
        contact,
        code_from_call,
        reached_contact,
        same_number: false,
    }
}

fn purpose(name: &str) -> Purpose {
    name.parse().expect("a good purpose")
}

fn john() -> PersonId {
    PersonId::new("per_john")
}

fn this_call() -> ConversationId {
    ConversationId::new("call-1")
}

/// `record` is about the line, `share` about the person.
fn rules_with(change: impl Fn(&mut PurposeRule)) -> Rules {
    let mut record = PurposeRule::new(About::Participant);
    let mut share = PurposeRule::new(About::Person);
    change(&mut record);
    change(&mut share);
    share.allow_weak = true;
    let purposes = BTreeMap::from([(purpose("record"), record), (purpose("share"), share)]);
    Rules::new(7, purposes).expect("good rules")
}

fn rules() -> Rules {
    rules_with(|_| ())
}

fn call(parties: Vec<Party>) -> Conversation {
    Conversation::new(this_call(), Time::from_unix(NOW - 60), parties)
}

fn somebody() -> Party {
    Party::new(PartyKind::Human, Time::from_unix(NOW - 60))
}

/// Somebody who is taken for John because of `evidence`.
fn as_john(evidence: Evidence) -> Party {
    somebody().taken_for(john(), vec![evidence])
}

fn given() -> Answer {
    Answer::Given {
        detail: Detail::Full,
        from: Time::from_unix(NOW - 30),
        until: Time::from_unix(NOW + 365 * DAY),
    }
}

/// An answer on one line of this call.
fn line(number: u64, party: usize, name: &str, answer: Answer) -> Record {
    let subject = Subject::Participant { conversation: this_call(), party };
    Record::new(number, subject, purpose(name), answer)
}

/// An answer of John for all his calls since last year.
fn of_john(number: u64, name: &str, answer: Answer, evidence: Evidence) -> Record {
    let scope = Scope::Since(Time::from_unix(NOW - 365 * DAY));
    let mut record =
        Record::new(number, Subject::Person { person: john(), scope }, purpose(name), answer);
    record.evidence = vec![evidence];
    record
}

fn ask(rules: &Rules, name: &str, call: &Conversation, records: &[Record]) -> Decision {
    may_i(rules, &Question::new(&purpose(name), call), records, Time::from_unix(NOW))
}

/// The reasons, the main one first.
fn codes(decision: &Decision) -> Vec<Code> {
    match decision {
        Decision::Yes(_) => Vec::new(),
        Decision::No(no) => no.reasons.iter().map(|reason| reason.code).collect(),
    }
}

fn too_low(has: Level) -> Vec<Code> {
    vec![Code::LevelTooLow { has, needs: Level::ContactConfirmed }]
}

#[test]
fn an_empty_store_says_no_to_everything() {
    let call = call(vec![as_john(CONFIRMED)]);
    assert_eq!(codes(&ask(&rules(), "record", &call, &[])), [Code::NoRecord]);
    assert_eq!(codes(&ask(&rules(), "share", &call, &[])), [Code::NoRecord]);
    let none = Rules::new(1, BTreeMap::new()).expect("good rules");
    let yes = line(1, 0, "record", given());
    assert_eq!(codes(&ask(&none, "record", &call, &[yes])), [Code::PurposeNotConfigured]);
}

#[test]
fn everybody_has_to_be_known_and_one_has_to_be_a_person() {
    let yes = line(1, 0, "record", given());
    let machine = Party::new(PartyKind::Machine, Time::from_unix(NOW - 60));
    let unknown = Party::new(PartyKind::Unknown, Time::from_unix(NOW - 60));
    for parties in [vec![], vec![machine.clone()], vec![somebody(), unknown]] {
        let answer = ask(&rules(), "record", &call(parties), std::slice::from_ref(&yes));
        assert_eq!(codes(&answer), [Code::PartiesNotKnown]);
    }
    // A program needs no consent.
    assert!(ask(&rules(), "record", &call(vec![somebody(), machine]), &[yes]).is_yes());
}

// Jane says "I am John" and agrees to everything.

#[test]
fn jane_can_agree_for_the_line_she_is_on() {
    let jane = call(vec![as_john(Evidence::Claim)]);
    let answer = ask(&rules(), "record", &jane, &[line(1, 0, "record", given())]);
    let Decision::Yes(yes) = answer else { panic!("{answer:?}") };
    assert_eq!((yes.rules, yes.max_age_s), (7, 60));
    assert_eq!((yes.basis[0].party, yes.basis[0].record), (0, 1));
    assert_eq!((yes.basis[0].level, yes.basis[0].method), (Level::Claimed, "claim"));
}

#[test]
fn a_yes_of_the_line_is_no_yes_of_the_person() {
    let jane = call(vec![as_john(Evidence::Claim)]);
    let mut yes = line(1, 0, "share", given());
    yes.evidence = vec![CONFIRMED];
    assert_eq!(codes(&ask(&rules(), "share", &jane, &[yes])), [Code::NoRecord]);
    let nobody = call(vec![somebody()]);
    assert_eq!(codes(&ask(&rules(), "share", &nobody, &[])), [Code::NoPerson]);
}

#[test]
fn jane_cannot_agree_for_john_without_his_phone() {
    let jane = call(vec![as_john(Evidence::Claim)]);
    for (evidence, level) in [
        (Evidence::Claim, Level::Claimed),
        (FROM_HIS_NUMBER, Level::NumberAttested),
        // A number that she gave during the call.
        (by_text(Contact::NotOnFile, true, true), Level::Claimed),
        // The telephone of the household that both live in.
        (by_text(Contact::Shared, true, true), Level::Claimed),
        // John agreed by habit, without the code of her call.
        (by_text(HIS, false, true), Level::Claimed),
        // She sent the code herself, with his number as a false sender.
        (by_text(HIS, true, false), Level::Claimed),
    ] {
        let yes = for_this_call(of_john(1, "share", given(), evidence));
        assert_eq!(codes(&ask(&rules(), "share", &jane, &[yes])), too_low(level), "{evidence:?}");
    }
}

/// The same answer, for this call alone.
fn for_this_call(mut record: Record) -> Record {
    record.subject = Subject::Person { person: john(), scope: Scope::One(this_call()) };
    record
}

#[test]
fn a_confirmation_counts_for_what_was_shown_and_for_nothing_else() {
    // Nothing but the confirmation speaks for John being in the call.
    let mut john = call(vec![as_john(Evidence::Claim)]);
    let mut yes = for_this_call(of_john(1, "share", given(), CONFIRMED));
    let (acme, other) = (Recipient::new("acme"), Recipient::new("other"));
    yes.recipient = Some(acme.clone());
    let records = [yes];
    let ask = |purpose_name, call: &Conversation, recipient| {
        let purpose = purpose(purpose_name);
        let mut question = Question::new(&purpose, call);
        question.recipient = recipient;
        codes(&may_i(&rules(), &question, &records, Time::from_unix(NOW)))
    };
    assert_eq!(ask("share", &john, Some(&acme)), []);
    assert_eq!(ask("share", &john, Some(&other)), [Code::NotCovered]);
    assert_eq!(ask("record", &john, None), [Code::NoRecord]);
    john.id = ConversationId::new("call-2");
    assert_eq!(ask("share", &john, Some(&acme)), [Code::NotCovered]);
}

#[test]
fn jane_cannot_use_the_yes_that_john_gave_earlier() {
    let johns_own = of_john(1, "share", given(), CONFIRMED);
    for evidence in [Evidence::Claim, FROM_HIS_NUMBER] {
        let jane = call(vec![as_john(evidence)]);
        let answer = ask(&rules(), "share", &jane, std::slice::from_ref(&johns_own));
        assert_eq!(codes(&answer), [Code::NotLinked]);
    }
    let john = call(vec![as_john(CONFIRMED)]);
    let answer = ask(&rules(), "share", &john, &[johns_own]);
    let Decision::Yes(yes) = answer else { panic!("{answer:?}") };
    assert_eq!(
        (yes.basis[0].level, yes.basis[0].method),
        (Level::ContactConfirmed, "text-message")
    );
}

#[test]
fn a_standing_yes_to_record_counts_only_for_a_line_that_is_surely_theirs() {
    let standing = of_john(1, "record", given(), CONFIRMED);
    for (evidence, expected) in [
        (Evidence::Claim, vec![Code::NoRecord]),
        (FROM_HIS_NUMBER, vec![Code::NoRecord]),
        (CONFIRMED, vec![]),
        (Evidence::StaffLogin, vec![]),
    ] {
        let call = call(vec![as_john(evidence)]);
        let answer = ask(&rules(), "record", &call, std::slice::from_ref(&standing));
        assert_eq!(codes(&answer), expected, "{evidence:?}");
    }
}

#[test]
fn an_unlinked_standing_yes_does_not_hide_one_for_this_call() {
    let jane_or_john = call(vec![as_john(Evidence::Claim)]);
    let confirmed = for_this_call(of_john(1, "share", given(), CONFIRMED));
    let standing = of_john(2, "share", given(), CONFIRMED);
    assert!(ask(&rules(), "share", &jane_or_john, &[confirmed, standing]).is_yes());
}

#[test]
fn a_rule_can_refuse_the_number_that_is_calling() {
    let same_number = Evidence::Confirmation {
        channel: Channel::TextMessage,
        contact: HIS,
        code_from_call: true,
        reached_contact: true,
        same_number: true,
    };
    let call = call(vec![as_john(Evidence::Claim)]);
    let yes = for_this_call(of_john(1, "share", given(), same_number));
    let answer = ask(&rules(), "share", &call, std::slice::from_ref(&yes));
    let Decision::Yes(good) = answer else { panic!("{answer:?}") };
    assert_eq!(good.basis[0].method, "same-number");
    let strict = rules_with(|rule| rule.refuse_same_number = true);
    assert_eq!(codes(&ask(&strict, "share", &call, &[yes])), too_low(Level::Claimed));
}

#[test]
fn a_rule_with_a_lower_level_lets_jane_through() {
    // It needs `allow_weak`, and `Rules::weak` names the purpose.
    let weak = rules_with(|rule| rule.level = Level::Claimed);
    let jane = call(vec![as_john(Evidence::Claim)]);
    let yes = of_john(1, "share", given(), Evidence::Claim);
    assert!(ask(&weak, "share", &jane, &[yes]).is_yes());
    assert_eq!(weak.weak().map(Purpose::as_str).collect::<Vec<_>>(), ["share"]);
}

#[test]
fn a_higher_level_in_the_rules_holds_for_old_records_too() {
    let john = call(vec![as_john(FROM_HIS_NUMBER)]);
    let yes = for_this_call(of_john(1, "share", given(), FROM_HIS_NUMBER));
    let before = rules_with(|rule| rule.level = Level::Claimed);
    assert!(ask(&before, "share", &john, std::slice::from_ref(&yes)).is_yes());
    assert_eq!(codes(&ask(&rules(), "share", &john, &[yes])), too_low(Level::NumberAttested));
}

// Stopping is cheap.

#[test]
fn a_stop_needs_no_level_and_a_new_yes_ends_it() {
    let john = call(vec![as_john(CONFIRMED)]);
    let yes = of_john(1, "share", given(), CONFIRMED);
    let again = of_john(3, "share", given(), CONFIRMED);
    for (answer, code) in [(Answer::Refused, Code::Refused), (Answer::Withdrawn, Code::Withdrawn)] {
        let of_person = of_john(2, "share", answer, Evidence::Claim);
        // Whoever is on the line says it, under whatever name.
        let of_line = line(2, 0, "share", answer);
        for stop in [of_person, of_line] {
            let mut records = vec![yes.clone(), stop];
            assert_eq!(codes(&ask(&rules(), "share", &john, &records)), [code]);
            records.push(again.clone());
            assert!(ask(&rules(), "share", &john, &records).is_yes());
            // The order in the list does not matter.
            records.reverse();
            assert!(ask(&rules(), "share", &john, &records).is_yes());
        }
    }
}

#[test]
fn a_no_with_the_number_of_a_yes_was_said_again_after_it() {
    let john = call(vec![as_john(CONFIRMED)]);
    let yes = of_john(2, "share", given(), CONFIRMED);
    let mut records = vec![yes, line(2, 0, "share", Answer::Refused)];
    assert_eq!(codes(&ask(&rules(), "share", &john, &records)), [Code::Refused]);
    records.push(of_john(3, "share", given(), CONFIRMED));
    assert!(ask(&rules(), "share", &john, &records).is_yes());
}

#[test]
fn a_dispute_stops_until_it_is_closed_even_after_a_new_yes() {
    let john = call(vec![as_john(CONFIRMED)]);
    let mut first = of_john(1, "share", given(), CONFIRMED);
    first.disputed = true;
    let second = of_john(2, "share", given(), CONFIRMED);
    let mut records = [first, second];
    assert_eq!(codes(&ask(&rules(), "share", &john, &records)), [Code::Disputed]);
    records[0].disputed = false;
    assert!(ask(&rules(), "share", &john, &records).is_yes());
}

#[test]
fn a_no_reaches_further_than_a_yes() {
    let john = call(vec![as_john(CONFIRMED)]);
    let (acme, other) = (Recipient::new("acme"), Recipient::new("other"));
    let share = purpose("share");
    let ask = |records: &[Record], recipient| {
        let mut question = Question::new(&share, &john);
        question.recipient = recipient;
        codes(&may_i(&rules(), &question, records, Time::from_unix(NOW)))
    };
    let mut to_acme = of_john(1, "share", given(), CONFIRMED);
    to_acme.recipient = Some(acme.clone());
    let to_nobody_named = of_john(2, "share", given(), CONFIRMED);
    let yeses = [to_acme.clone(), to_nobody_named.clone()];
    assert_eq!(ask(&yeses, Some(&acme)), []);
    assert_eq!(ask(&yeses, None), []);
    // A yes for one recipient, or for none, is no yes for another.
    assert_eq!(ask(&yeses, Some(&other)), [Code::NotCovered]);

    let mut no_acme = of_john(3, "share", Answer::Withdrawn, Evidence::Claim);
    no_acme.recipient = Some(acme.clone());
    let records = [to_acme.clone(), to_nobody_named, no_acme];
    assert_eq!(ask(&records, Some(&acme)), [Code::Withdrawn]);
    // Nobody said to whom, so it could be acme.
    assert_eq!(ask(&records, None), [Code::Withdrawn]);
    let no_to_all = of_john(4, "share", Answer::Withdrawn, Evidence::Claim);
    assert_eq!(ask(&[to_acme, no_to_all], Some(&acme)), [Code::Withdrawn]);
}

// What a yes covers.

#[test]
fn a_yes_of_a_line_is_for_its_own_conversation() {
    let mut other_call = call(vec![somebody()]);
    other_call.id = ConversationId::new("call-2");
    let yes = line(1, 0, "record", given());
    assert_eq!(codes(&ask(&rules(), "record", &other_call, &[yes])), [Code::NoRecord]);
}

#[test]
fn a_yes_of_a_person_covers_its_conversations_only() {
    let john = call(vec![as_john(CONFIRMED)]);
    let began = john.began.unix();
    for (scope, expected) in [
        (Scope::Since(Time::from_unix(began)), vec![]),
        (Scope::Since(Time::from_unix(began + 1)), vec![Code::NotCovered]),
        (Scope::One(this_call()), vec![]),
        (Scope::One(ConversationId::new("call-2")), vec![Code::NotCovered]),
    ] {
        let mut yes = of_john(1, "share", given(), CONFIRMED);
        yes.subject = Subject::Person { person: self::john(), scope: scope.clone() };
        assert_eq!(codes(&ask(&rules(), "share", &john, &[yes])), expected, "{scope:?}");
    }
}

#[test]
fn a_yes_to_a_summary_is_no_yes_to_all_and_takes_its_place() {
    let john = call(vec![as_john(CONFIRMED)]);
    let share = purpose("share");
    let summary = Answer::Given {
        detail: Detail::Summary,
        from: Time::from_unix(NOW - 30),
        until: Time::from_unix(NOW + DAY),
    };
    let to_all = of_john(1, "share", given(), CONFIRMED);
    let mut to_summary = of_john(2, "share", summary, CONFIRMED);
    to_summary.replaces = Some(1);
    let records = [to_all, to_summary];
    let mut question = Question::new(&share, &john);
    let now = Time::from_unix(NOW);
    assert_eq!(codes(&may_i(&rules(), &question, &records, now)), [Code::NotCovered]);
    question.detail = Detail::Summary;
    assert!(may_i(&rules(), &question, &records, now).is_yes());
}

#[test]
fn a_yes_holds_from_its_beginning_until_just_before_its_end() {
    let call = call(vec![somebody()]);
    for (from, until, expected) in [
        (NOW, NOW + 1, vec![]),
        (NOW + 1, NOW + 2, vec![Code::NotYetValid]),
        (NOW - 1, NOW, vec![Code::Expired]),
    ] {
        let answer = Answer::Given {
            detail: Detail::Full,
            from: Time::from_unix(from),
            until: Time::from_unix(until),
        };
        let yes = line(1, 0, "record", answer);
        assert_eq!(codes(&ask(&rules(), "record", &call, &[yes])), expected, "{from} {until}");
    }
}

#[test]
fn an_answer_does_not_outlive_the_yes_it_rests_on() {
    let call = call(vec![somebody()]);
    for (left, expected) in [(10, 10), (60, 60), (61, 60)] {
        let answer = Answer::Given {
            detail: Detail::Full,
            from: Time::from_unix(NOW),
            until: Time::from_unix(NOW + left),
        };
        let decision = ask(&rules(), "record", &call, &[line(1, 0, "record", answer)]);
        let Decision::Yes(yes) = decision else { panic!("{decision:?}") };
        assert_eq!(yes.max_age_s, expected);
    }
}

#[test]
fn an_answer_says_from_when_on_everybody_had_agreed() {
    let from = |seconds| Answer::Given {
        detail: Detail::Full,
        from: Time::from_unix(seconds),
        until: Time::from_unix(NOW + DAY),
    };
    let since = |second_joined, first_yes, second_yes| {
        let mut second = somebody();
        second.joined = Time::from_unix(second_joined);
        let call = call(vec![somebody(), second]);
        let records =
            [line(1, 0, "record", from(first_yes)), line(2, 1, "record", from(second_yes))];
        let decision = ask(&rules(), "record", &call, &records);
        let Decision::Yes(yes) = decision else { panic!("{decision:?}") };
        yes.agreed_since.unix()
    };
    assert_eq!(since(NOW - 60, NOW - 50, NOW - 40), NOW - 40);
    assert_eq!(since(NOW - 60, NOW - 30, NOW - 40), NOW - 30);
    // A yes from before the call covers nothing before it, or before joining.
    assert_eq!(since(NOW - 60, NOW - 90, NOW - 90), NOW - 60);
    assert_eq!(since(NOW - 20, NOW - 50, NOW - 90), NOW - 20);
}

/// One yes is enough: who joins later does not have to agree, so nothing begins anew.
#[test]
fn where_one_is_enough_the_consent_counts_from_the_first_yes() {
    let one = rules_with(|rule| rule.parties = Parties::One);
    let yes = |number, party, seconds| {
        let answer = Answer::Given {
            detail: Detail::Full,
            from: Time::from_unix(NOW - seconds),
            until: Time::from_unix(NOW + DAY),
        };
        line(number, party, "record", answer)
    };
    let joined = |seconds| {
        let mut party = somebody();
        party.joined = Time::from_unix(NOW - seconds);
        party
    };
    let since = |second: Party, records: &[Record]| {
        let decision = ask(&one, "record", &call(vec![somebody(), second]), records);
        let Decision::Yes(yes) = decision else { panic!("{decision:?}") };
        NOW - yes.agreed_since.unix()
    };
    // The second one joins and says nothing, or agrees too.
    assert_eq!(since(joined(20), &[yes(1, 0, 50)]), 50);
    assert_eq!(since(joined(20), &[yes(1, 0, 50), yes(2, 1, 10)]), 50);
    // Only the second one agrees, and not before being there.
    assert_eq!(since(joined(20), &[yes(1, 1, 10)]), 10);
    assert_eq!(since(joined(20), &[yes(1, 1, 50)]), 20);
    // A no of anybody was a no for all, until a yes took its place.
    let no = line(2, 1, "record", Answer::Refused);
    assert_eq!(since(joined(55), &[yes(1, 0, 50), no.clone(), yes(3, 1, 10)]), 10);
    // Also if that yes is not good for anything else: here it has ended.
    let ended = Answer::Given {
        detail: Detail::Full,
        from: Time::from_unix(NOW - 10),
        until: Time::from_unix(NOW - 5),
    };
    let ended = line(3, 1, "record", ended);
    assert_eq!(since(joined(55), &[yes(1, 0, 50), no, ended]), 10);
}

// Several people.

#[test]
fn everybody_has_to_agree() {
    let two = call(vec![somebody(), somebody()]);
    let first = line(1, 0, "record", given());
    let second = line(2, 1, "record", given());
    let one_yes = ask(&rules(), "record", &two, std::slice::from_ref(&first));
    let Decision::No(no) = &one_yes else { panic!("{one_yes:?}") };
    assert_eq!((no.reasons.len(), no.reasons[0].party), (1, Some(1)));
    let mut records = vec![first, second];
    assert!(ask(&rules(), "record", &two, &records).is_yes());
    // A third joins.
    let three = call(vec![somebody(), somebody(), somebody()]);
    assert_eq!(codes(&ask(&rules(), "record", &three, &records)), [Code::NoRecord]);
    records.push(line(3, 2, "record", Answer::Refused));
    assert_eq!(codes(&ask(&rules(), "record", &three, &records)), [Code::Refused]);
}

#[test]
fn where_one_is_enough_a_no_of_another_still_counts() {
    let one = rules_with(|rule| rule.parties = Parties::One);
    let two = call(vec![somebody(), somebody()]);
    let yes = line(1, 0, "record", given());
    assert!(ask(&one, "record", &two, std::slice::from_ref(&yes)).is_yes());
    assert_eq!(codes(&ask(&one, "record", &two, &[])), [Code::NoRecord, Code::NoRecord]);
    let no = line(2, 1, "record", Answer::Refused);
    assert_eq!(codes(&ask(&one, "record", &two, &[yes, no])), [Code::Refused]);
}

#[test]
fn a_disputed_party_without_a_record_is_a_no_for_every_purpose() {
    let one = rules_with(|rule| rule.parties = Parties::One);
    let records = [line(1, 0, "record", given()), of_john(2, "share", given(), CONFIRMED)];
    for kind in [PartyKind::Human, PartyKind::Machine] {
        let mut disputed = Party::new(kind, Time::from_unix(NOW - 60));
        let parties = |other: &Party| call(vec![as_john(CONFIRMED), other.clone()]);
        for name in ["record", "share"] {
            assert!(ask(&one, name, &parties(&disputed), &records).is_yes());
        }
        disputed.disputed = true;
        for name in ["record", "share"] {
            for rules in [&one, &rules()] {
                let decision = ask(rules, name, &parties(&disputed), &records);
                assert_eq!(codes(&decision), [Code::Disputed]);
            }
        }
    }
}

#[test]
fn the_reasons_are_in_the_order_of_the_checks() {
    let ended = Answer::Given {
        detail: Detail::Full,
        from: Time::from_unix(NOW - 2),
        until: Time::from_unix(NOW - 1),
    };
    let all = call(vec![as_john(Evidence::Claim), somebody()]);
    let records = [
        for_this_call(of_john(1, "share", ended, Evidence::Claim)),
        line(2, 1, "share", Answer::Refused),
    ];
    let answer = ask(&rules(), "share", &all, &records);
    let mut expected = vec![Code::Refused, Code::Expired];
    expected.extend(too_low(Level::Claimed));
    assert_eq!(codes(&answer), expected);
}

// What is made from something else.

/// `transcribe` is made from `record`, and `analyze` from that. `share` is made from nothing.
fn rules_with_sources(parties: Parties) -> Rules {
    let rule = |source: Option<&str>| {
        let mut rule = PurposeRule::new(About::Participant);
        rule.parties = parties;
        rule.from = source.map(purpose);
        rule
    };
    let purposes = [
        ("record", rule(None)),
        ("transcribe", rule(Some("record"))),
        ("analyze", rule(Some("transcribe"))),
        ("share", rule(None)),
    ];
    let purposes = purposes.into_iter().map(|(name, rule)| (purpose(name), rule));
    Rules::new(1, purposes.collect()).expect("good rules")
}

/// An answer that was given together with all others that have the same word.
fn in_answer(word: &str, mut record: Record) -> Record {
    record.given_in = Some(AnswerId::new(word));
    record
}

/// A yes that began and ends so many seconds from now.
fn given_from(from: i64, until: i64) -> Answer {
    let time = |seconds: i64| Time::from_unix(NOW.checked_add_signed(seconds).expect("a time"));
    Answer::Given { detail: Detail::Full, from: time(from), until: time(until) }
}

#[test]
fn a_no_to_the_source_is_a_no_until_a_yes_in_a_later_answer() {
    let rules = rules_with_sources(Parties::All);
    let call = call(vec![somebody()]);
    let ask = |name, records: &[Record]| codes(&ask(&rules, name, &call, records));
    for (no, code) in
        [(Answer::Refused, Code::SourceRefused), (Answer::Withdrawn, Code::SourceWithdrawn)]
    {
        let yes = |number, word| in_answer(word, line(number, 0, "transcribe", given()));
        let no = |number, word| in_answer(word, line(number, 0, "record", no));
        assert_eq!(ask("transcribe", &[yes(1, "a"), no(2, "b")]), [code]);
        // In one answer the no wins, in whatever order the two were filed.
        assert_eq!(ask("transcribe", &[no(1, "a"), yes(2, "a")]), [code]);
        // The person can still choose the text alone.
        assert_eq!(ask("transcribe", &[no(1, "a"), yes(2, "b")]), []);
        // A new yes to the source is none to what was made from it before.
        let again = in_answer("c", line(3, 0, "record", given()));
        let records = [yes(1, "a"), no(2, "b"), again];
        assert_eq!(ask("record", &records), []);
        assert_eq!(ask("transcribe", &records), [code]);
        // Nobody answered to this one, and it is a no all the same.
        assert_eq!(ask("transcribe", &[no(1, "a")]), [code, Code::NoRecord]);
        // It goes on from source to source, and not to what is made from nothing.
        let analyze = in_answer("a", line(1, 0, "analyze", given()));
        assert_eq!(ask("analyze", &[analyze, no(2, "b")]), [code]);
        let share = in_answer("a", line(1, 0, "share", given()));
        assert_eq!(ask("share", &[share, no(2, "b")]), []);
        // A no to the text is none to the recording.
        let text = in_answer("b", line(2, 0, "transcribe", Answer::Refused));
        assert_eq!(ask("record", &[in_answer("a", line(1, 0, "record", given())), text]), []);
    }
}

#[test]
fn records_that_do_not_name_their_answer_are_a_no_in_doubt() {
    let rules = rules_with_sources(Parties::All);
    let call = call(vec![somebody()]);
    let (no, yes) = (line(1, 0, "record", Answer::Refused), line(2, 0, "transcribe", given()));
    for (no, yes) in [
        (no.clone(), yes.clone()),
        (in_answer("a", no.clone()), yes.clone()),
        (no, in_answer("b", yes)),
    ] {
        let answer = ask(&rules, "transcribe", &call, &[no, yes]);
        assert_eq!(codes(&answer), [Code::SourceRefused]);
    }
}

#[test]
fn what_is_made_from_a_source_is_agreed_while_both_hold() {
    let rules = rules_with_sources(Parties::All);
    let call = call(vec![somebody()]);
    let text = |answer| line(2, 0, "transcribe", answer);
    let since = |records: &[Record]| {
        let decision = ask(&rules, "transcribe", &call, records);
        let Decision::Yes(yes) = decision else { panic!("{decision:?}") };
        let sources: Vec<_> = yes.sources.iter().map(|one| one.record).collect();
        (NOW - yes.agreed_since.unix(), yes.max_age_s, sources)
    };
    // Nobody asked for a recording: a live text needs its own yes only.
    assert_eq!(since(&[text(given_from(-30, 100))]), (30, 60, vec![]));
    let sound = |number, from, until| line(number, 0, "record", given_from(from, until));
    assert_eq!(since(&[sound(1, -50, 100), text(given_from(-30, 100))]), (30, 60, vec![1]));
    assert_eq!(since(&[sound(3, -10, 5), text(given_from(-30, 100))]), (10, 5, vec![3]));
    // It ends with the recording.
    let ended = [sound(1, -50, -1), text(given_from(-30, 100))];
    assert_eq!(codes(&ask(&rules, "transcribe", &call, &ended)), [Code::SourceExpired]);
    // One that was over before is none.
    assert_eq!(since(&[sound(1, -50, -40), text(given_from(-30, 100))]), (30, 60, vec![]));
    // A summary of the sound gives no whole text.
    let mut summary = sound(1, -50, 100);
    if let Answer::Given { detail, .. } = &mut summary.answer {
        *detail = Detail::Summary;
    }
    let answer = ask(&rules, "transcribe", &call, &[summary, text(given_from(-30, 100))]);
    assert_eq!(codes(&answer), [Code::NotCovered]);
    let mut disputed = sound(1, -50, 100);
    disputed.disputed = true;
    let answer = ask(&rules, "transcribe", &call, &[disputed, text(given_from(-30, 100))]);
    assert_eq!(codes(&answer), [Code::SourceDisputed]);
}

/// As for a transcript. What is made from it needs the yes to the recording too, and that to the
/// transcript as little as before.
#[test]
fn a_use_can_need_a_yes_to_its_source() {
    let word = |name: &str| name.parse::<Purpose>().expect("a good word");
    let rules = |parties| {
        let rule = |from: Option<&str>, needs_source| {
            let mut rule = PurposeRule::new(About::Participant);
            (rule.parties, rule.from, rule.needs_source) = (parties, from.map(word), needs_source);
            rule
        };
        let all = [
            (word("record"), rule(None, false)),
            (word("transcribe"), rule(Some("record"), true)),
            (word("analyze"), rule(Some("transcribe"), false)),
        ];
        Rules::new(1, BTreeMap::from(all)).expect("good rules")
    };
    let one = call(vec![somebody()]);
    let said = |number: u64, party, purpose: &str, from, until| {
        in_answer(&number.to_string(), line(number, party, purpose, given_from(from, until)))
    };
    let all = rules(Parties::All);
    for purpose in ["transcribe", "analyze"] {
        let judge = |records: &[Record]| {
            let mut records = records.to_vec();
            records.push(said(5, 0, purpose, -30, 100));
            let decision = ask(&all, purpose, &one, &records);
            match decision {
                Decision::Yes(yes) => Ok(NOW - yes.agreed_since.unix()),
                Decision::No(no) => Err(no.reasons.iter().map(|one| one.code).collect::<Vec<_>>()),
            }
        };
        let sound = |number, from, until| said(number, 0, "record", from, until);
        assert_eq!(judge(&[]), Err(vec![Code::SourceMissing]), "{purpose}");
        assert_eq!(judge(&[sound(1, -50, 100)]), Ok(30), "{purpose}");
        assert_eq!(judge(&[sound(9, -10, 100)]), Ok(10), "{purpose}: whichever comes first");
        // Over since, or before they agreed to this.
        for until in [-1, -40] {
            let over = judge(&[sound(1, -50, until)]);
            assert_eq!(over, Err(vec![Code::SourceExpired]), "{purpose} {until}");
        }
        // A yes to the source alone ends no no to it for what is made from it.
        let no = in_answer("7", line(7, 0, "record", Answer::Refused));
        let again = judge(&[no.clone(), sound(9, -10, 100)]);
        assert_eq!(again, Err(vec![Code::SourceRefused]), "{purpose}");
        let no = in_answer("2", line(2, 0, "record", Answer::Refused));
        let before = judge(&[sound(1, -50, 100), no]);
        assert_eq!(before, Err(vec![Code::SourceMissing]), "{purpose}: the yes was before the no");
    }
    assert_eq!(Code::SourceMissing.as_str(), "source-missing");
    // One for this recipient that is over was there. One for somebody else was not.
    let [acme, other] = ["acme", "other"].map(Recipient::new);
    for (to, expected) in [(&acme, Code::SourceExpired), (&other, Code::SourceMissing)] {
        let mut records = [said(1, 0, "record", -50, -1), said(5, 0, "transcribe", -30, 100)];
        (records[0].recipient, records[1].recipient) = (Some(to.clone()), Some(acme.clone()));
        let purpose = word("transcribe");
        let mut question = Question::new(&purpose, &one);
        question.recipient = Some(&acme);
        let decision = may_i(&all, &question, &records, Time::from_unix(NOW));
        assert_eq!(codes(&decision), [expected]);
    }
    // Where one is enough, whoever has no yes to the source stops nobody else.
    let two = call(vec![somebody(), somebody()]);
    let one = rules(Parties::One);
    let mut records = vec![said(1, 0, "transcribe", -50, 100), said(2, 1, "record", -50, 100)];
    let answer = ask(&one, "transcribe", &two, &records);
    assert_eq!(codes(&answer), [Code::NoRecord, Code::SourceMissing]);
    records.push(said(3, 1, "transcribe", -20, 100));
    assert!(ask(&one, "transcribe", &two, &records).is_yes());
    // A yes from before that was asked for.
    let (purpose, records) = (word("transcribe"), [said(4, 0, "transcribe", -30, 100)]);
    let conversation = call(vec![somebody()]);
    let mut question = Question::new(&purpose, &conversation);
    for (old_until, is_yes) in [(0, false), (3, false), (4, true)] {
        question.old_until = old_until;
        let decision = may_i(&all, &question, &records, Time::from_unix(NOW));
        assert_eq!(decision.is_yes(), is_yes, "{old_until}");
    }
}

#[test]
fn where_one_is_enough_a_no_of_another_to_the_source_still_counts() {
    let rules = rules_with_sources(Parties::One);
    let two = call(vec![somebody(), somebody()]);
    let yes = in_answer("a", line(1, 0, "transcribe", given_from(-50, 100)));
    let no = in_answer("b", line(2, 1, "record", Answer::Refused));
    let mut records = vec![yes, no];
    let answer = ask(&rules, "transcribe", &two, &records);
    assert_eq!(codes(&answer), [Code::SourceRefused, Code::NoRecord]);
    // It ends with a yes to the text, and nothing before that is covered.
    records.push(in_answer("c", line(3, 1, "transcribe", given_from(-20, 100))));
    let decision = ask(&rules, "transcribe", &two, &records);
    let Decision::Yes(yes) = decision else { panic!("{decision:?}") };
    assert_eq!(NOW - yes.agreed_since.unix(), 20);
}

// Children.

#[test]
fn a_stated_child_is_a_no_for_every_purpose() {
    let one = rules_with(|rule| rule.parties = Parties::One);
    let mut child = as_john(CONFIRMED);
    child.stated_child = true;
    let records = [
        line(1, 0, "record", given()),
        of_john(2, "share", given(), CONFIRMED),
        line(3, 1, "record", given()),
    ];
    let alone = call(vec![child.clone()]);
    for purpose in ["record", "share"] {
        assert_eq!(codes(&ask(&rules(), purpose, &alone, &records)), [Code::StatedChild]);
    }
    // Not even where the yes of the other one is enough.
    let with_another = call(vec![child, somebody()]);
    assert_eq!(codes(&ask(&one, "record", &with_another, &records)), [Code::StatedChild]);
}

/// Every combination of the things that a yes needs: only the one in which
/// nothing is missing gives a yes, and every no has a reason.
#[test]
fn one_missing_thing_is_a_no() {
    let mut yeses = 0;
    for missing in 0..1_u32 << 8 {
        let bad = |bit: u32| missing & 1 << bit != 0;
        let mut party = as_john(if bad(0) { Evidence::Claim } else { CONFIRMED });
        party.stated_child = bad(1);
        let evidence = if bad(2) { FROM_HIS_NUMBER } else { CONFIRMED };
        let answer = Answer::Given {
            detail: if bad(3) { Detail::Summary } else { Detail::Full },
            from: Time::from_unix(NOW),
            until: Time::from_unix(if bad(4) { NOW } else { NOW + DAY }),
        };
        let mut record = of_john(1, if bad(5) { "record" } else { "share" }, answer, evidence);
        record.disputed = bad(6);
        let mut records = vec![record];
        if bad(7) {
            records.push(of_john(2, "share", Answer::Withdrawn, Evidence::Claim));
        }
        let expected = missing == 0;
        let decision = ask(&rules(), "share", &call(vec![party]), &records);
        assert_eq!(decision.is_yes(), expected, "{missing:#b}: {decision:?}");
        assert_eq!(codes(&decision).is_empty(), expected);
        yeses += u32::from(decision.is_yes());
    }
    assert_eq!(yeses, 1);
}

/// A yes of John for this call.
fn of_john_here(number: u64, name: &str) -> Record {
    let scope = Scope::One(this_call());
    let mut record =
        Record::new(number, Subject::Person { person: john(), scope }, purpose(name), given());
    record.evidence = vec![CONFIRMED];
    record
}

#[test]
fn a_yes_of_a_person_counts_for_one_line_only() {
    let yes = [of_john_here(1, "share")];
    let claims = || as_john(Evidence::Claim);
    assert!(ask(&rules(), "share", &call(vec![claims()]), &yes).is_yes());
    // A second line says the name too: which of them has agreed?
    let both = ask(&rules(), "share", &call(vec![claims(), claims()]), &yes);
    assert_eq!(codes(&both), [Code::NotLinked; 2]);
    let one = ask(&rules(), "share", &call(vec![as_john(CONFIRMED), claims()]), &yes);
    assert_eq!(codes(&one), [Code::NotLinked]);
    let Decision::No(no) = one else { panic!("the second line did not agree") };
    assert_eq!(no.reasons[0].party, Some(1));
    assert!(
        ask(&rules(), "share", &call(vec![as_john(CONFIRMED), as_john(CONFIRMED)]), &yes).is_yes()
    );
    // Neither a program nor somebody else takes it from him, and a rule that asks for no level
    // does not make a word enough.
    let mut program = claims();
    program.kind = PartyKind::Machine;
    assert!(ask(&rules(), "share", &call(vec![claims(), program]), &yes).is_yes());
    let weak = rules_with(|rule| {
        (rule.level, rule.allow_weak) = (Level::Claimed, true);
    });
    assert!(!ask(&weak, "share", &call(vec![claims(), claims()]), &yes).is_yes());
    // Where one is enough, the line that is surely his is that one.
    let one = rules_with(|rule| rule.parties = Parties::One);
    assert!(ask(&one, "share", &call(vec![as_john(CONFIRMED), claims()]), &yes).is_yes());
    assert!(!ask(&one, "share", &call(vec![claims(), claims()]), &yes).is_yes());
}

#[test]
fn the_line_on_which_a_person_was_asked_keeps_their_yes() {
    let mut yes = of_john_here(1, "share");
    yes.line = Some(0);
    let yes = [yes];
    let claims = || as_john(Evidence::Claim);
    let parties = |decision: &Decision| match decision {
        Decision::Yes(yes) => (true, yes.basis.iter().map(|basis| Some(basis.party)).collect()),
        Decision::No(no) => (false, no.reasons.iter().map(|one| one.party).collect::<Vec<_>>()),
    };
    // A second line says the name too, and only that one is not surely his.
    let both = ask(&rules(), "share", &call(vec![claims(), claims()]), &yes);
    assert_eq!((codes(&both), parties(&both)), (vec![Code::NotLinked], (false, vec![Some(1)])));
    let sure = ask(&rules(), "share", &call(vec![claims(), as_john(CONFIRMED)]), &yes);
    assert_eq!(parties(&sure), (true, vec![Some(0), Some(1)]));
    let one = rules_with(|rule| rule.parties = Parties::One);
    let one = ask(&one, "share", &call(vec![claims(), claims()]), &yes);
    assert_eq!(parties(&one), (true, vec![Some(0)]));
    // It is for no other line, also if his own one is not taken for him any more.
    let other = ask(&rules(), "share", &call(vec![somebody(), claims()]), &yes);
    assert_eq!(codes(&other), [Code::NoPerson, Code::NotLinked]);
}

#[test]
fn a_yes_takes_the_place_of_another_only_where_it_counts() {
    let on = |number: u64, place, detail| {
        let mut yes = of_john_here(number, "share");
        (yes.line, yes.replaces) = (Some(place), number.checked_sub(1).filter(|one| *one > 0));
        let (from, until) = (Time::from_unix(NOW - 30), Time::from_unix(NOW + DAY));
        yes.answer = Answer::Given { detail, from, until };
        yes
    };
    let claims = || as_john(Evidence::Claim);
    let (full, part) = (Detail::Full, Detail::Summary);
    // What the second line agreed to is no yes of the first one, if nobody knows that it is the same
    // person. That it is for less counts for each line with the name.
    let one = ask(&rules(), "share", &call(vec![claims(), claims()]), &[on(2, 1, full)]);
    assert_eq!(codes(&one), [Code::NotLinked]);
    let records = [on(1, 0, full), on(2, 1, part)];
    let both = ask(&rules(), "share", &call(vec![claims(), claims()]), &records);
    assert_eq!(codes(&both), [Code::NotCovered; 2]);
    let sure = || as_john(CONFIRMED);
    let both = ask(&rules(), "share", &call(vec![sure(), sure()]), &records);
    assert_eq!(codes(&both), [Code::NotCovered; 2]);
    // One for all conversations from a later one on leaves this one as it was.
    let mut before = of_john(1, "share", given(), CONFIRMED);
    let mut later = of_john(2, "share", given(), CONFIRMED);
    before.subject = Subject::Person { person: john(), scope: Scope::Since(Time::from_unix(0)) };
    later.subject = Subject::Person { person: john(), scope: Scope::Since(Time::from_unix(NOW)) };
    later.replaces = Some(1);
    let Decision::Yes(yes) = ask(&rules(), "share", &call(vec![sure()]), &[before, later]) else {
        panic!("a yes")
    };
    assert_eq!(yes.basis[0].record, 1);
    // The last word on a line also counts if one on another line came between.
    let records = [on(1, 0, full), on(2, 1, full), on(3, 0, part)];
    let both = ask(&rules(), "share", &call(vec![claims(), claims()]), &records);
    let Decision::No(no) = both else { panic!("a no") };
    assert_eq!(no.reasons.iter().map(|one| one.party).collect::<Vec<_>>(), [Some(0), Some(1)]);
}

#[test]
fn a_no_on_a_line_of_an_unknown_kind_stays_when_it_has_left() {
    let joined = Time::from_unix(NOW - 60);
    let [unknown, machine] =
        [PartyKind::Unknown, PartyKind::Machine].map(|kind| Party::new(kind, joined));
    let agreed = line(1, 0, "record", given());
    let refused = line(2, 1, "record", Answer::Refused);
    for rules in [rules(), rules_with(|rule| rule.parties = Parties::One)] {
        let on = |party: &Party, records: &[Record]| {
            ask_from_now_on(&rules, "record", &[somebody(), party.clone()], records)
        };
        let gone = left(unknown.clone(), 20);
        assert_eq!(codes(&on(&unknown, from_ref(&agreed))), [Code::PartiesNotKnown]);
        // Without a no it is a yes, and not for the time in which nobody knew who was there.
        assert_eq!(since(&on(&gone, from_ref(&agreed))), Some(20));
        // Nobody asks a program, and what was said on its line counts all the same.
        assert_eq!(since(&on(&machine, from_ref(&agreed))), Some(30));
        for party in [gone, machine.clone(), left(machine.clone(), 20)] {
            let answer = on(&party, &[agreed.clone(), refused.clone()]);
            assert_eq!(codes(&answer), [Code::Refused], "{party:?}");
        }
    }
}

/// The same line, `ago` seconds after its end.
fn left(mut party: Party, ago: u64) -> Party {
    party.left = Some(Time::from_unix(NOW - ago));
    party
}

/// Whether what comes from now on may be used.
fn ask_from_now_on(rules: &Rules, name: &str, parties: &[Party], records: &[Record]) -> Decision {
    let (purpose, call) = (purpose(name), call(parties.to_vec()));
    let mut question = Question::new(&purpose, &call);
    question.is_from_now_on = true;
    may_i(rules, &question, records, Time::from_unix(NOW))
}

fn since(decision: &Decision) -> Option<u64> {
    match decision {
        Decision::Yes(yes) => Some(NOW - yes.agreed_since.unix()),
        Decision::No(_) => None,
    }
}

#[test]
fn somebody_who_has_left_need_not_agree_to_what_comes_after() {
    let yes = [line(1, 0, "record", given())];
    let parties = [somebody(), left(somebody(), 20)];
    let here = [somebody(), somebody()];
    // They did not answer, and what comes now is without them.
    assert_eq!(codes(&ask_from_now_on(&rules(), "record", &here, &yes)), [Code::NoRecord]);
    assert_eq!(since(&ask_from_now_on(&rules(), "record", &parties, &yes)), Some(20));
    // They are in what is there already.
    assert_eq!(codes(&ask(&rules(), "record", &call(parties.to_vec()), &yes)), [Code::NoRecord]);
    // If they had agreed, it goes on as it was.
    let both = [line(1, 0, "record", given()), line(2, 1, "record", given())];
    assert_eq!(since(&ask_from_now_on(&rules(), "record", &parties, &both)), Some(30));
    // Nobody knew what they were, and it does not matter any more.
    let unknown = Party::new(PartyKind::Unknown, Time::from_unix(NOW - 60));
    let parties = [somebody(), left(unknown, 20)];
    assert!(ask_from_now_on(&rules(), "record", &parties, &yes).is_yes());
    // Without a person there is nobody who agrees.
    let machine = Party::new(PartyKind::Machine, Time::from_unix(NOW - 60));
    let nobody = ask_from_now_on(&rules(), "record", &[left(somebody(), 20), machine], &yes);
    assert_eq!(codes(&nobody), [Code::PartiesNotKnown]);
    // Where one is enough, it is one who is there.
    let one = rules_with(|rule| rule.parties = Parties::One);
    let gone = [left(somebody(), 20), somebody()];
    assert_eq!(codes(&ask_from_now_on(&one, "record", &gone, &yes)), [Code::NoRecord]);
    assert_eq!(since(&ask_from_now_on(&one, "record", &gone, &both)), Some(30));
}

#[test]
fn a_no_of_somebody_who_has_left_stops_until_they_agree_on_another_line() {
    let refused = |number| line(number, 0, "record", Answer::Refused);
    let agreed = |number| line(number, 1, "record", given());
    let gone = |party: Party| left(party, 40);
    let sure = || as_john(CONFIRMED);
    let on = |parties: &[Party], records: &[Record]| {
        ask_from_now_on(&rules(), "record", parties, records)
    };
    let records = [refused(1), agreed(2)];
    let again = on(&[gone(sure()), sure()], &records);
    assert_eq!(since(&again), Some(30), "not from before the new yes: {again:?}");
    let Decision::Yes(yes) = &again else { panic!("a yes") };
    assert_eq!(yes.basis.iter().map(|basis| basis.party).collect::<Vec<_>>(), [1]);
    // Both lines have to be surely theirs, and the yes has to be the later one.
    let claims = || as_john(Evidence::Claim);
    for parties in [
        [gone(claims()), sure()],
        [gone(sure()), claims()],
        [gone(somebody()), somebody()],
        [gone(sure()), somebody()],
        [gone(sure()), somebody().taken_for(PersonId::new("per_jane"), vec![CONFIRMED])],
        [sure(), sure()],
    ] {
        assert_eq!(codes(&on(&parties, &records)), [Code::Refused], "{parties:?}");
    }
    let parties = [gone(sure()), sure()];
    assert_eq!(codes(&on(&parties, &[agreed(1), refused(2)])), [Code::Refused]);
    // What was recorded with them stays a no.
    assert_eq!(codes(&ask(&rules(), "record", &call(parties.to_vec()), &records)), [Code::Refused]);
    // A dispute and a child are no answer of theirs.
    let mut disputed = records.clone();
    disputed[0].disputed = true;
    assert_eq!(codes(&on(&parties, &disputed)), [Code::Disputed]);
    let mut child = parties.clone();
    child[0].stated_child = true;
    assert_eq!(codes(&on(&child, &records)), [Code::StatedChild]);
    // Where one is enough it is the same.
    let one = rules_with(|rule| rule.parties = Parties::One);
    assert_eq!(since(&ask_from_now_on(&one, "record", &parties, &records)), Some(30));
    let strangers = [gone(somebody()), somebody()];
    assert_eq!(codes(&ask_from_now_on(&one, "record", &strangers, &records)), [Code::Refused]);
}

/// Random numbers that are the same in each run (`SplitMix64`).
struct Random(u64);

impl Random {
    fn below(&mut self, end: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        usize::try_from((mixed ^ (mixed >> 31)) >> 33).expect("a number") % end
    }
}

/// Whatever is on file: somebody who joins and was not asked, a no and a dispute never leave or
/// make a yes.
#[test]
fn nobody_who_joins_and_no_stop_ever_gives_a_yes() {
    let mut random = Random(7);
    let mut yeses = 0;
    let evidence = [Evidence::Claim, FROM_HIS_NUMBER, CONFIRMED];
    let levels = [Level::Claimed, Level::NumberAttested, Level::ContactConfirmed];
    for round in 0..20_000 {
        let level = levels[random.below(3)];
        let rules = rules_with(|rule| (rule.level, rule.allow_weak) = (level, true));
        let mut parties = Vec::new();
        for _ in 0..=random.below(2) {
            let as_him = as_john(evidence[random.below(3)]);
            parties.push(if random.below(3) == 0 { somebody() } else { as_him });
        }
        let name = ["record", "share"][random.below(2)];
        let mut records = Vec::new();
        for number in 1..=1 + random.below(3) as u64 {
            let mut record = match random.below(3) {
                0 => line(number, random.below(parties.len()), name, given()),
                1 => of_john(number, name, given(), CONFIRMED),
                _ => of_john_here(number, name),
            };
            record.evidence = vec![evidence[random.below(3)]];
            record.line = (random.below(2) == 0).then(|| random.below(parties.len()));
            records.push(record);
        }
        let place = random.below(parties.len());
        let mut joined = parties.clone();
        joined.push(if random.below(4) == 0 { somebody() } else { as_john(Evidence::Claim) });
        let yes = ask(&rules, name, &call(parties.clone()), &records).is_yes();
        yeses += u32::from(yes);
        let after = ask(&rules, name, &call(joined.clone()), &records);
        // A rule without a level takes a word for a person, in all of their calls.
        let is_word_enough = level == Level::Claimed
            && records.iter().any(|record| {
                matches!(record.subject, Subject::Person { scope: Scope::Since(_), .. })
            });
        assert!(!after.is_yes() || is_word_enough, "{round}: {joined:?}\n{records:?}");
        let mut stopped = records.clone();
        stopped.push(line(9, place, name, Answer::Refused));
        let after = ask(&rules, name, &call(parties.clone()), &stopped);
        assert!(!after.is_yes(), "{round}: {parties:?}\n{stopped:?}");
        let last = records.len() - 1;
        records[last].disputed = true;
        let after = ask(&rules, name, &call(parties.clone()), &records);
        assert!(yes || !after.is_yes(), "{round}: {parties:?}\n{records:?}");
    }
    assert!(yeses > 1000, "{yeses}");
}

/// A yes to this purpose for so much. One for all conversations rests on the link of the line.
fn for_as_much(number: u64, name: &str, detail: Detail, is_for_all: bool) -> Record {
    let mut yes = of_john(number, name, given(), CONFIRMED);
    yes.subject = Subject::Person {
        person: john(),
        scope: if is_for_all { Scope::Since(Time::from_unix(0)) } else { Scope::One(this_call()) },
    };
    let (from, until) = (Time::from_unix(NOW - 30), Time::from_unix(NOW + DAY));
    yes.answer = Answer::Given { detail, from, until };
    yes
}

#[test]
fn the_last_yes_says_for_how_much_in_each_conversation_that_it_covers() {
    let (full, part) = (Detail::Full, Detail::Summary);
    let john = call(vec![as_john(CONFIRMED)]);
    let share = purpose("share");
    for (first, second) in [(true, false), (false, true), (true, true), (false, false)] {
        let said = [
            for_as_much(1, "share", full, first),
            for_as_much(2, "share", part, second),
            for_as_much(3, "share", full, first),
        ];
        for (records, is_whole) in [(&said[..1], true), (&said[..2], false), (&said[..], true)] {
            let mut question = Question::new(&share, &john);
            let now = Time::from_unix(NOW);
            let expected = if is_whole { vec![] } else { vec![Code::NotCovered] };
            let answer = may_i(&rules(), &question, records, now);
            assert_eq!(codes(&answer), expected, "{first} {second} {}", records.len());
            question.detail = part;
            assert!(may_i(&rules(), &question, records, now).is_yes(), "{first} {second}");
        }
    }
    // It says nothing of conversations before those that it is for, of another purpose, or of
    // somebody else.
    let whole = for_as_much(1, "share", full, true);
    let mut later = for_as_much(2, "share", part, true);
    let from_now = Scope::Since(Time::from_unix(NOW));
    later.subject = Subject::Person { person: self::john(), scope: from_now };
    let mut somebody_else = for_as_much(2, "share", part, true);
    let scope = Scope::Since(Time::from_unix(0));
    somebody_else.subject = Subject::Person { person: PersonId::new("per_jane"), scope };
    let on_another_line = {
        let mut yes = line(2, 1, "share", given());
        yes.answer = somebody_else.answer;
        yes
    };
    let another_purpose = for_as_much(2, "record", part, true);
    for other in [later, somebody_else, on_another_line, another_purpose] {
        assert!(ask(&rules(), "share", &john, &[whole.clone(), other]).is_yes());
    }
}

/// It reaches as far as a no in its place, and nobody has to know that it is the same person.
#[test]
fn a_yes_for_less_reaches_as_far_as_a_no() {
    let (full, part) = (Detail::Full, Detail::Summary);
    let share = purpose("share");
    let (acme, globex) = (Recipient::new("acme"), Recipient::new("globex"));
    let sure = call(vec![as_john(CONFIRMED)]);
    for (of_more, of_less, reaches) in [
        (Some(&acme), None, true),
        (None, Some(&acme), true),
        (Some(&acme), Some(&acme), true),
        (Some(&acme), Some(&globex), false),
    ] {
        let mut more = for_as_much(1, "share", full, true);
        let mut less = for_as_much(2, "share", part, false);
        (more.recipient, less.recipient) = (of_more.cloned(), of_less.cloned());
        let mut question = Question::new(&share, &sure);
        question.recipient = of_more;
        let answer = may_i(&rules(), &question, &[more, less], Time::from_unix(NOW));
        assert_eq!(!answer.is_yes(), reaches, "{of_more:?} {of_less:?}");
    }
    let mut here = for_as_much(1, "share", full, false);
    here.line = Some(0);
    let records = [here.clone(), for_as_much(2, "share", part, true)];
    let not_proved = call(vec![as_john(Evidence::Claim)]);
    assert_eq!(codes(&ask(&rules(), "share", &not_proved, &records)), [Code::NotCovered]);
    // What a line said before it had a name is no yes of the person, and it is for less.
    let mut said = line(2, 0, "share", given());
    said.answer = records[1].answer;
    assert_eq!(codes(&ask(&rules(), "share", &sure, &[here, said])), [Code::NotCovered]);
}

#[test]
fn a_yes_for_less_ends_the_other_one_no_later_than_itself() {
    let rules = rules_with(|rule| rule.max_age_s = 60);
    let john = call(vec![as_john(CONFIRMED)]);
    let whole = for_as_much(1, "share", Detail::Full, true);
    let mut short = for_as_much(2, "share", Detail::Full, false);
    let (from, until) = (Time::from_unix(NOW - 30), Time::from_unix(NOW + 5));
    short.answer = Answer::Given { detail: Detail::Full, from, until };
    short.recipient = Some(Recipient::new("acme"));
    let Decision::Yes(yes) = ask(&rules, "share", &john, &[whole.clone(), short.clone()]) else {
        panic!("a yes")
    };
    assert_eq!((yes.basis[0].record, yes.max_age_s), (1, 5));
    // One with a larger number is limited only if it is not sure that it was said later.
    let mut again = whole;
    again.number = 3;
    let left = |records: &[Record]| match ask(&rules, "share", &john, records) {
        Decision::Yes(yes) => yes.max_age_s,
        Decision::No(no) => panic!("{no:?}"),
    };
    assert!(left(&[short.clone(), again.clone()]) > 5);
    short.limits_until = Some(3);
    assert_eq!(left(&[short, again]), 5);
}

/// A yes for less is none to the whole, so it does not end a no to that.
#[test]
fn where_one_is_enough_a_yes_to_a_summary_leaves_a_no_to_the_whole() {
    let one = rules_with(|rule| rule.parties = Parties::One);
    let both = call(vec![as_john(CONFIRMED), somebody()]);
    let mut no = for_as_much(2, "record", Detail::Full, true);
    no.answer = Answer::Refused;
    let records = [
        line(1, 1, "record", given()),
        for_as_much(1, "record", Detail::Full, true),
        no,
        for_as_much(3, "record", Detail::Summary, false),
    ];
    assert_eq!(codes(&ask(&one, "record", &both, &records)), [Code::Refused, Code::NoRecord][..1]);
}

/// John took it back, agreed to all of it, and then only to a summary. The last yes says for how much,
/// so for the whole his no is still there, and the yes of somebody else is not enough.
#[test]
fn a_no_ends_only_as_far_as_the_last_yes_goes() {
    let one = rules_with(|rule| rule.parties = Parties::One);
    let two = call(vec![as_john(CONFIRMED), somebody()]);
    let record = purpose("record");
    for (first, second) in [(true, false), (false, true), (true, true), (false, false)] {
        let mut less = for_as_much(4, "record", Detail::Summary, second);
        less.replaces = (first == second).then_some(3);
        let records = [
            of_john(1, "record", Answer::Withdrawn, CONFIRMED),
            line(2, 1, "record", given()),
            for_as_much(3, "record", Detail::Full, first),
            less,
        ];
        let ask = |records: &[Record], detail| {
            let mut question = Question::new(&record, &two);
            question.detail = detail;
            may_i(&one, &question, records, Time::from_unix(NOW))
        };
        assert!(ask(&records[..3], Detail::Full).is_yes(), "{first} {second}");
        assert_eq!(codes(&ask(&records, Detail::Full)), [Code::Withdrawn], "{first} {second}");
        assert!(ask(&records, Detail::Summary).is_yes(), "{first} {second}");
        // Without a no nobody has said that the others are not enough.
        assert!(ask(&records[1..], Detail::Full).is_yes(), "{first} {second}");
    }
}

/// The same for a no to what it is made from.
#[test]
fn a_no_to_the_source_ends_only_as_far_as_the_last_yes_goes() {
    let one = rules_with_sources(Parties::One);
    let two = call(vec![as_john(CONFIRMED), somebody()]);
    let transcribe = purpose("transcribe");
    for (first, second) in [(true, false), (false, true), (true, true), (false, false)] {
        let mut less = for_as_much(4, "transcribe", Detail::Summary, second);
        less.replaces = (first == second).then_some(3);
        let records = [
            in_answer("a", of_john(1, "record", Answer::Withdrawn, CONFIRMED)),
            in_answer("b", line(2, 1, "transcribe", given())),
            in_answer("c", for_as_much(3, "transcribe", Detail::Full, first)),
            in_answer("d", less),
        ];
        let ask = |records: &[Record], detail| {
            let mut question = Question::new(&transcribe, &two);
            question.detail = detail;
            may_i(&one, &question, records, Time::from_unix(NOW))
        };
        assert!(ask(&records[..3], Detail::Full).is_yes(), "{first} {second}");
        let whole = codes(&ask(&records, Detail::Full));
        assert!(whole.contains(&Code::SourceWithdrawn), "{first} {second}: {whole:?}");
        assert!(ask(&records, Detail::Summary).is_yes(), "{first} {second}");
        let mut disputed = records;
        disputed[0].disputed = true;
        let whole = codes(&ask(&disputed, Detail::Full));
        assert!(whole.contains(&Code::SourceDisputed), "{first} {second}: {whole:?}");
    }
}

/// What the first line said to the recording and to the transcript, each in an answer of its own.
fn said(number: u64, name: &str, detail: Detail, to: Option<&str>, seconds: (i64, i64)) -> Record {
    let Answer::Given { from, until, .. } = given_from(seconds.0, seconds.1) else {
        unreachable!("it is a yes")
    };
    let mut yes = line(number, 0, name, Answer::Given { detail, from, until });
    yes.recipient = to.map(Recipient::new);
    in_answer(&number.to_string(), yes)
}

/// May the whole be transcribed, for this recipient?
fn transcribe(
    rules: &Rules,
    call: &Conversation,
    to: Option<&str>,
    records: &[Record],
) -> Decision {
    let (purpose, to) = (purpose("transcribe"), to.map(Recipient::new));
    let mut question = Question::new(&purpose, call);
    question.recipient = to.as_ref();
    may_i(rules, &question, records, Time::from_unix(NOW))
}

#[test]
fn what_a_yes_to_the_source_is_good_for() {
    let (full, part, long) = (Detail::Full, Detail::Summary, (-30, 1000));
    let (rules, call) = (rules_with_sources(Parties::All), call(vec![somebody()]));
    let ask = |to, records: &[Record]| transcribe(&rules, &call, to, records);
    let whole = said(2, "transcribe", full, None, long);
    // Also the earlier one says how much of it there can be.
    let less = said(1, "record", part, None, long);
    assert_eq!(codes(&ask(None, &[less, whole.clone()])), [Code::NotCovered]);
    // In the same answer the no wins, and if nobody knows in which answer it was.
    for answer in [Some("2"), None] {
        let mut no = line(1, 0, "record", Answer::Withdrawn);
        no.given_in = answer.map(AnswerId::new);
        assert_eq!(codes(&ask(None, &[no, whole.clone()])), [Code::SourceWithdrawn]);
    }
    // It was over when they agreed to the transcript.
    let over = said(1, "record", full, None, (-100, -50));
    assert!(ask(None, &[over, whole.clone()]).is_yes());
    // Also if it ended in the second in which they did.
    let over = said(1, "record", part, None, (-100, -30));
    assert!(ask(None, &[over, whole.clone()]).is_yes());
    // One number for a yes and a no: nobody can tell which was later, so the yes still limits.
    let no = in_answer("1", line(1, 0, "record", Answer::Withdrawn));
    let same = said(1, "record", part, None, long);
    let answer = ask(None, &[no, same, whole.clone()]);
    assert_eq!(codes(&answer), [Code::SourceWithdrawn]);
    // Only one that is surely later than the no is named as the yes to the source.
    for (number, named) in [(1, 0), (2, 1)] {
        let no = in_answer("0", line(1, 0, "record", Answer::Withdrawn));
        let source = said(number, "record", full, None, long);
        let whole = said(3, "transcribe", full, None, long);
        let answer = ask(None, &[no, source, whole]);
        let Decision::Yes(yes) = answer else { panic!("{number}: {answer:?}") };
        assert_eq!(yes.sources.len(), named, "{number}");
    }
    // It begins later, or now.
    for (from, expected) in [(10, vec![Code::NotYetValid]), (0, Vec::new())] {
        let begins = said(1, "record", full, None, (from, 1000));
        assert_eq!(codes(&ask(None, &[begins, whole.clone()])), expected);
    }
    // It ends while that goes on.
    let ends = said(1, "record", full, None, (-100, 0));
    assert_eq!(codes(&ask(None, &[ends, whole])), [Code::SourceExpired]);
    // One without a recipient is good for Acme, and then it is named and its end counts.
    let records =
        [said(1, "record", full, None, (-10, 40)), said(2, "transcribe", full, Some("acme"), long)];
    let Decision::Yes(yes) = ask(Some("acme"), &records) else { panic!("it is a yes") };
    assert_eq!((yes.sources.len(), yes.max_age_s, yes.agreed_since.unix()), (1, 40, NOW - 10));
}

#[test]
fn what_is_over_for_a_source() {
    let (full, part, long) = (Detail::Full, Detail::Summary, (-30, 1000));
    let (rules, one) = (rules_with_sources(Parties::All), call(vec![somebody()]));
    let ask = |to, records: &[Record]| codes(&transcribe(&rules, &one, to, records));
    let acme = Some("acme");
    // "All of it" without a name is no yes for Acme. It takes back what was said without a name.
    for (to, expected) in [(acme, vec![Code::NotCovered]), (None, Vec::new())] {
        let records = [
            said(1, "record", part, to, long),
            said(2, "record", full, None, long),
            said(3, "transcribe", full, acme, long),
        ];
        assert_eq!(ask(acme, &records), expected, "{to:?}");
    }
    // With a yes for Acme, only a later one for Acme ends what was said for less.
    for (last, expected) in [(None, vec![Code::NotCovered]), (acme, Vec::new())] {
        let records = [
            said(1, "record", full, acme, long),
            said(2, "record", part, None, long),
            said(3, "record", full, last, long),
            said(4, "transcribe", full, acme, long),
        ];
        assert_eq!(ask(acme, &records), expected, "{last:?}");
    }
}

/// It says for how much as far as a no in its place would, also where it is no yes to the source.
#[test]
fn a_yes_to_the_source_for_less_reaches_as_far_as_a_no() {
    let (full, part, long) = (Detail::Full, Detail::Summary, (-30, 1000));
    let (rules, one) = (rules_with_sources(Parties::All), call(vec![somebody()]));
    let ask = |to, records: &[Record]| codes(&transcribe(&rules, &one, to, records));
    let acme = Some("acme");
    // Nobody is named in the question, so what was said for Acme is about it too.
    for (first, second) in [(1, 2), (2, 1)] {
        let records =
            [said(first, "record", part, acme, long), said(second, "transcribe", full, None, long)];
        assert_eq!(ask(None, &records), [Code::NotCovered]);
    }
    // The summary came before the no. It is not sure that all of it, after the no, was said later.
    let mut unsure = said(1, "record", part, None, long);
    for (last, expected) in [(None, Vec::new()), (Some(3), vec![Code::SourceWithdrawn])] {
        unsure.limits_until = last;
        let records = [
            unsure.clone(),
            in_answer("2", line(2, 0, "record", Answer::Withdrawn)),
            said(3, "record", full, None, long),
            said(4, "transcribe", full, None, long),
        ];
        assert_eq!(ask(None, &records), expected, "{last:?}");
    }
    // His name is only claimed here, and he said it for all calls.
    let claimed = call(vec![as_john(Evidence::Claim)]);
    let mut needs = PurposeRule::new(About::Participant);
    needs.level = Level::ContactConfirmed;
    let mut made = needs.clone();
    made.from = Some(purpose("record"));
    let purposes = BTreeMap::from([(purpose("record"), needs), (purpose("transcribe"), made)]);
    let rules = Rules::new(1, purposes).expect("good rules");
    for (detail, until, code) in [(part, DAY, Code::NotCovered), (full, 0, Code::SourceExpired)] {
        let mut weak = for_as_much(1, "record", detail, true);
        let until = Time::from_unix(NOW + until);
        weak.answer = Answer::Given { detail, from: Time::from_unix(NOW - 60), until };
        let mut whole = said(2, "transcribe", full, None, long);
        whole.evidence = vec![CONFIRMED];
        assert_eq!(codes(&transcribe(&rules, &claimed, None, &[weak, whole])), [code]);
    }
    // "All of it" with less proof takes nothing back that had the proof.
    for (evidence, expected) in [(Evidence::Claim, vec![Code::NotCovered]), (CONFIRMED, Vec::new())]
    {
        let less = for_as_much(1, "record", part, true);
        let mut whole = said(2, "transcribe", full, None, long);
        whole.evidence = vec![CONFIRMED];
        let mut anew = for_as_much(3, "record", full, true);
        anew.evidence = vec![evidence];
        let records = [less, whole, anew];
        assert_eq!(codes(&transcribe(&rules, &claimed, None, &records)), expected);
    }
    // The no to the source has ended for a summary only, and one yes is not enough for the whole.
    let two = call(vec![somebody(), somebody()]);
    let mut no = line(1, 0, "record", Answer::Withdrawn);
    no.given_in = Some(AnswerId::new("1"));
    let records = [
        no,
        said(2, "transcribe", full, None, long),
        said(3, "record", part, None, long),
        in_answer("4", line(4, 1, "transcribe", given())),
    ];
    let rules = rules_with_sources(Parties::One);
    assert!(transcribe(&rules, &two, None, &[&records[..2], &records[3..]].concat()).is_yes());
    assert_eq!(codes(&transcribe(&rules, &two, None, &records)), [Code::SourceWithdrawn]);
}

/// A yes to the source counts for a recipient if it names this one or none.
#[test]
fn a_yes_to_the_source_for_another_recipient_says_nothing() {
    let (share, mut train) = (PurposeRule::new(About::Person), PurposeRule::new(About::Person));
    train.from = Some(purpose("share"));
    let purposes = BTreeMap::from([(purpose("share"), share), (purpose("train"), train)]);
    let rules = Rules::new(1, purposes).expect("good rules");
    let john = call(vec![as_john(CONFIRMED)]);
    let train = purpose("train");
    let (acme, globex) = (Recipient::new("acme"), Recipient::new("globex"));
    for (of_source, expected) in [(None, 1), (Some(&acme), 1), (Some(&globex), 0)] {
        let mut source = for_as_much(1, "share", Detail::Full, true);
        let mut made = for_as_much(2, "train", Detail::Full, true);
        (source.recipient, made.recipient) = (of_source.cloned(), Some(acme.clone()));
        let mut question = Question::new(&train, &john);
        question.recipient = Some(&acme);
        let answer = may_i(&rules, &question, &[source, made], Time::from_unix(NOW));
        let Decision::Yes(yes) = answer else { panic!("{answer:?}") };
        assert_eq!(yes.sources.len(), expected, "{of_source:?}");
    }
}

#[test]
fn the_last_yes_to_the_source_says_for_how_much_also_if_it_is_weak() {
    let (mut share, mut train) = (PurposeRule::new(About::Person), PurposeRule::new(About::Person));
    (share.level, train.from) = (Level::ContactConfirmed, Some(purpose("share")));
    let purposes = BTreeMap::from([(purpose("share"), share), (purpose("train"), train)]);
    let made = Rules::new(1, purposes).expect("good rules");
    let john = call(vec![as_john(CONFIRMED)]);
    let mut weak = for_as_much(3, "share", Detail::Summary, false);
    weak.evidence = vec![Evidence::Claim];
    let records = [
        for_as_much(1, "share", Detail::Full, true),
        for_as_much(2, "train", Detail::Full, false),
        weak,
    ];
    assert!(ask(&made, "train", &john, &records[..2]).is_yes());
    assert_eq!(codes(&ask(&made, "train", &john, &records)), [Code::NotCovered]);
}

/// A use in the name of a person is made from a recording for which the yes of the line is enough. So
/// that yes is enough for the source of it too.
#[test]
fn a_yes_to_the_source_needs_only_what_the_rule_of_the_source_asks() {
    let mut share = PurposeRule::new(About::Person);
    (share.from, share.needs_source) = (Some(purpose("record")), true);
    let record = PurposeRule::new(About::Participant);
    let all = BTreeMap::from([(purpose("record"), record), (purpose("share"), share)]);
    let rules = Rules::new(1, all).expect("good rules");
    let call = call(vec![as_john(CONFIRMED)]);
    let share = of_john(2, "share", given(), CONFIRMED);
    let answer = ask(&rules, "share", &call, from_ref(&share));
    assert_eq!(codes(&answer), [Code::SourceMissing]);
    let answer = ask(&rules, "share", &call, &[line(1, 0, "record", given()), share]);
    let Decision::Yes(yes) = answer else { panic!("{answer:?}") };
    assert_eq!(yes.sources.iter().map(|one| one.record).collect::<Vec<_>>(), [1]);
}

/// The yes to the source was over when they agreed to what is made from it. Whether it was for everybody
/// or for Acme, Acme hears that it has ended. One for somebody else was never there for Acme.
#[test]
fn a_yes_to_the_source_that_was_over_is_told_from_one_that_was_never_there() {
    let mut transcribe = PurposeRule::new(About::Participant);
    (transcribe.from, transcribe.needs_source) = (Some(purpose("record")), true);
    let record = PurposeRule::new(About::Participant);
    let all = BTreeMap::from([(purpose("record"), record), (purpose("transcribe"), transcribe)]);
    let rules = Rules::new(1, all).expect("good rules");
    let call = call(vec![somebody()]);
    for (to, code) in [
        (None, Code::SourceExpired),
        (Some("acme"), Code::SourceExpired),
        (Some("other"), Code::SourceMissing),
    ] {
        let records = [
            said(1, "record", Detail::Full, to, (-100, -50)),
            said(2, "transcribe", Detail::Full, Some("acme"), (-30, 1000)),
        ];
        let answer = self::transcribe(&rules, &call, Some("acme"), &records);
        assert_eq!(codes(&answer), [code], "{to:?}");
    }
}
