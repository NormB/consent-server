// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the server does with a request, without HTTP.

mod answers;
mod changes;
mod confirm;
mod keep;
mod keyed;
mod noes;
mod number;
mod objections;
mod people;
mod refused;
mod sessions;
mod stops;

pub(crate) use keyed::named_in;

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use consent::{Conversation, ConversationId, Party, PersonId, Purpose};
use serde_json::{Value, json};

use crate::Error;
use crate::clock::Clock;
use crate::error::Refusal;
use crate::messages::Messages;
use crate::metrics::Numbers;
use crate::model::{Unit, evidence, secs_up};
use crate::rules_file::RulesFile;
use crate::stir::{Checker, Stir};
use crate::store::{Session, Store, Verified};
use crate::tokens::{Caller, Tokens};
#[cfg(feature = "witness")]
use crate::witness::Witness;

#[cfg(fuzzing)]
pub(crate) use confirm::fuzz as read_confirmation;

pub(crate) type Outcome = Result<Value, Refusal>;

/// The rules and the tokens that are in force.
#[derive(Debug)]
struct Settings {
    rules: RulesFile,
    tokens: Tokens,
}

type Wrong = HashMap<(String, Option<String>), (u64, u32)>;

/// The server without a network: its database, its rules and its tokens.
#[derive(Debug)]
pub struct Service {
    store: Mutex<Store>,
    settings: RwLock<Arc<Settings>>,
    rules: PathBuf,
    tokens: PathBuf,
    data: PathBuf,
    /// What tells this server from a copy of its data on another machine.
    name: Option<String>,
    messages: Option<Box<dyn Messages>>,
    clock: Clock,
    /// The check of signed numbers, if the operator wants it.
    stir: Option<Checker>,
    /// Wrong references for each caller, and for each client that it named: the minute,
    /// and how many.
    wrong: Mutex<Wrong>,
    pub(crate) numbers: Arc<Numbers>,
    /// The check that only tests have.
    #[cfg(feature = "witness")]
    witness: Option<Witness>,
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
        stir: Option<Stir>,
    ) -> Result<Self, Error> {
        let stir = stir.map(Checker::new).transpose()?;
        let is_test = stir.as_ref().is_some_and(Checker::is_test);
        let rules = RulesFile::read(&places.rules)?;
        let tokens = Tokens::read(&places.tokens)?;
        let mut store = Store::open(&places.data, &places.stop_log, is_test)?;
        store.date_restore(clock.now())?;
        store.set_rules(clock.now(), &rules)?;
        store.say_format()?;
        let service = Self {
            store: Mutex::new(store),
            settings: RwLock::new(Arc::new(Settings { rules, tokens })),
            rules: places.rules.clone(),
            tokens: places.tokens.clone(),
            data: places.data.clone(),
            name: None,
            messages,
            clock,
            stir,
            wrong: Mutex::default(),
            numbers: Arc::default(),
            #[cfg(feature = "witness")]
            witness: None,
        };
        // After a restore this is there again, before anybody can ask.
        let now = service.clock.now();
        let mut store = service.store();
        if store.ready(now).is_ok() {
            service.clean(&mut store, now);
        }
        drop(store);
        Ok(service)
    }

    /// Gives this server the name by which a recorder knows it, see `GET /v1/recordings/changes`.
    ///
    /// # Errors
    ///
    /// If the name is not 1 to 64 letters, digits, `_`, `.` and `-`.
    pub fn with_name(mut self, name: String) -> Result<Self, Error> {
        crate::tokens::check_word("the name of the server", &name)?;
        self.name = Some(name);
        Ok(self)
    }

    /// Writes all that is said to this server into `list`, and reads that before each yes: is no
    /// no later than the yes? **For tests only:** it is slow, and the list has the names and
    /// numbers of people.
    #[cfg(feature = "witness")]
    #[doc(hidden)]
    #[must_use]
    pub fn with_witness(mut self, list: PathBuf) -> Self {
        self.witness = Some(Witness::new(list));
        self
    }

    #[cfg(feature = "witness")]
    pub(crate) const fn witness(&self) -> Option<&Witness> {
        self.witness.as_ref()
    }

    /// Whether the rules have an end for what is stored.
    #[cfg(feature = "witness")]
    pub(crate) fn has_end(&self) -> bool {
        self.settings().rules.keep_days() != (None, None)
    }

    pub(crate) fn now(&self) -> u64 {
        self.clock.now()
    }

    /// Removes what is too old or was to be deleted. None of it has a yes any more, so a failure
    /// is no reason to stay away.
    fn clean(&self, store: &mut Store, now: u64) {
        if let Err(refusal) = store.sweep(now, self.settings().rules.keep) {
            eprintln!(
                "consent-server: not all that is too old or was to be deleted is gone: {}. Each \
                 checkpoint tries it again",
                refusal.detail
            );
        }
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

    /// The rules that are in force.
    #[must_use]
    pub fn rules(&self) -> consent::Rules {
        self.settings().rules.rules.clone()
    }

    /// What the rules leave open, see [`RulesFile::gaps`].
    #[must_use]
    pub fn rule_gaps(&self) -> Vec<String> {
        self.settings().rules.gaps(&self.clock)
    }

    /// What may be kept of a call without a yes, see [`RulesFile::bases`].
    #[must_use]
    pub fn bases(&self) -> Vec<String> {
        self.settings().rules.bases().collect()
    }

    /// Whether signed numbers are checked, and whether that is an emulation.
    #[must_use]
    pub fn checks_numbers(&self) -> Option<bool> {
        self.stir.as_ref().map(Checker::is_test)
    }

    /// Whether every answer and every record is one of a test.
    pub(crate) fn is_test(&self) -> bool {
        self.checks_numbers() == Some(true)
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
        store.set_rules(self.clock.now(), &rules)?;
        // Under the lock of the store, so that no answer mixes old and new.
        *self.settings.write().unwrap_or_else(PoisonError::into_inner) =
            Arc::new(Settings { rules, tokens });
        drop(store);
        Ok(())
    }

    /// Removes what is older than the rules say, does the deletions that had to wait, adds a
    /// random entry to the journal and signs how far it is.
    ///
    /// # Errors
    ///
    /// If it cannot be written, or while the server is [`closed`](Self::closed).
    pub fn checkpoint(&self) -> Result<(), Error> {
        let mut store = self.store();
        let now = self.clock.now();
        store
            .checkpoint(now)
            .map_err(|refusal| Error::new(format!("no checkpoint: {}", refusal.detail)))?;
        store
            .sweep(now, self.settings().rules.keep)
            .map_err(|refusal| Error::new(format!("what is too old: {}", refusal.detail)))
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

    /// Whether the server takes requests. It does so too while every answer is no, because a stop
    /// counts then: whatever sends requests here must not take it out.
    pub(crate) fn health(&self) -> Value {
        json!({"ready": self.closed().is_none()})
    }

    /// An error if every answer is no, so that a monitor sees it by the status. Nobody needs a
    /// token to ask.
    pub(crate) fn ready(&self) -> Outcome {
        let Some(why) = self.store().not_ready(self.clock.now()) else {
            return Ok(json!({"ready": true}));
        };
        let filed = Some(json!({"ready": false, "reason": why.word()}));
        Err(Refusal { filed, ..Refusal::new(503, "not-ready", why.text()) })
    }

    /// Whether it waits for a release.
    pub(crate) fn is_closed(&self) -> bool {
        self.store().closed.is_some()
    }

    pub(crate) fn metrics(&self) -> String {
        let store = self.store();
        let waiting = store.waiting_for_staff();
        let not_ready = store.not_ready(self.clock.now());
        drop(store);
        self.numbers.text(not_ready, waiting.ok())
    }

    pub(crate) fn keys(&self) -> Value {
        json!({"keys": [self.store().signer.public().to_jwk()]})
    }
}

/// A conversation as the library takes it. With `then` it is as it was at that time:
/// who came later is left out.
/// The lines of a call. One in doubt has one more, of which nobody knows who it is, so each answer is
/// no, and nobody can take its place.
fn conversation(session: &Session, then: Option<u64>, unit: Unit) -> Conversation {
    let doubt = session
        .doubt
        .then(|| Party::new(crate::model::KindWord::Unknown.into(), unit.from(session.began)));
    let there = |party: &&crate::store::Party| then.is_none_or(|then| party.joined <= then);
    let parties = session.parties.iter().filter(there).map(|party| {
        let mut one = Party::new(party.kind.into(), unit.from(party.joined));
        one.stated_child = party.child;
        one.disputed = party.disputed;
        let left = party.left.filter(|left| then.is_none_or(|then| *left <= then));
        one.left = left.map(|left| unit.from(left));
        match &party.person {
            Some(person) => one.taken_for(PersonId::new(person), evidence(&party.link)),
            None => one,
        }
    });
    Conversation::new(
        ConversationId::new(&session.id),
        unit.from(session.began),
        parties.chain(doubt).collect(),
    )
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

/// Says in the answer to a deletion or an erasure how many acts nobody could read.
fn add_unread(store: &Store, answer: &mut Value) {
    let count = store.unread();
    if count > 0 {
        answer["unread_acts"] = count.into();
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

fn has_left() -> Refusal {
    let text = "this party has left the call, and whoever comes back is a new party";
    Refusal::new(409, "left", text)
}

/// Nobody can say any more from which number this call came, so nothing new is confirmed for it.
fn too_old(session: &Session) -> Result<(), Refusal> {
    if session.aged {
        let text = "this call is too long ago: the codes of its numbers were removed";
        return Err(Refusal::new(409, "too-old", text));
    }
    Ok(())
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
        let Self { entries, opened, signed, .. } = self;
        write!(f, "{entries} entries, {opened} of them with their text, {signed} signed records")
    }
}

/// How long ago, in whole seconds.
const fn ago_s(then: u64, now: u64) -> u64 {
    secs_up(now.saturating_sub(then))
}
