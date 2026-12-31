// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Who may ask for what: the file of tokens. It has their hashes, so whoever
//! reads it cannot use them.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::crypto::{base64url, hash, random};
use crate::{Error, files};

/// What a token is good for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Right {
    /// Reports what happens in a call: who is there, key presses. For the
    /// switchboard.
    Evidence,
    /// Delivers the answers of contacts. For the program that has the messages.
    Reply,
    /// Asks "may I?". For a recorder, and for whatever uses a conversation.
    Ask,
    /// Looks after recordings: sees which calls there are, and when the needed
    /// consent was there. For the gate.
    Record,
    /// Withdraws and disputes.
    Stop,
    /// Changes the contacts of people, and erases people. For the customer system.
    Contacts,
    /// Closes disputes, and opens the server after a restore. For named staff.
    Resolve,
    /// Reads the journal, and who relied on a record.
    Audit,
}

impl Right {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Evidence => "evidence",
            Self::Reply => "reply",
            Self::Ask => "ask",
            Self::Record => "record",
            Self::Stop => "stop",
            Self::Contacts => "contacts",
            Self::Resolve => "resolve",
            Self::Audit => "audit",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    token: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    sha384: String,
    rights: Vec<Right>,
    #[serde(default)]
    agent: bool,
    recorder: Option<String>,
}

/// Somebody with a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Caller {
    pub(crate) name: String,
    rights: Vec<Right>,
    /// The one recorder that it speaks for.
    pub(crate) recorder: Option<String>,
}

impl Caller {
    pub(crate) fn may(&self, right: Right) -> bool {
        self.rights.contains(&right)
    }
}

/// The tokens that the server takes, by their hash.
#[derive(Debug, Default)]
pub(crate) struct Tokens(BTreeMap<String, Caller>);

/// A name that is part of an answer or of an address.
pub(crate) fn check_word(what: &str, word: &str) -> Result<(), Error> {
    let is_good = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-');
    if (1..=64).contains(&word.len()) && word.chars().all(is_good) {
        return Ok(());
    }
    Err(Error::new(format!("{what} has 1 to 64 letters, digits, _, . and -")))
}

fn check_recorder(name: &str, rights: &[Right], recorder: Option<&str>) -> Result<(), Error> {
    let Some(recorder) = recorder else { return Ok(()) };
    check_word("the name of the recorder", recorder)?;
    if rights.contains(&Right::Record) {
        return Ok(());
    }
    Err(Error::new(format!("token {name:?}: a recorder needs the right record")))
}

/// Whoever can report a call and also change contacts or deliver replies can make
/// up a person who agrees.
fn check(name: &str, rights: &[Right], agent: bool) -> Result<(), Error> {
    let wrong = |text: String| Err(Error::new(format!("token {name:?}: {text}")));
    if name.is_empty() || name.len() > 64 || !name.chars().all(|c| c.is_ascii_graphic()) {
        return wrong("a name has 1 to 64 visible ASCII characters and no space".to_owned());
    }
    if rights.is_empty() {
        return wrong("it has no right".to_owned());
    }
    if rights.contains(&Right::Evidence) {
        for other in [Right::Contacts, Right::Reply] {
            if rights.contains(&other) {
                return wrong(format!(
                    "one token must not have both evidence and {}: it could make up somebody who \
                     agrees",
                    other.as_str()
                ));
            }
        }
    }
    let of_agents = |right: &Right| matches!(right, Right::Ask | Right::Stop);
    if let Some(right) = rights.iter().find(|right| agent && !of_agents(right)) {
        return wrong(format!(
            "an AI agent may ask and stop, and nothing else: not {}",
            right.as_str()
        ));
    }
    Ok(())
}

impl Tokens {
    pub(crate) fn read(path: &Path) -> Result<Self, Error> {
        let of_file = |error: String| Error::new(format!("{}: {error}", path.display()));
        Self::parse(&files::read_private(path)?).map_err(of_file)
    }

