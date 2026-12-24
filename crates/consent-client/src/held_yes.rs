// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors

use std::time::Duration;

use crate::Answer;

/// With a `max_age_s` of 0, the one act has to begin this soon after the
/// question was sent.
pub const ONE_ACT_WITHIN: Duration = Duration::from_secs(10);

/// A yes that a program holds, and how long it may use it.
///
/// The time counts from when the question was **sent**. The server decided
/// after that, so a yes that a withdrawal has overtaken ends in time, however
/// slow the network was, and no two clocks have to agree.
///
/// All times are readings of [`boot_time`](crate::boot_time), which goes on while
/// the machine sleeps. [`std::time::Instant`] does not.
#[derive(Debug, Clone)]
#[must_use = "it says whether the act may begin"]
pub struct HeldYes {
    sent: Duration,
    life: Duration,
    epoch: String,
    /// It is for one act, which has begun.
    spent: bool,
    one_act: bool,
    /// A no came after it.
    ended: bool,
}

impl HeldYes {
    /// Holds the answer to a question that was sent at `sent`. A no gives
    /// nothing to hold.
    #[must_use]
    pub fn new(answer: &Answer, sent: Duration) -> Option<Self> {
        let Answer::Yes(yes) = answer else { return None };
        let one_act = yes.max_age_s == 0;
        let life = if one_act { ONE_ACT_WITHIN } else { Duration::from_secs(yes.max_age_s) };
        let epoch = yes.position.epoch.clone();
        Some(Self { sent, life, epoch, spent: false, one_act, ended: false })
    }

    /// Takes the answer to the same question, asked again at `sent`. A yes
    /// gives new time. A no ends it at once, and for good: what comes after it
    /// needs a [new](Self::new) one. A yes to an earlier question than the one
    /// it holds changes nothing.
    pub fn renew(&mut self, answer: &Answer, sent: Duration) {
        self.see_epoch(&answer.position().epoch);
        match Self::new(answer, sent) {
            None => self.ended = true,
            Some(newer) if !self.ended && sent > self.sent => *self = newer,
            Some(_) => {}
        }
    }

    /// Hears of the epoch in any answer of the server. A new one means that its
    /// database was restored or released, so this yes ends for good.
    pub fn see_epoch(&mut self, epoch: &str) {
        self.ended |= epoch != self.epoch;
    }

    /// Whether the act may begin or go on at `now`. Call it right before the
    /// act, and again and again during a long one. A yes for one act says so
    /// once: it covers the start, and a long act is cut into pieces that each
    /// ask.
    #[must_use]
    pub fn may_use(&mut self, now: Duration) -> bool {
        let good = !self.left(now).is_zero() && !self.spent;
        self.spent |= self.one_act;
        good
    }

    /// For how long the yes can still be used, if nobody answers any more. It does
    /// not use it.
    #[must_use]
    pub fn left(&self, now: Duration) -> Duration {
        // A clock that went back tells nothing about the age.
        let age = now.checked_sub(self.sent).filter(|_| !self.ended);
        age.map_or(Duration::ZERO, |age| self.life.saturating_sub(age))
    }
}
