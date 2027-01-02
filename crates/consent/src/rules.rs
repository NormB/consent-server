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
#[derive(Debug, Clone, PartialEq, Eq)]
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
    /// What it is made from, such as `record` for a transcript. A no to the source is a no to
    /// this too, until a yes to this one in a later answer, and a yes holds only while that to
    /// the source does. The rule may not be weaker than that of the source.
    pub from: Option<Purpose>,
    /// Whether each party who agrees needs a yes to the source that holds too, as for a transcript: who
    /// did not agree to the recording did not agree to its text. Without it nobody has to be asked for
    /// the source. What is made from this purpose needs that yes too.
    pub needs_source: bool,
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
            from: None,
            needs_source: false,
        }
    }

    /// In what this rule is easier to meet than that of its source.
    fn weaknesses(&self, source: &Self) -> Vec<Weakness> {
        let mut found = Vec::new();
        if self.about == About::Participant && source.about == About::Person {
            found.push(Weakness::About);
        }
        if self.level < source.level {
            found.push(Weakness::Level { has: self.level, needs: source.level });
        }
        if self.parties == Parties::One && source.parties == Parties::All {
            found.push(Weakness::Parties);
        }
        if self.max_age_s > source.max_age_s {
            found.push(Weakness::MaxAge { has: self.max_age_s, needs: source.max_age_s });
        }
        if source.refuse_same_number && !self.refuse_same_number {
            found.push(Weakness::SameNumber);
        }
        found
    }
}

/// In what the rule of a purpose is weaker than that of its [source](PurposeRule::from).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Weakness {
    /// It is about a participant, and the source about a person.
    About,
    /// It asks for a lower level.
    Level {
        /// The level of this rule.
        has: Level,
        /// That of the source.
        needs: Level,
    },
    /// One party is enough, and the source needs all.
    Parties,
    /// A yes may be used for longer.
    MaxAge {
        /// The seconds of this rule.
        has: u64,
        /// Those of the source.
        needs: u64,
    },
    /// It takes a confirmation by the number that is calling, and the source does not.
    SameNumber,
}