    fn parse(text: &str) -> Result<Self, String> {
        let file: File = toml::from_str(text).map_err(|error| files::toml_error(text, &error))?;
        let mut tokens = BTreeMap::new();
        let mut names = Vec::new();
        for Entry { name, sha384, rights, agent, recorder } in file.token {
            check(&name, &rights, agent)
                .and_then(|()| check_recorder(&name, &rights, recorder.as_deref()))
                .map_err(|error| error.to_string())?;
            if names.contains(&name) {
                return Err(format!("token {name:?} is there twice"));
            }
            names.push(name.clone());
            tokens.insert(sha384, Caller { name, rights, recorder });
        }
        Ok(Self(tokens))
    }

    pub(crate) fn find(&self, token: &str) -> Option<&Caller> {
        // Of a token with 256 random bits, a hash is as good as a slow one.
        self.0.get(&base64url(&hash(&[token.as_bytes()])))
    }
}

/// Makes a token, adds its hash to the file at `path`, and returns the token. It is
/// in no file. An `agent` is a program with AI: it may ask and stop. With `recorder` it speaks for the
/// calls of this one alone, and can say that a file of them is gone.
///
/// # Errors
///
/// If one token would have rights that nobody may have together, if the name is
/// taken, or if the file cannot be written.
pub fn create_token(
    path: &Path,
    name: &str,
    rights: &[Right],
    agent: bool,
    recorder: Option<&str>,
) -> Result<String, Error> {
    check(name, rights, agent)?;
    check_recorder(name, rights, recorder)?;
    if path.exists() {
        let known = Tokens::read(path)?;
        if known.0.values().any(|caller| caller.name == name) {
            return Err(Error::new(format!("token {name:?} is there already")));
        }
    }
    let token = format!("cst_{}", base64url(&random::<32>()?));
    let mut entry = format!("[[token]]\nname = {}\n", toml::Value::from(name));
    let rights: Vec<_> = rights.iter().map(|right| format!("{:?}", right.as_str())).collect();
    let _ = writeln!(entry, "sha384 = \"{}\"", base64url(&hash(&[token.as_bytes()])));
    let _ = writeln!(entry, "rights = [{}]", rights.join(", "));
    if agent {
        entry.push_str("agent = true\n");
    }
    if let Some(recorder) = recorder {
        let _ = writeln!(entry, "recorder = {}", toml::Value::from(recorder));
    }
    entry.push('\n');
    let mut options = OpenOptions::new();
    options
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)
        .and_then(|mut file| {
            file.write_all(entry.as_bytes())?;
            file.sync_all()
        })
        .map_err(Error::file(path))?;
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_token_can_report_a_call_and_make_up_a_contact() {
        use Right::{Audit, Contacts, Evidence, Reply, Stop};
        for (rights, good) in [
            (&[Evidence, Stop][..], true),
            (&[Contacts, Reply], true),
            (&[Evidence, Contacts], false),
            (&[Evidence, Audit, Reply], false),
            (&[], false),
        ] {
            assert_eq!(check("x", rights, false).is_ok(), good, "{rights:?}");
            let names: Vec<_> =
                rights.iter().map(|right| format!("{:?}", right.as_str())).collect();
            let text =
                format!("[[token]]\nname = 'x'\nsha384 = 'y'\nrights = [{}]", names.join(","));
            assert_eq!(Tokens::parse(&text).is_ok(), good, "{text}");
        }
    }

    #[test]
    fn a_token_for_a_recorder_has_its_name_and_the_right_to_record() {
        for (rights, recorder, good) in [
            ("'record'", "gate-1", true),
            ("'record', 'ask'", "gate_1.b", true),
            ("'ask'", "gate-1", false),
            ("'record'", "", false),
            ("'record'", "gate 1", false),
            ("'record'", "a:b", false),
        ] {
            let text = format!(
                "[[token]]\nname = 'x'\nsha384 = 'y'\nrights = [{rights}]\nrecorder = '{recorder}'"
            );
            assert_eq!(Tokens::parse(&text).is_ok(), good, "{text}");
        }
    }

    #[test]
    fn an_agent_can_report_no_key_press() {
        use Right::{Ask, Audit, Contacts, Evidence, Record, Reply, Resolve, Stop};
        assert!(check("x", &[Ask, Stop], true).is_ok());
        for right in [Evidence, Record, Reply, Contacts, Resolve, Audit] {
            let error = check("x", &[Ask, right], true).expect_err(right.as_str()).to_string();
            assert!(error.contains(right.as_str()), "{error}");
        }
    }
}
