// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! How long a yes may be used. docs/spec.md names these tests.

use std::time::Duration;

use consent_client::{Answer, HeldYes, No, Position, Yes, boot_time};

/// An answer, a yes or a no.
fn answer(max_age_s: u64, agreed: bool) -> Answer {
    in_epoch("e1", max_age_s, agreed)
}

fn in_epoch(epoch: &str, max_age_s: u64, agreed: bool) -> Answer {
    let position = Position::new(epoch, 7);
    if agreed {
        Answer::Yes(Yes::new("dec_1", max_age_s, position))
    } else {
        Answer::No(No::new(vec!["withdrawn".to_owned()], position))
    }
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

#[test]
fn a_new_epoch_ends_every_yes() {
    // One that was asked again, and one that only hears of it.
    let (mut asked, mut other) = (held(60, 0), held(60, 0));
    asked.renew(&in_epoch("e2", 60, true), ms(1_000));
    other.see_epoch("e1");
    assert!(other.may_use(ms(1_001)));
    other.see_epoch("e2");
    for yes in [&mut asked, &mut other] {
        assert!(!yes.may_use(ms(1_002)));
        yes.renew(&answer(60, true), ms(2_000));
        assert!(!yes.may_use(ms(2_001)), "it has ended for good");
    }
}

/// The kernel counts the time that the machine slept in this file, and in the clock
/// that the program uses.
#[cfg(target_os = "linux")]
#[test]
fn the_clock_goes_on_while_the_machine_sleeps() {
    let uptime = std::fs::read_to_string("/proc/uptime").expect("the time since the start");
    let uptime: f64 = uptime.split(' ').next().expect("a time").parse().expect("a number");
    let ours = boot_time().as_secs_f64();
    assert!((ours - uptime).abs() < 5.0, "{ours} {uptime}");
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
