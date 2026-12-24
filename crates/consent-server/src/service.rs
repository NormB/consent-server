// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the server does with a request, without HTTP.

mod answers;
mod confirm;
mod people;
mod sessions;
mod stops;

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use consent::{Conversation, ConversationId, Party, PersonId, Purpose};
use serde_json::{Value, json};

use crate::Error;
use crate::clock::Clock;
use crate::error::Refusal;
use crate::messages::Messages;
use crate::model::{Unit, evidence, secs_up};
use crate::rules_file::RulesFile;
use crate::store::{Session, Store, Verified};
use crate::tokens::{Caller, Tokens};

pub(crate) type Outcome = Result<Value, Refusal>;

/// The rules and the tokens that are in force.
#[derive(Debug)]
struct Settings {
    rules: RulesFile,
    tokens: Tokens,
}

/// The server without a network: its database, its rules and its tokens.
#[derive(Debug)]
pub struct Service {
    store: Mutex<Store>,
    settings: RwLock<Arc<Settings>>,
    rules: PathBuf,
    tokens: PathBuf,
    data: PathBuf,
    messages: Option<Box<dyn Messages>>,
    clock: Clock,
    /// Wrong references for each caller: the minute, and how many.
    wrong: Mutex<HashMap<String, (u64, u32)>>,
}