impl Weakness {
    fn write(self, source: &Purpose, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::About => {
                write!(f, "it is about the participant, and {source} about the person")
            }
            Self::Level { has, needs } => {
                write!(f, "level is {}, and {} for {source}", has.number(), needs.number())
            }
            Self::Parties => write!(f, "parties is one, and all for {source}"),
            Self::MaxAge { has, needs } => {
                write!(f, "max_age_s is {has}, and {needs} for {source}")
            }
            Self::SameNumber => {
                write!(f, "refuse_same_number is false, and true for {source}")
            }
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
    /// The purpose is made from one that has no rule.
    SourceMissing {
        /// The purpose.
        purpose: Purpose,
        /// What it is made from.
        source: Purpose,
    },
    /// The purpose is made from itself, by way of others or not.
    Circle(Purpose),
    /// The purpose would be easier to get than what it is made from.
    WeakerThanSource {
        /// The purpose.
        purpose: Purpose,
        /// What it is made from.
        source: Purpose,
        /// Everything in which it is weaker.
        weaknesses: Vec<Weakness>,
    },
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
            Self::SourceMissing { purpose, source } => {
                write!(f, "{purpose}: it is made from {source}, and {source} has no rule")
            }
            Self::Circle(purpose) => write!(f, "{purpose}: it is made from itself"),
            Self::WeakerThanSource { purpose, source, weaknesses } => {
                write!(
                    f,
                    "{purpose}: its rule is weaker than that of {source}, from which it is made"
                )?;
                for (count, weakness) in weaknesses.iter().enumerate() {
                    f.write_str(if count == 0 { ": " } else { "; " })?;
                    weakness.write(source, f)?;
                }
                Ok(())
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
    /// [`PurposeRule::allow_weak`]. If it is made from one without a rule, from itself, or from
    /// one whose rule is stronger.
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
        for (purpose, rule) in &purposes {
            let Some(source) = &rule.from else { continue };
            let Some(source_rule) = purposes.get(source) else {
                let (purpose, source) = (purpose.clone(), source.clone());
                return Err(RuleError::SourceMissing { purpose, source });
            };
            let weaknesses = rule.weaknesses(source_rule);
            if !weaknesses.is_empty() {
                let (purpose, source) = (purpose.clone(), source.clone());
                return Err(RuleError::WeakerThanSource { purpose, source, weaknesses });
            }
        }
        let rules = Self { version, purposes };
        for purpose in rules.purposes.keys() {
            // A way without a circle has fewer steps than there are purposes.
            if rules.sources(purpose).nth(rules.purposes.len() - 1).is_some() {
                return Err(RuleError::Circle(purpose.clone()));
            }
        }
        Ok(rules)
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

    /// What a purpose is made from, and what that is made from, with their rules. The nearest
    /// one comes first.
    pub fn sources<'a>(
        &'a self,
        purpose: &Purpose,
    ) -> impl Iterator<Item = (&'a Purpose, &'a PurposeRule)> {
        std::iter::successors(self.source(purpose), |(source, _)| self.source(source))
    }

    fn source<'a>(&'a self, purpose: &Purpose) -> Option<(&'a Purpose, &'a PurposeRule)> {
        self.purposes.get_key_value(self.purposes.get(purpose)?.from.as_ref()?)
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
        assert!(rules(good.clone()).is_ok());
        {
            let level = Level::IdentityChecked;
            for about in [About::Participant, About::Person] {
                assert_eq!(
                    rules(PurposeRule { level, allow_weak: true, ..PurposeRule::new(about) }),
                    Err(RuleError::LevelNotAvailable(purpose()))
                );
            }
        }
        assert!(rules(PurposeRule { max_age_s: 900, ..good.clone() }).is_ok());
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
            assert_eq!(rules(rule.clone()).is_ok(), weak == 0, "{about:?} {level:?}");
            let meant = rules(PurposeRule { allow_weak: true, ..rule }).expect("good rules");
            assert_eq!(meant.weak().count(), weak, "{about:?} {level:?}");
        }
    }

    #[test]
    fn what_is_made_from_something_is_never_easier_to_get() {
        let named = |name: &str| name.parse::<Purpose>().expect("a good purpose");
        let from = |mut rule: PurposeRule, source: &str| {
            rule.from = Some(named(source));
            rule
        };
        let make = |purposes: &[(&str, &PurposeRule)]| {
            let purposes = purposes.iter().map(|(name, rule)| (named(name), (*rule).clone()));
            Rules::new(1, purposes.collect())
        };
        let (line, person) =
            (PurposeRule::new(About::Participant), PurposeRule::new(About::Person));
        let one = PurposeRule { parties: Parties::One, ..line.clone() };
        let attested = PurposeRule { level: Level::NumberAttested, ..line.clone() };
        let strict = PurposeRule { refuse_same_number: true, ..line.clone() };
        let long = PurposeRule { max_age_s: 61, ..line.clone() };
        let of_line = PurposeRule { level: Level::ContactConfirmed, max_age_s: 0, ..line.clone() };
        // As strong as the source, or stronger.
        for (source, rule) in [
            (&line, &line),
            (&line, &person),
            (&line, &attested),
            (&line, &strict),
            (&one, &line),
            (&long, &line),
        ] {
            let text = from(rule.clone(), "record");
            assert!(make(&[("record", source), ("text", &text)]).is_ok(), "{source:?} {rule:?}");
        }
        let (claimed, checked) = (Level::Claimed, Level::NumberAttested);
        for (source, rule, weakness) in [
            (&person, &of_line, Weakness::About),
            (&attested, &line, Weakness::Level { has: claimed, needs: checked }),
            (&line, &one, Weakness::Parties),
            (&line, &long, Weakness::MaxAge { has: 61, needs: 60 }),
            (&strict, &line, Weakness::SameNumber),
        ] {
            let text = from(rule.clone(), "record");
            let expected = RuleError::WeakerThanSource {
                purpose: named("text"),
                source: named("record"),
                weaknesses: vec![weakness],
            };
            assert_eq!(make(&[("record", source), ("text", &text)]), Err(expected));
        }
    }

    #[test]
    fn a_source_needs_a_rule_and_leads_to_no_circle() {
        let named = |name: &str| name.parse::<Purpose>().expect("a good purpose");
        let from = |source: Option<&str>| PurposeRule {
            from: source.map(named),
            ..PurposeRule::new(About::Participant)
        };
        let make = |purposes: &[(&str, Option<&str>)]| {
            let purposes = purposes.iter().map(|(name, source)| (named(name), from(*source)));
            Rules::new(1, purposes.collect())
        };
        let chain = [("a", Some("b")), ("b", Some("c")), ("c", None), ("d", None)];
        let good = make(&chain).expect("good rules");
        let sources = |name| good.sources(&named(name)).map(|(name, _)| name.as_str()).collect();
        let (of_a, of_c): (Vec<_>, Vec<_>) = (sources("a"), sources("c"));
        assert_eq!((of_a, of_c), (vec!["b", "c"], vec![]));
        let missing = RuleError::SourceMissing { purpose: named("a"), source: named("b") };
        assert_eq!(make(&[("a", Some("b"))]), Err(missing));
        assert_eq!(make(&[("a", Some("a"))]), Err(RuleError::Circle(named("a"))));
        let round = [("a", Some("b")), ("b", Some("c")), ("c", Some("b"))];
        assert_eq!(make(&round), Err(RuleError::Circle(named("a"))));
    }
}
