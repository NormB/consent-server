// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
// The crate's page is its README, so the example there runs as a doc test.
#![doc = include_str!("../README.md")]

use std::time::Duration;

use rustix::time::{ClockId, clock_gettime};

mod answer;
mod client;
mod held_yes;
mod may_keep;

pub use answer::{Answer, No, Position, Yes, is_on_hold};
pub use client::{Client, Error, Question, Settings};
pub use held_yes::{HeldYes, ONE_ACT_WITHIN};
pub use may_keep::{Agreed, Basis, Field, MayKeep};

/// The time since this machine started, also the time that it slept.
#[must_use]
pub fn boot_time() -> Duration {
    // Linux has a clock for it. The monotonic clock of macOS and the BSDs is the
    // nearest thing there.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const CLOCK: ClockId = ClockId::Boottime;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const CLOCK: ClockId = ClockId::Monotonic;
    // It is never before the start of the machine.
    clock_gettime(CLOCK).try_into().unwrap_or_default()
}