/// Where the files of a server are.
#[derive(Debug, Clone)]
#[expect(clippy::exhaustive_structs, reason = "each new place has to be named by the caller")]
pub struct Places {
    /// The directory that [`init`](crate::init) made for the data.
    pub data: PathBuf,
    /// The directory that it made for the stop log.
    pub stop_log: PathBuf,
    /// The file of rules.
    pub rules: PathBuf,
    /// The file of tokens.
    pub tokens: PathBuf,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A change that a panic ended was never committed.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Service {
    /// Opens a server, and compares its files.
    ///
    /// # Errors
    ///
    /// If a file is missing or wrong. If the files do not fit together, that is no
    /// error: the server opens and says no to everything, see
    /// [`closed`](Self::closed).
    pub fn open(
        places: &Places,
        messages: Option<Box<dyn Messages>>,
        clock: Clock,
    ) -> Result<Self, Error> {
        let rules = RulesFile::read(&places.rules)?;
        let tokens = Tokens::read(&places.tokens)?;
        let mut store = Store::open(&places.data, &places.stop_log, clock.now())?;
        store.set_rules(clock.now(), rules.rules.version(), &rules.hash)?;
        Ok(Self {
            store: Mutex::new(store),
            settings: RwLock::new(Arc::new(Settings { rules, tokens })),
            rules: places.rules.clone(),
            tokens: places.tokens.clone(),
            data: places.data.clone(),
            messages,
            clock,
            wrong: Mutex::default(),
        })
    }

    /// Why every answer is no, if that is so.
    #[must_use]
    pub fn closed(&self) -> Option<String> {
        self.store().ready(self.clock.now()).err()
    }

    /// Whether the stop log is on the same volume as the database.
    ///
    /// # Errors
    ///
    /// If a directory cannot be read.
    pub fn stop_log_shares_volume(&self) -> Result<bool, Error> {
        self.store().shares_volume(&self.data)
    }

    /// The algorithm that signs the records.
    #[must_use]
    pub fn signing_algorithm(&self) -> crate::SigningAlgorithm {
        self.store().signer.public().algorithm()
    }

    /// The purposes about a person at level 0.
    #[must_use]
    pub fn weak_purposes(&self) -> Vec<String> {
        self.settings().rules.rules.weak().map(ToString::to_string).collect()
    }

    /// Reads the rules and the tokens again. If one of the files is wrong, the old
    /// rules and tokens stay.
    ///
    /// # Errors
    ///
    /// What is wrong.
    pub fn reload(&self) -> Result<(), Error> {
        let rules = RulesFile::read(&self.rules)?;
        let tokens = Tokens::read(&self.tokens)?;
        let mut store = self.store();
        store.set_rules(self.clock.now(), rules.rules.version(), &rules.hash)?;
        // Under the lock of the store, so that no answer mixes old and new.
        *self.settings.write().unwrap_or_else(PoisonError::into_inner) =
            Arc::new(Settings { rules, tokens });
        drop(store);
        Ok(())
    }

    /// Adds a random entry to the journal and signs how far it is.
    ///
    /// # Errors
    ///
    /// If it cannot be written, or while the server is [`closed`](Self::closed).
    pub fn checkpoint(&self) -> Result<(), Error> {
        let done = self.store().checkpoint(self.clock.now());
        done.map_err(|refusal| Error::new(format!("no checkpoint: {}", refusal.detail)))
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        lock(&self.store)
    }

    fn settings(&self) -> Arc<Settings> {
        Arc::clone(&self.settings.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub(crate) fn caller(&self, token: &str) -> Option<Caller> {
        self.settings().tokens.find(token).cloned()
    }

    pub(crate) fn health(&self) -> Value {
        json!({"ready": self.closed().is_none()})
    }

    pub(crate) fn keys(&self) -> Value {
        json!({"keys": [self.store().signer.public().to_jwk()]})
    }
}

/// Checks the journal of the server in the directories, which must not be running.
///
/// # Errors
///
/// The first thing that is wrong.
pub fn verify(data: &Path, stop_log: &Path) -> Result<Verified, Error> {
    let store = Store::open(data, stop_log, Clock::default().now())?;
    let verified = store.verify()?;
    match store.closed {
        None => Ok(verified),
        Some(why) => Err(Error::new(why)),
    }
}

/// A conversation as the library takes it. With `then` it is as it was at that time:
/// who came later is left out.
fn conversation(session: &Session, then: Option<u64>, unit: Unit) -> Conversation {
    let there = |party: &&crate::store::Party| then.is_none_or(|then| party.joined <= then);
    let parties = session.parties.iter().filter(there).map(|party| {
        let mut one = Party::new(party.kind.into(), unit.from(party.joined));
        one.stated_child = party.child;
        match &party.person {
            Some(person) => one.taken_for(PersonId::new(person), evidence(&party.link)),
            None => one,
        }
    });
    Conversation::new(ConversationId::new(&session.id), unit.from(session.began), parties.collect())
}

fn purpose(text: &str) -> Result<Purpose, Refusal> {
    text.parse().map_err(|error| Refusal::new(400, "bad-purpose", format!("{text:?}: {error}")))
}

/// A word of the operator, such as that for a recipient. It names no person.
fn recipient(text: Option<&str>) -> Result<(), Refusal> {
    let wrong = "a recipient is 1 to 64 of the characters a-z, 0-9, _, . and -";
    match text {
        Some(text) if text.parse::<Purpose>().is_err() => {
            Err(Refusal::new(400, "bad-recipient", wrong))
        }
        _ => Ok(()),
    }
}

/// A name that the caller chose.
fn name(what: &str, text: &str, max: usize) -> Result<(), Refusal> {
    if (1..=max).contains(&text.len()) && !text.chars().any(char::is_control) {
        return Ok(());
    }
    Err(Refusal::new(400, "bad-name", format!("{what}: it has 1 to {max} bytes on one line")))
}

fn party(session: &Session, place: usize) -> Result<&crate::store::Party, Refusal> {
    let found = session.parties.get(place);
    found.ok_or_else(|| Refusal::new(404, "unknown-party", "the session has no such party"))
}

/// A telephone number as E.164 has it, without the marks that people put in it.
fn number(text: &str) -> Result<String, Refusal> {
    let number: String = text.chars().filter(|c| !" -().".contains(*c)).collect();
    let digits = number.strip_prefix('+').unwrap_or_default();
    if (7..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit()) {
        return Ok(number);
    }
    Err(Refusal::new(400, "bad-number", "a number begins with + and the code of the country"))
}

impl fmt::Display for Verified {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { entries, opened, signed } = self;
        write!(f, "{entries} entries, {opened} of them with their text, {signed} signed records")
    }
}

/// How long ago, in whole seconds.
const fn ago_s(then: u64, now: u64) -> u64 {
    secs_up(now.saturating_sub(then))
}
