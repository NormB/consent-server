// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the operator asks for, for each purpose.

use std::collections::BTreeMap;
use std::fmt;

use crate::evidence::Level;
use crate::model::Purpose;

/// The longest time for which a yes may be used without asking again: 15
/// minutes, in seconds.
pub const MAX_AGE_LIMIT_S: u64 = 15 * 60;

/// Whose yes a purpose needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum About {
    /// The line in this conversation, whoever speaks on it. For recording it.
    Participant,
    /// A known person. For what touches more than this conversation, or
    /// leaves the operator.
    Person,
}

/// How many of the people in a conversation have to agree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Parties {
    /// Each of them.
    All,
    /// One is enough. A no of any other still counts.
    One,
}

/// The rule for one purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct PurposeRule {
    /// Whose yes it needs.
    pub about: About,
    /// The lowest level that is enough.
    pub level: Level,
    /// How many have to agree.
    pub parties: Parties,
    /// For how many seconds a yes may be used. 0: ask before each act.
    pub max_age_s: u64,
    /// Refuses a confirmation by the number that is calling, whose method is
    /// `same-number`.
    pub refuse_same_number: bool,
    /// Lets a purpose about a person have a level below 2. At level 0 whoever says
    /// that person's name can agree for them, and at level 1 whoever has their
    /// telephone.
    pub allow_weak: bool,
}

impl PurposeRule {
    /// The defaults: all parties; for a participant level 0 and 60 seconds,
    /// for a person level 2 and a question before each act.
    #[must_use]
    pub fn new(about: About) -> Self {
        let (level, max_age_s) = match about {
            About::Participant => (Level::Claimed, 60),
            About::Person => (Level::ContactConfirmed, 0),
        };
        Self {
            about,
            level,
            parties: Parties::All,
            max_age_s,
            refuse_same_number: false,
            allow_weak: false,
        }
    }
}

/// Why a set of rules is refused.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RuleError {
    /// The purpose asks for a level that no evidence gives: 3.
    LevelNotAvailable(Purpose),
    /// The purpose is about a person, has a level below 2, and does not say that
    /// this is meant.
    Weak(Purpose),
    /// The purpose lets a yes live longer than [`MAX_AGE_LIMIT_S`].
    MaxAgeTooLong(Purpose),
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LevelNotAvailable(purpose) => {
                write!(f, "{purpose}: only the levels 0, 1 and 2 are available")
            }
            Self::Weak(purpose) => {
                write!(f, "{purpose}: about a person, a level below 2 needs allow_weak")
            }
            Self::MaxAgeTooLong(purpose) => {
                write!(f, "{purpose}: a yes may be used for at most {MAX_AGE_LIMIT_S} seconds")
            }
        }
    }
}

impl std::error::Error for RuleError {}

/// The rules of an operator. A purpose that is not in them is never allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    version: u64,
    purposes: BTreeMap<Purpose, PurposeRule>,
}

impl Rules {
    /// Checks the rules. Each decision names their `version`.
    ///
    /// # Errors
    ///
    /// If a purpose asks for level 3 or for a longer age than
    /// [`MAX_AGE_LIMIT_S`], or if it is about a person, below level 2, without
    /// [`PurposeRule::allow_weak`].
    pub fn new(version: u64, purposes: BTreeMap<Purpose, PurposeRule>) -> Result<Self, RuleError> {
        for (purpose, rule) in &purposes {
            if rule.level == Level::IdentityChecked {
                return Err(RuleError::LevelNotAvailable(purpose.clone()));
            }
            if is_weak(rule) && !rule.allow_weak {
                return Err(RuleError::Weak(purpose.clone()));
            }
            if rule.max_age_s > MAX_AGE_LIMIT_S {
                return Err(RuleError::MaxAgeTooLong(purpose.clone()));
            }
        }
        Ok(Self { version, purposes })
    }

    /// The version that the operator gave.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The rule for a purpose, if it has one.
    #[must_use]
    pub fn get(&self, purpose: &Purpose) -> Option<&PurposeRule> {
        self.purposes.get(purpose)
    }

    /// Each purpose with its rule, in the order of the names.
    pub fn iter(&self) -> impl Iterator<Item = (&Purpose, &PurposeRule)> {
        self.purposes.iter()
    }

    /// The purposes about a person below level 2. An operator should be told about
    /// them at each start.
    pub fn weak(&self) -> impl Iterator<Item = &Purpose> {
        self.purposes.iter().filter(|(_, rule)| is_weak(rule)).map(|(purpose, _)| purpose)
    }
}

fn is_weak(rule: &PurposeRule) -> bool {
    rule.about == About::Person && rule.level < Level::ContactConfirmed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(rule: PurposeRule) -> Result<Rules, RuleError> {
        Rules::new(1, BTreeMap::from([(purpose(), rule)]))
    }

    fn purpose() -> Purpose {
        "share".parse().expect("a good purpose")
    }

    #[test]
    fn a_level_out_of_reach_and_a_long_life_are_refused() {
        let good = PurposeRule::new(About::Person);
        assert!(rules(good).is_ok());
        {
            let level = Level::IdentityChecked;
            for about in [About::Participant, About::Person] {
                assert_eq!(
                    rules(PurposeRule { level, allow_weak: true, ..PurposeRule::new(about) }),
                    Err(RuleError::LevelNotAvailable(purpose()))
                );
            }
        }
        assert!(rules(PurposeRule { max_age_s: 900, ..good }).is_ok());
        assert_eq!(
            rules(PurposeRule { max_age_s: 901, ..good }),
            Err(RuleError::MaxAgeTooLong(purpose()))
        );
    }

    #[test]
    fn a_purpose_about_a_person_below_level_2_has_to_be_meant() {
        for (about, level, weak) in [
            (About::Person, Level::Claimed, 1),
            (About::Person, Level::NumberAttested, 1),
            (About::Person, Level::ContactConfirmed, 0),
            (About::Participant, Level::NumberAttested, 0),
            (About::Participant, Level::Claimed, 0),
        ] {
            let rule = PurposeRule { level, ..PurposeRule::new(about) };
            assert_eq!(rules(rule).is_ok(), weak == 0, "{about:?} {level:?}");
            let meant = rules(PurposeRule { allow_weak: true, ..rule }).expect("good rules");
            assert_eq!(meant.weak().count(), weak, "{about:?} {level:?}");
        }
    }
}
