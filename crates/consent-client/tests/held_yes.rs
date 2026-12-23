// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! How long a yes may be used. docs/spec.md names these tests.

use std::collections::BTreeMap;
use std::time::Duration;

use consent::{
    About, Answer, Conversation, ConversationId, Decision, Detail, Party, PartyKind, Purpose,
    PurposeRule, Question, Record, Rules, Subject, Time, may_i,
};
use consent_client::HeldYes;

/// The answer about recording a call, with or without a yes on file.
fn answer(max_age_s: u64, agreed: bool) -> Decision {
    let purpose: Purpose = "record".parse().expect("a good purpose");
    let mut rule = PurposeRule::new(About::Participant);
    rule.max_age_s = max_age_s;
    let rules = Rules::new(1, BTreeMap::from([(purpose.clone(), rule)])).expect("good rules");
    let id = ConversationId::new("call-1");
    let now = Time::from_unix(1_800_000_000);
    let call = Conversation::new(id.clone(), now, vec![Party::new(PartyKind::Human, now)]);
    let given =
        Answer::Given { detail: Detail::Full, from: now, until: Time::from_unix(1_900_000_000) };
    let subject = Subject::Participant { conversation: id, party: 0 };
    let records = [Record::new(1, subject, purpose.clone(), given)];
    may_i(&rules, &Question::new(&purpose, &call), &records[..usize::from(agreed)], now)
}

fn held(max_age_s: u64, sent_ms: u64) -> HeldYes {
    HeldYes::new(&answer(max_age_s, true), Duration::from_millis(sent_ms)).expect("a yes")
}

fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

#[test]
fn a_no_cannot_be_held() {
    assert!(HeldYes::new(&answer(60, false), ms(0)).is_none());
}

#[test]
fn a_yes_ends_max_age_after_the_question_was_sent() {
    let mut yes = held(60, 5_000);
    for (now, good) in [(5_000, true), (64_999, true), (65_000, false), (4_999, false)] {
        assert_eq!(yes.may_use(ms(now)), good, "{now}");
    }
}

#[test]
fn a_yes_with_age_0_is_for_one_act_within_10_seconds() {
    let mut yes = held(0, 5_000);
    assert!(yes.may_use(ms(14_999)));
    assert!(!yes.may_use(ms(14_999)));
    assert!(!held(0, 5_000).may_use(ms(15_000)));
}

#[test]
fn a_new_yes_gives_new_time_and_a_no_ends_it_for_good() {
    let (yes, no) = (answer(60, true), answer(60, false));
    let mut recording = held(60, 0);
    recording.renew(&yes, ms(30_000));
    assert!(recording.may_use(ms(89_999)));
    // The answer to an earlier question comes late.
    recording.renew(&yes, ms(10_000));
    assert!(recording.may_use(ms(89_999)));
    recording.renew(&no, ms(40_000));
    assert!(!recording.may_use(ms(40_001)));
    recording.renew(&yes, ms(50_000));
    assert!(!recording.may_use(ms(50_001)));
}

#[test]
fn a_yes_for_one_act_can_be_renewed_for_the_next_piece() {
    let mut pieces = held(0, 0);
    assert!(pieces.may_use(ms(1)));
    assert!(!pieces.may_use(ms(2)));
    pieces.renew(&answer(0, true), ms(3));
    assert!(pieces.may_use(ms(4)));
    assert!(!pieces.may_use(ms(5)));
}
/// The server decides some time after the question was sent, a withdrawal is
/// stored after the decision, and the answer can be late. Whatever the delays,
/// nothing is used `max_age` after the withdrawal or later.
#[test]
fn no_use_later_than_max_age_after_a_withdrawal() {
    let mut used_after_withdrawal = 0;
    for max_age_s in [0, 1, 3, 20] {
        let bound = if max_age_s == 0 { 10_000 } else { max_age_s * 1_000 };
        for to_server in (0..30_000).step_by(500) {
            let withdrawn = to_server + 1;
            for now in (withdrawn..60_000).step_by(250) {
                if held(max_age_s, 0).may_use(ms(now)) {
                    used_after_withdrawal += 1;
                    assert!(now - withdrawn < bound, "{max_age_s} {to_server} {now}");
                }
            }
        }
    }
    // The test means something only if there were such uses.
    assert!(used_after_withdrawal > 0);
}
