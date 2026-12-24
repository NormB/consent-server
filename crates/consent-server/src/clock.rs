// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors

use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// What time it is, in milliseconds since the start of 1970, UTC. Only a test has
/// another one than that of the system.
#[derive(Clone)]
pub struct Clock(Arc<dyn Fn() -> u64 + Send + Sync>);

impl Clock {
    /// A clock that `read` reads.
    pub fn new(read: impl Fn() -> u64 + Send + Sync + 'static) -> Self {
        Self(Arc::new(read))
    }

    pub(crate) fn now(&self) -> u64 {
        (self.0)()
    }
}

impl Default for Clock {
    fn default() -> Self {
        Self::new(|| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            u64::try_from(now.as_millis()).unwrap_or(u64::MAX)
        })
    }
}

impl fmt::Debug for Clock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Clock({})", self.now())
    }
}

/// A time as RFC 3339 has it, in UTC. Whole seconds have no fraction.
pub(crate) fn to_text(ms: u64) -> String {
    let time = OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000);
    time.ok().and_then(|time| time.format(&Rfc3339).ok()).unwrap_or_default()
}

/// The other way round.
pub(crate) fn from_text(text: &str) -> Option<u64> {
    let time = OffsetDateTime::parse(text, &Rfc3339).ok()?;
    u64::try_from(time.unix_timestamp_nanos() / 1_000_000).ok()
}

/// The day of a time in UTC, as days since 1970.
pub(crate) const fn day(ms: u64) -> u64 {
    ms / crate::model::DAY_MS
}

/// The day that `YYYY-MM-DD` names.
pub(crate) fn day_from_text(text: &str) -> Option<u64> {
    from_text(&format!("{text}T00:00:00Z")).map(day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_written_and_read_as_rfc_3339() {
        assert_eq!(to_text(1_798_034_551_000), "2026-12-23T14:02:31Z");
        assert_eq!(from_text("2026-12-23T14:02:31.250Z"), Some(1_798_034_551_250));
        assert_eq!(from_text("2026-12-23T15:02:31+01:00"), Some(1_798_034_551_000));
        assert_eq!(from_text("2026-12-23"), None);
        assert_eq!(day_from_text("2026-12-23"), Some(day(1_798_034_551_000)));
        assert_eq!(day_from_text("23.12.2026"), None);
    }
}
