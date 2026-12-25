// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The operator's file of rules.

use std::collections::BTreeMap;
use std::path::Path;

use consent::{About, Level, Parties, Purpose, PurposeRule, Rules};
use serde::Deserialize;

use crate::crypto::{Hash, hash};
use crate::{Error, files};

/// The file. A name that is not here is refused, so a misspelt rule cannot be
/// a missing one.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u64,
    operator: Option<String>,
    #[serde(default)]
    purpose: BTreeMap<String, Entry>,
    #[serde(default)]
    recipient: BTreeMap<String, RecipientEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipientEntry {
    name: String,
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
    text: Option<String>,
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

/// The rules, and the words with which a message shows a request.
#[derive(Debug, Clone)]
pub struct RulesFile {
    /// The rules.
    pub(crate) rules: Rules,
    /// Who asks, in a message.
    pub(crate) operator: Option<String>,
    texts: BTreeMap<Purpose, String>,
    recipients: BTreeMap<String, String>,
    /// Of the file, to see whether it was changed.
    pub(crate) hash: Hash,
}

/// The longest name or text that a message shows, in bytes.
const MAX_TEXT: usize = 200;

/// Text that somebody reads on a telephone: short, and on one line.
fn shown(what: &str, text: String) -> Result<String, String> {
    if text.is_empty() || text.len() > MAX_TEXT || text.chars().any(char::is_control) {
        return Err(format!("{what}: a text has 1 to {MAX_TEXT} bytes on one line"));
    }
    Ok(text)
}

impl RulesFile {
    /// Reads the file at `path`.
    ///
    /// # Errors
    ///
    /// If the file cannot be read, has a name that is not known, or if the rules are
    /// refused.
    pub fn read(path: &Path) -> Result<Self, Error> {
        let of_file = |error: String| Error::new(format!("{}: {error}", path.display()));
        Self::parse(&files::read(path)?).map_err(of_file)
    }

    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let file: File = toml::from_str(text).map_err(|error| files::toml_error(text, &error))?;
        let (mut purposes, mut texts) = (BTreeMap::new(), BTreeMap::new());
        for (name, entry) in file.purpose {
            let purpose: Purpose = name.parse().map_err(|error| format!("{name:?}: {error}"))?;
            let rule = entry.rule().map_err(|error| format!("{name}: {error}"))?;
            if let Some(text) = entry.text {
                texts.insert(purpose.clone(), shown(&name, text)?);
            }
            purposes.insert(purpose, rule);
        }
        let mut recipients = BTreeMap::new();
        for (word, entry) in file.recipient {
            // The same characters as a purpose has.
            word.parse::<Purpose>().map_err(|_| {
                format!("recipient {word:?}: it is 1 to 64 of the characters a-z, 0-9, _, . and -")
            })?;
            let name = shown(&word, entry.name)?;
            recipients.insert(word, name);
        }
        Ok(Self {
            rules: Rules::new(file.version, purposes).map_err(|error| error.to_string())?,
            operator: file.operator.map(|name| shown("operator", name)).transpose()?,
            texts,
            recipients,
            hash: hash(&[text.as_bytes()]),
        })
    }

    /// The rules.
    #[must_use]
    pub const fn rules(&self) -> &Rules {
        &self.rules
    }

    /// What a message says of a purpose.
    pub(crate) fn text<'a>(&'a self, purpose: &'a Purpose) -> &'a str {
        self.texts.get(purpose).map_or(purpose.as_str(), String::as_str)
    }

    /// The name of a recipient in a message.
    pub(crate) fn recipient<'a>(&'a self, word: &'a str) -> &'a str {
        self.recipients.get(word).map_or(word, String::as_str)
    }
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
        let file = RulesFile::parse(&format!("version = 1\n[purpose.x]\n{text}"));
        *file
            .expect("good rules")
            .rules
            .get(&"x".parse().expect("a good purpose"))
            .expect("the rule")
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
            ("version = 1\n[purpose.x]\nabout = 'voice'", "participant"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 4", "no level 4"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 3", "only the levels 0, 1 and 2"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 1", "allow_weak"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nlevel = 0", "allow_weak"),
            ("version = 1\n[purpose.x]\nabout = 'person'\nmax_age_s = 901", "at most 900"),
            ("version = 1\n[purpose.Share]\nabout = 'person'", "a-z"),
            ("version = 1\noperator = \"a\\nb\"", "one line"),
            ("version = 1\n[recipient.Acme]\nname = 'Acme'", "a-z"),
            ("version = 1\n[recipient.acme]\nname = ''", "acme"),
        ] {
            let message = RulesFile::parse(text).expect_err(text);
            assert!(message.contains(expected), "{text}\n{message}");
        }
    }
}
