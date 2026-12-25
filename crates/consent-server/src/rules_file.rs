// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The operator's file of rules.

use std::collections::{BTreeMap, BTreeSet};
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
    #[serde(default)]
    prompt: Vec<PromptEntry>,
    #[serde(default)]
    keep: Keep,
}

/// How many days something stays when it is needed no more. Without a number it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Keep {
    /// Call-IDs and the codes of numbers, after the call.
    pub(crate) call_days: Option<u64>,
    /// Everything about a call, after its last yes or no has ended.
    pub(crate) record_days: Option<u64>,
}

/// The longest time in `[keep]`: ten years.
const MAX_KEEP: u64 = 3650;

/// A text that is played or read to somebody, and what it asks for.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PromptEntry {
    id: String,
    version: u32,
    purposes: Vec<String>,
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
    /// For each text, by its id and version, the purposes that it names.
    prompts: BTreeMap<(String, u32), BTreeSet<Purpose>>,
    pub(crate) keep: Keep,
    /// Of the file, to see whether it was changed.
    pub(crate) hash: Hash,
}

/// A use for which this version has no rule: a yes in a call is not enough for it.
const VOICEPRINT: &str = "voiceprint";

/// What was said is one thing, as sound or as text. So a rule for `transcribe` that makes
/// the text easier to get than the sound is refused.
fn check_transcribe(purposes: &BTreeMap<Purpose, PurposeRule>) -> Result<(), String> {
    let rule = |name: &str| purposes.iter().find(|(purpose, _)| purpose.as_str() == name);
    let Some((_, text)) = rule("transcribe") else { return Ok(()) };
    let why = "what was said is one thing, as sound or as text";
    let Some((_, sound)) = rule("record") else {
        return Err(format!("transcribe: it needs a rule for record too: {why}"));
    };
    let mut weaker = Vec::new();
    if text.about == About::Participant && sound.about == About::Person {
        weaker.push("it is about the participant, and record about the person".to_owned());
    }
    if text.level < sound.level {
        let (text, sound) = (text.level.number(), sound.level.number());
        weaker.push(format!("level is {text}, and {sound} for record"));
    }
    if text.parties == Parties::One && sound.parties == Parties::All {
        weaker.push("parties is one, and all for record".to_owned());
    }
    if text.max_age_s > sound.max_age_s {
        weaker.push(format!("max_age_s is {}, and {} for record", text.max_age_s, sound.max_age_s));
    }
    if sound.refuse_same_number && !text.refuse_same_number {
        weaker.push("refuse_same_number is false, and true for record".to_owned());
    }
    if weaker.is_empty() {
        return Ok(());
    }
    Err(format!("transcribe: its rule is weaker than that of record: {}. {why}", weaker.join("; ")))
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
            if name == VOICEPRINT {
                return Err(format!(
                    "{name}: this version has no rule for voice prints: a yes in a call is not \
                     enough for one"
                ));
            }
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
        let Keep { call_days, record_days } = file.keep;
        for (name, days) in [("call_days", call_days), ("record_days", record_days)] {
            if days.is_some_and(|days| !(1..=MAX_KEEP).contains(&days)) {
                return Err(format!("keep: {name} is 1 to {MAX_KEEP}"));
            }
        }
        let mut prompts = BTreeMap::new();
        for PromptEntry { id, version, purposes: named } in file.prompt {
            let id = shown("prompt", id)?;
            let mut all = BTreeSet::new();
            for name in named {
                let known = purposes.keys().find(|purpose| purpose.as_str() == name);
                let known = known.ok_or_else(|| {
                    format!("prompt {id:?}: there is no rule for the purpose {name:?}")
                })?;
                all.insert(known.clone());
            }
            if all.is_empty() {
                return Err(format!("prompt {id:?}: it names no purpose"));
            }
            if prompts.insert((id.clone(), version), all).is_some() {
                return Err(format!("prompt {id:?}: version {version} is there twice"));
            }
        }
        let rules = Rules::new(file.version, purposes).map_err(|error| error.to_string())?;
        check_transcribe(&rules.iter().map(|(name, rule)| (name.clone(), *rule)).collect())?;
        Ok(Self {
            rules,
            operator: file.operator.map(|name| shown("operator", name)).transpose()?,
            texts,
            recipients,
            prompts,
            keep: file.keep,
            hash: hash(&[text.as_bytes()]),
        })
    }

    /// The rules.
    #[must_use]
    pub const fn rules(&self) -> &Rules {
        &self.rules
    }

    /// The texts that are played or read to somebody, each with its id, its version and the
    /// purposes that it names.
    pub fn prompts(&self) -> impl Iterator<Item = (&str, u32, impl Iterator<Item = &Purpose>)> {
        self.prompts.iter().map(|((id, version), named)| (id.as_str(), *version, named.iter()))
    }

    /// What the file leaves open, as a warning at each start.
    #[must_use]
    pub fn gaps(&self) -> Vec<&'static str> {
        let mut gaps = Vec::new();
        if self.prompts.is_empty() {
            gaps.push(
                "the rules name no [[prompt]]: a yes counts for each purpose that the switchboard \
                 sends, whatever the text asked for",
            );
        }
        if self.keep.call_days.is_none() {
            gaps.push(
                "the rules have no call_days in [keep]: Call-IDs and the codes of numbers stay for \
                 ever",
            );
        }
        if self.keep.record_days.is_none() {
            gaps.push("the rules have no record_days in [keep]: what was agreed to stays for ever");
        }
        gaps
    }

    /// How many days Call-IDs and the codes of numbers stay after the call, and everything about
    /// it after its last yes or no has ended. `None`: they stay.
    #[must_use]
    pub const fn keep_days(&self) -> (Option<u64>, Option<u64>) {
        (self.keep.call_days, self.keep.record_days)
    }

    /// Whether a yes to this text can be one to this purpose.
    pub(crate) fn is_asked_by(&self, id: &str, version: u32, purpose: &Purpose) -> bool {
        self.prompts.is_empty()
            || self
                .prompts
                .get(&(id.to_owned(), version))
                .is_some_and(|named| named.contains(purpose))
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
            ("version = 1\n[[prompt]]\nid = 'a'\npurposes = ['x']", "version"),
            ("version = 1\n[[prompt]]\nid = 'a'\nversion = 1\npurposes = []", "no purpose"),
            ("version = 1\n[[prompt]]\nid = 'a'\nversion = 1\npurposes = ['x']", "\"x\""),
            ("version = 1\n[keep]\ncall_days = 0", "call_days"),
            ("version = 1\n[keep]\nrecord_days = 3651", "record_days"),
            ("version = 1\n[keep]\ndays = 1", "days"),
            (
                "version = 1\n[purpose.x]\nabout = 'person'\n\
                 [[prompt]]\nid = 'a'\nversion = 1\npurposes = ['x']\n\
                 [[prompt]]\nid = 'a'\nversion = 1\npurposes = ['x']",
                "twice",
            ),
        ] {
            let message = RulesFile::parse(text).expect_err(text);
            assert!(message.contains(expected), "{text}\n{message}");
        }
    }

    #[test]
    fn a_transcript_is_never_easier_to_get_than_the_recording() {
        let parse = |record: &str, transcribe: &str| {
            RulesFile::parse(&format!(
                "version = 1\n[purpose.record]\n{record}\n[purpose.transcribe]\n{transcribe}"
            ))
        };
        let (line, person) = ("about = 'participant'", "about = 'person'");
        for (record, transcribe) in [
            (line.to_owned(), line.to_owned()),
            // Harder is good, in each way.
            (line.to_owned(), person.to_owned()),
            (format!("{line}\nparties = 'one'"), line.to_owned()),
            (line.to_owned(), format!("{line}\nlevel = 1\nmax_age_s = 10")),
            (line.to_owned(), format!("{line}\nrefuse_same_number = true")),
        ] {
            assert!(parse(&record, &transcribe).is_ok(), "{record}\n{transcribe}");
        }
        for (record, transcribe, expected) in [
            (person.to_owned(), format!("{line}\nlevel = 2\nmax_age_s = 0"), "about the person"),
            (format!("{line}\nlevel = 1"), line.to_owned(), "level is 0, and 1"),
            (line.to_owned(), format!("{line}\nparties = 'one'"), "parties is one, and all"),
            (line.to_owned(), format!("{line}\nmax_age_s = 61"), "max_age_s is 61, and 60"),
            (
                format!("{line}\nrefuse_same_number = true"),
                line.to_owned(),
                "refuse_same_number is false, and true",
            ),
        ] {
            let message = parse(&record, &transcribe).expect_err(&transcribe);
            assert!(message.starts_with("transcribe: its rule is weaker"), "{message}");
            // This reason, and no other one.
            assert!(message.contains(expected) && !message.contains(';'), "{message}");
        }
        let alone = "version = 1\n[purpose.transcribe]\nabout = 'participant'";
        let message = RulesFile::parse(alone).expect_err("refused");
        assert!(message.contains("transcribe: it needs a rule for record too"), "{message}");
    }

    #[test]
    fn a_voice_print_has_no_rule() {
        let text = "version = 1\n[purpose.voiceprint]\nabout = 'person'";
        let message = RulesFile::parse(text).expect_err("refused");
        assert!(message.starts_with("voiceprint: "), "{message}");
    }
}
