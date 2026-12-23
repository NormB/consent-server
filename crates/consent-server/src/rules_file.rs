// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The operator's file of rules.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use consent::{About, Level, Parties, PurposeRule, Rules};
use serde::Deserialize;

/// The file. A name that is not here is refused, so a misspelt rule cannot be
/// a missing one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u64,
    #[serde(default)]
    purpose: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    about: AboutName,
    level: Option<u8>,
    parties: Option<PartiesName>,
    max_age_s: Option<u64>,
    refuse_same_number: Option<bool>,
    allow_weak: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum AboutName {
    Participant,
    Person,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum PartiesName {
    All,
    One,
}

pub fn read(path: &Path) -> Result<Rules, Box<dyn Error>> {
    parse(&std::fs::read_to_string(path)?)
}

fn parse(text: &str) -> Result<Rules, Box<dyn Error>> {
    let file: File = toml::from_str(text)?;
    let mut purposes = BTreeMap::new();
    for (name, entry) in file.purpose {
        let rule = entry.rule().map_err(|error| format!("{name}: {error}"))?;
        purposes.insert(name.parse().map_err(|error| format!("{name:?}: {error}"))?, rule);
    }
    Ok(Rules::new(file.version, purposes)?)
}

impl Entry {
    fn rule(&self) -> Result<PurposeRule, String> {
        let mut rule = PurposeRule::new(match self.about {
            AboutName::Participant => About::Participant,
            AboutName::Person => About::Person,
        });
        if let Some(number) = self.level {
            rule.level = Level::from_number(number)
                .ok_or_else(|| format!("there is no level {number}, only 0 to 3"))?;
        }
        match self.parties {
            Some(PartiesName::All) => rule.parties = Parties::All,
            Some(PartiesName::One) => rule.parties = Parties::One,
            None => {}
        }
        rule.max_age_s = self.max_age_s.unwrap_or(rule.max_age_s);
        rule.refuse_same_number = self.refuse_same_number.unwrap_or(rule.refuse_same_number);
        rule.allow_weak = self.allow_weak.unwrap_or(rule.allow_weak);
        Ok(rule)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(text: &str) -> PurposeRule {
        let rules = parse(&format!("version = 1\n[purpose.x]\n{text}")).expect("good rules");
        *rules.get(&"x".parse().expect("a good purpose")).expect("the rule")
    }

    #[test]
    fn what_is_left_out_has_the_default() {
        assert_eq!(rule("about = 'person'"), PurposeRule::new(About::Person));
        assert_eq!(rule("about = 'participant'"), PurposeRule::new(About::Participant));
    }

    #[test]
    fn what_is_written_is_taken() {
        let mut expected = PurposeRule::new(About::Person);
        expected.level = Level::Claimed;
        expected.parties = Parties::One;
        expected.max_age_s = 300;
        expected.refuse_same_number = true;
        expected.allow_weak = true;
        let text = "about = 'person'\nlevel = 0\nparties = 'one'\nmax_age_s = 300\n\
                    refuse_same_number = true\nallow_weak = true";
        assert_eq!(rule(text), expected);
    }

    #[test]
    fn a_wrong_file_is_refused_and_the_message_says_what_is_wrong() {
        for (text, expected) in [
            ("", "version"),
            ("version = 1\nfail_open = true", "fail_open"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevle = 0", "levle"),
            ("version = 1\n[purpose.x]\nlevel = 0", "about"),
            ("version = 1\n[purpose.x]\nabout = 'voice'", "voice"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 4", "no level 4"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 3", "only the levels 0 and 2"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 1", "only the levels 0 and 2"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 0", "allow_weak"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nmax_age_s = 901", "at most 900"),
            ("version = 1\n[purpose.Share]\nabout = 'person'", "a-z"),
        ] {
            let message = parse(text).expect_err(text).to_string();
            assert!(message.contains(expected), "{text}\n{message}");
        }
    }
}
