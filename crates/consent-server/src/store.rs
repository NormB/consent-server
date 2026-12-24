// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The database, the journal in it, and what a start compares.

use std::fs::File;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension as _, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::crypto::{
    Hash, PublicKey, SealKey, Signer, SigningAlgorithm, StoreKeys, base64url, from_base64url, hash,
    mac, random, random_name, seal, unseal,
};
use crate::error::Refusal;
use crate::model::{About, Act, AnswerWord, Body, PromptWord, Refused, from_word, word};
use crate::stop_log::{self, Line, Mark, StopLog};
use crate::{Error, files};

const DATABASE: &str = "consent.sqlite";
const STORE_KEY: &str = "store-key";
const SIGNING_KEY: &str = "signing-key.pem";
const PUBLIC_KEY_FILE: &str = "signing-public-key.pem";

/// Marks a file as one of this program: "cons".
const APPLICATION_ID: i32 = 0x636f_6e73;
/// The format of the tables. A program refuses every other one.
const FORMAT: i32 = 1;

/// The kinds of things that are signed.
const RECORD: &str = "consent-record+json";
const CHECKPOINT: &str = "consent-checkpoint+json";

const TABLES: &str = "
    CREATE TABLE head (
        only INTEGER PRIMARY KEY CHECK (only = 1),
        epoch TEXT NOT NULL, seq INTEGER NOT NULL, chain BLOB NOT NULL, time INTEGER NOT NULL,
        stops INTEGER NOT NULL, stop_mac BLOB NOT NULL,
        rules INTEGER, rules_hash BLOB
    ) STRICT;
    CREATE TABLE epoch (id TEXT PRIMARY KEY, since INTEGER NOT NULL) STRICT;
    -- The journal. An erasure removes salt, body and signed; the code stays.
    CREATE TABLE event (
        seq INTEGER PRIMARY KEY, time INTEGER NOT NULL,
        salt BLOB, body TEXT, signed TEXT, code BLOB NOT NULL, chain BLOB NOT NULL
    ) STRICT;
    CREATE TABLE stop (
        number INTEGER PRIMARY KEY, act BLOB NOT NULL, mac BLOB NOT NULL,
        copied INTEGER NOT NULL
    ) STRICT;
    -- Below this line are the working tables.
    CREATE TABLE person (id TEXT PRIMARY KEY, staff INTEGER NOT NULL, key BLOB NOT NULL) STRICT;
    CREATE TABLE contact (
        id TEXT PRIMARY KEY, person TEXT NOT NULL, kind TEXT NOT NULL, value BLOB,
        search TEXT NOT NULL, since INTEGER NOT NULL, confirmed INTEGER NOT NULL,
        stopped INTEGER NOT NULL DEFAULT 0, ended INTEGER
    ) STRICT;
    CREATE INDEX contact_search ON contact (search);
    CREATE INDEX contact_person ON contact (person);
    CREATE TABLE session (
        id TEXT PRIMARY KEY, began INTEGER NOT NULL, ended INTEGER, recorder TEXT, calls BLOB,
        deleted INTEGER NOT NULL DEFAULT 0, changed INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX session_recorder ON session (recorder, began);
    CREATE TABLE party (
        session TEXT NOT NULL, place INTEGER NOT NULL, kind TEXT NOT NULL,
        joined INTEGER NOT NULL, child INTEGER NOT NULL DEFAULT 0, person TEXT, number TEXT,
        link TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY (session, place)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX party_person ON party (person);
    CREATE TABLE record (
        seq INTEGER PRIMARY KEY, handle TEXT NOT NULL UNIQUE, purpose TEXT NOT NULL,
        session TEXT, party INTEGER, person TEXT, salt BLOB NOT NULL,
        -- The conversation in which it was filed.
        origin TEXT,
        -- A member of staff found that somebody else had agreed.
        void INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE INDEX record_session ON record (session);
    CREATE INDEX record_person ON record (person);
    CREATE TABLE reference (value TEXT PRIMARY KEY, session TEXT NOT NULL, party INTEGER NOT NULL)
        STRICT;
    CREATE TABLE dispute (
        id TEXT PRIMARY KEY, time INTEGER NOT NULL, person TEXT, session TEXT,
        party INTEGER NOT NULL, closed INTEGER
    ) STRICT;
    CREATE TABLE disputed (
        dispute TEXT NOT NULL, record INTEGER NOT NULL, PRIMARY KEY (dispute, record)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX disputed_record ON disputed (record);
    CREATE TABLE asked (
        id TEXT PRIMARY KEY, time INTEGER NOT NULL, ends INTEGER NOT NULL, session TEXT,
        party INTEGER NOT NULL, person TEXT NOT NULL, contact TEXT NOT NULL,
        channel TEXT NOT NULL, items TEXT NOT NULL, secret TEXT NOT NULL,
        tries INTEGER NOT NULL DEFAULT 0, state TEXT NOT NULL
    ) STRICT;
    CREATE INDEX asked_contact ON asked (contact);
    CREATE INDEX asked_person ON asked (person, time);
    CREATE TABLE decision (
        id TEXT PRIMARY KEY, time INTEGER NOT NULL, session TEXT NOT NULL, purpose TEXT NOT NULL,
        recipient TEXT, detail TEXT NOT NULL, used_by TEXT NOT NULL, ended INTEGER
    ) STRICT;
    CREATE TABLE basis (
        decision TEXT NOT NULL, record INTEGER NOT NULL, PRIMARY KEY (decision, record)
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX basis_record ON basis (record);
    -- Who of the staff did something, and why. The journal does not name them.
    CREATE TABLE staff_act (seq INTEGER PRIMARY KEY, act BLOB NOT NULL) STRICT;
";

/// Where the journal is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) epoch: String,
    pub(crate) seq: u64,
    chain: Hash,
    /// The time of the last entry.
    pub(crate) time: u64,
    stops: u64,
    stop_mac: Hash,
}

impl Head {
    fn mark(&self) -> Mark {
        Mark { epoch: self.epoch.clone(), seq: self.seq }
    }
}

/// What every entry of the journal adds to the chain.
fn next(chain: &Hash, seq: u64, code: &Hash) -> Hash {
    hash(&[chain, &seq.to_be_bytes(), code])
}

/// A place at which a test ends the process, to see what is there after a crash. A
/// release does not read the variable.
fn crash_point(name: &str) {
    if cfg!(debug_assertions)
        && std::env::var("CONSENT_SERVER_TEST_CRASH").is_ok_and(|point| point == name)
    {
        std::process::abort();
    }
}

#[derive(Debug)]
pub(crate) struct Store {
    db: Connection,
    pub(crate) keys: StoreKeys,
    pub(crate) signer: Signer,
    pub(crate) head: Head,
    stop_log: StopLog,
    /// Why every answer is no, until a member of staff releases the server.
    pub(crate) closed: Option<String>,
    /// A write failed, and nobody knows what is on the disk.
    failed: bool,
    _lock: File,
}

fn connect(path: &Path, flags: OpenFlags) -> Result<Connection, Error> {
    let db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.pragma_update(None, "journal_mode", "WAL")?;
    // What was answered is on the disk.
    db.pragma_update(None, "synchronous", "FULL")?;
    // What is erased is overwritten.
    db.pragma_update(None, "secure_delete", true)?;
    db.pragma_update(None, "trusted_schema", false)?;
    Ok(db)
}

/// Makes the directory `data` with a database and keys, and the directory
/// `stop_log`, which belongs on another volume.
///
/// # Errors
///
/// If one of the directories is not empty, or cannot be written.
pub fn init(data: &Path, stop_log: &Path, algorithm: SigningAlgorithm) -> Result<(), Error> {
    files::create_directory(data)?;
    files::write_new(&data.join(STORE_KEY), &base64url(&random::<32>()?), 0o600)?;
    let (signer, pem) = Signer::generate(algorithm)?;
    files::write_new(&data.join(SIGNING_KEY), &pem, 0o600)?;
    files::write_new(&data.join(PUBLIC_KEY_FILE), &signer.public().to_pem(), 0o644)?;
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE;
    let mut db = connect(&data.join(DATABASE), flags)?;
    let epoch = random_name("")?;
    let transaction = db.transaction()?;
    transaction.execute_batch(TABLES)?;
    transaction.execute("INSERT INTO epoch (id, since) VALUES (?1, 0)", [&epoch])?;
    let zero: Hash = [0; 48];
    let sql = "INSERT INTO head (only, epoch, seq, chain, time, stops, stop_mac)
        VALUES (1, ?1, 0, ?2, 0, 0, ?2)";
    transaction.execute(sql, params![epoch, zero])?;
    transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
    transaction.pragma_update(None, "user_version", FORMAT)?;
    transaction.commit()?;
    db.close().map_err(|(_, error)| Error::from(error))?;
    files::sync_directory(data)?;
    StopLog::create(stop_log, &Mark { epoch, seq: 0 })
}

/// What is needed to file a record.
pub(crate) struct Filing<'a> {
    pub(crate) about: About,
    pub(crate) since: Option<u64>,
    pub(crate) origin: Option<&'a str>,
    pub(crate) body: Body,
}

/// A record with what the working tables know of it.
#[derive(Debug, Clone)]
pub(crate) struct Filed {
    pub(crate) seq: u64,
    pub(crate) about: About,
    pub(crate) body: Body,
    pub(crate) replaces: Option<u64>,
    pub(crate) disputed: bool,
}

pub(crate) struct Party {
    pub(crate) place: usize,
    pub(crate) kind: crate::model::KindWord,
    pub(crate) joined: u64,
    pub(crate) child: bool,
    pub(crate) person: Option<String>,
    pub(crate) number: Option<String>,
    pub(crate) link: Vec<crate::model::Proof>,
}

pub(crate) struct Session {
    pub(crate) id: String,
    pub(crate) began: u64,
    pub(crate) ended: Option<u64>,
    pub(crate) deleted: bool,
    pub(crate) parties: Vec<Party>,
}

/// A change that is all there or not at all.
pub(crate) struct Change<'a> {
    pub(crate) db: rusqlite::Transaction<'a>,
    pub(crate) keys: &'a StoreKeys,
    signer: &'a Signer,
    head: Head,
    /// The time of this change.
    pub(crate) now: u64,
}

impl Store {
    /// Opens the database and compares it with the stop log, the last checkpoint and
    /// the mark. What it lacks is replayed. What is unclear closes it.
    pub(crate) fn open(data: &Path, stop_log: &Path, now: u64) -> Result<Self, Error> {
        let lock = files::lock(data)?;
        let path = data.join(STORE_KEY);
        let secret = from_base64url(files::read_private(&path)?.trim());
        let secret = secret.and_then(|bytes| bytes.try_into().ok());
        let secret = secret
            .ok_or_else(|| Error::new(format!("{}: this is no store key", path.display())))?;
        let keys = StoreKeys::new(&secret);
        let path = data.join(SIGNING_KEY);
        let signer = Signer::from_pem(&files::read_private(&path)?)
            .map_err(|error| Error::new(format!("{}: {error}", path.display())))?;

        let db = connect(&data.join(DATABASE), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        let number = |name| db.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
        if number("application_id")? != APPLICATION_ID || number("user_version")? != FORMAT {
            return Err(Error::new("the database is not one of this version of consent-server"));
        }
        let sql = "SELECT epoch, seq, chain, time, stops, stop_mac FROM head";
        let head = db.query_row(sql, [], |row| {
            Ok(Head {
                epoch: row.get(0)?,
                seq: row.get(1)?,
                chain: row.get(2)?,
                time: row.get(3)?,
                stops: row.get(4)?,
                stop_mac: row.get(5)?,
            })
        })?;
        let (stop_log, found) = StopLog::open(stop_log, &keys.stops)?;
        let mut store =
            Self { db, keys, signer, head, stop_log, closed: None, failed: false, _lock: lock };
        let compared = match found {
            Ok(found) => store.compare(found, now)?,
            Err(why) => Err(why),
        };
        store.closed = compared.err();
        Ok(store)
    }

    /// The comparison at a start. The inner error is why the server stays closed.
    fn compare(&mut self, found: stop_log::Found, now: u64) -> Result<Result<(), String>, Error> {
        let known = |epoch: &str| {
            let sql = "SELECT 1 FROM epoch WHERE id = ?1";
            Ok::<_, Error>(self.db.query_row(sql, [epoch], |_| Ok(())).optional()?.is_some())
        };
        let mut restored = false;
        let mut marks = vec![(found.mark, None)];
        if let Some(signed) = &found.checkpoint {
            let Some(text) = self.signer.public().open(CHECKPOINT, signed) else {
                return Ok(Err("the last checkpoint is not signed by this server".to_owned()));
            };
            let parts = || {
                let value: Value = serde_json::from_str(&text).ok()?;
                let mark = Mark {
                    epoch: value["epoch"].as_str()?.to_owned(),
                    seq: value["seq"].as_u64()?,
                };
                Some((mark, from_base64url(value["chain"].as_str()?)))
            };
            let Some((mark, chain)) = parts() else {
                return Ok(Err("the last checkpoint cannot be read".to_owned()));
            };
            marks.push((mark, chain));
        }
        for (mark, chain) in marks {
            if !known(&mark.epoch)? {
                // It comes from a time after the copy that this database is.
                restored = true;
            } else if mark.epoch == self.head.epoch && mark.seq > self.head.seq {
                restored = true;
            } else if let Some(chain) = chain {
                let sql = "SELECT chain FROM event WHERE seq = ?1";
                let ours = self.db.query_row(sql, [mark.seq], |row| row.get::<_, Vec<u8>>(0));
                if mark.seq > 0 && ours.optional()? != Some(chain) {
                    return Ok(Err("the journal is not the one of the last checkpoint".to_owned()));
                }
            }
        }

        let count = found.lines.len() as u64;
        let common = count.min(self.head.stops);
        if common > 0 {
            let sql = "SELECT mac FROM stop WHERE number = ?1";
            let ours: Vec<u8> = self.db.query_row(sql, [common], |row| row.get(0))?;
            let theirs = usize::try_from(common).ok().and_then(|n| found.lines.get(n - 1));
            if theirs.is_none_or(|line| line.mac[..] != ours) {
                return Ok(Err("the stop log is not the one of this database".to_owned()));
            }
        }
        if count < self.head.stops {
            let sql = "SELECT count(*) FROM stop WHERE number > ?1 AND copied";
            let lost: u64 = self.db.query_row(sql, [count], |row| row.get(0))?;
            if lost > 0 {
                return Ok(Err(format!("the stop log lacks {lost} acts that it once had")));
            }
            self.copy_stops();
        }
        let missing: Vec<_> =
            found.lines.into_iter().filter(|line| line.number > self.head.stops).collect();
        if restored || !missing.is_empty() {
            let acts = missing
                .iter()
                .map(|line| {
                    let text = unseal(&self.keys.fields, "stop", &line.act)?;
                    serde_json::from_slice(&text)
                        .map_err(|_| Error::new("an act of the stop log cannot be read"))
                })
                .collect::<Result<Vec<Act>, Error>>()?;
            let lines = missing.len();
            self.change_at(now, |change| {
                for (act, line) in acts.iter().zip(&missing) {
                    change.add_stop(line, true)?;
                    change.apply(act)?;
                }
                change.new_epoch("restore", Some(lines))
            })
            .map_err(|refusal| Error::new(refusal.detail))?;
            eprintln!(
                "consent-server: the database was behind the stop log or the last mark, as after a \
                 restore or a crash. {lines} acts were done again, and a new epoch began."
            );
        }
        Ok(Ok(()))
    }

    /// Whether answers can be yes at `now`, or why not.
    pub(crate) fn ready(&self, now: u64) -> Result<(), String> {
        if self.failed {
            return Err("the storage failed".to_owned());
        }
        if let Some(why) = &self.closed {
            return Err(why.clone());
        }
        if now < self.head.time {
            return Err("the clock is earlier than the last entry".to_owned());
        }
        Ok(())
    }

    /// Makes a change that can be a yes, so only if the server is sure of itself.
    pub(crate) fn change<T>(
        &mut self,
        now: u64,
        work: impl FnOnce(&mut Change<'_>) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        self.ready(now).map_err(|why| Refusal::new(503, "not-ready", why))?;
        self.change_at(now, work)
    }

    /// Makes a change, also with a clock that is wrong: its time is then that of the
    /// last entry.
    fn change_at<T>(
        &mut self,
        now: u64,
        work: impl FnOnce(&mut Change<'_>) -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        if self.failed {
            return Err(Refusal::new(503, "not-ready", "the storage failed"));
        }
        let now = now.max(self.head.time);
        let db = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut change =
            Change { db, keys: &self.keys, signer: &self.signer, head: self.head.clone(), now };
        let result = work(&mut change)?;
        let Change { db, head, .. } = change;
        if head != self.head {
            let sql = "UPDATE head SET epoch = ?1, seq = ?2, chain = ?3, time = ?4, stops = ?5,
                stop_mac = ?6";
            let Head { epoch, seq, chain, time, stops, stop_mac } = &head;
            db.execute(sql, params![epoch, seq, chain, time, stops, stop_mac])?;
        }
        crash_point("before-commit");
        if let Err(error) = db.commit() {
            self.failed = true;
            return Err(error.into());
        }
        crash_point("after-commit");
        if head != self.head {
            let new_epoch = head.epoch != self.head.epoch;
            self.head = head;
            if let Err(error) = self.stop_log.mark(&self.head.mark(), new_epoch) {
                eprintln!("consent-server: {error}");
            }
        }
        Ok(result)
    }

    /// Does acts that end a yes: first in the stop log, then here. What `more` does
    /// is part of the same change. Returns whether both copies are on the disk.
    pub(crate) fn stop<T>(
        &mut self,
        now: u64,
        acts: &[Act],
        more: impl FnOnce(&mut Change<'_>) -> Result<T, Refusal>,
    ) -> Result<(T, bool), Refusal> {
        let mut lines: Vec<Line> = Vec::with_capacity(acts.len());
        let (mut number, mut before) = (self.head.stops, self.head.stop_mac);
        for act in acts {
            let text = serde_json::to_vec(act).map_err(|e| Error::new(e.to_string()))?;
            let act = seal(&self.keys.fields, "stop", &text)?;
            number += 1;
            let mac = stop_log::chain(&self.keys.stops, &before, number, &act);
            before = mac;
            lines.push(Line { number, act, mac });
        }
        // If only this fails, the stop still holds, and the answer says so.
        let copied = self.copy_stops() && {
            let added = self.stop_log.add(&lines);
            added.inspect_err(|error| eprintln!("consent-server: {error}")).is_ok()
        };
        crash_point("after-stop-log");
        let result = self.change_at(now, |change| {
            for (act, line) in acts.iter().zip(&lines) {
                change.add_stop(line, copied)?;
                change.apply(act)?;
            }
            more(change)
        });
        if result.is_err() && copied && !lines.is_empty() {
            // The stop log is ahead of the database. The next start does these acts.
            self.failed = true;
        }
        Ok((result?, copied))
    }

    /// Writes the acts to the stop log that it could not take earlier. Returns whether
    /// it has them all.
    fn copy_stops(&mut self) -> bool {
        let copy = |store: &mut Self| -> Result<(), Error> {
            let sql = "SELECT number, act, mac FROM stop WHERE NOT copied ORDER BY number";
            let lines = read_lines(&store.db, sql)?;
            if !lines.is_empty() {
                store.stop_log.add(&lines)?;
                store.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
            }
            Ok(())
        };
        copy(self).inspect_err(|error| eprintln!("consent-server: {error}")).is_ok()
    }

    /// Signs where the journal is, after one random entry, so that nobody sees from
    /// outside whether anything happened.
    pub(crate) fn checkpoint(&mut self, now: u64) -> Result<(), Refusal> {
        self.change(now, |change| {
            let code = random()?;
            change.chain(None, None, None, code)
        })?;
        self.copy_stops();
        self.write_checkpoint()?;
        Ok(())
    }

    fn write_checkpoint(&mut self) -> Result<(), Error> {
        let signed = self.signed_checkpoint()?;
        self.stop_log.add_checkpoint(&signed)
    }

    fn signed_checkpoint(&self) -> Result<String, Error> {
        let Head { epoch, seq, chain, time, stops, .. } = &self.head;
        let text = json!({
            "epoch": epoch, "seq": seq, "chain": base64url(chain), "time": time, "stops": stops,
        });
        self.signer.sign(CHECKPOINT, &text.to_string())
    }

    /// Opens a server that was closed, on the word of a member of staff. The stop log
    /// is written anew from the database, and a new epoch begins.
    pub(crate) fn release(&mut self, now: u64, by: &str, reason: &str) -> Result<(), Refusal> {
        let clock_was_wrong = now < self.head.time;
        let act = json!({"act": "release", "by": by, "reason": reason, "closed": self.closed});
        self.change_at(now, |change| {
            if clock_was_wrong {
                change.now = now;
            }
            change.new_epoch("release", None)?;
            change.staff_act(&act)
        })?;
        let lines = read_lines(&self.db, "SELECT number, act, mac FROM stop ORDER BY number")?;
        let checkpoint = self.signed_checkpoint()?;
        self.stop_log.replace(
            &self.keys.stops,
            &lines,
            &self.head.mark(),
            Some(&checkpoint),
            now,
        )?;
        self.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
        self.closed = None;
        Ok(())
    }

    /// Whether the stop log is on the volume of `data`.
    pub(crate) fn shares_volume(&self, data: &Path) -> Result<bool, Error> {
        self.stop_log.shares_volume(data)
    }

    /// Stores which rules are in force, and refuses others with the same version.
    pub(crate) fn set_rules(&mut self, now: u64, version: u64, hash: &Hash) -> Result<(), Error> {
        let sql = "SELECT rules, rules_hash FROM head";
        let known: (Option<u64>, Option<Vec<u8>>) =
            self.db.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if let (Some(old), Some(old_hash)) = known {
            if old == version && old_hash == hash {
                return Ok(());
            }
            if version <= old {
                return Err(Error::new(format!(
                    "the rules were changed, and their version is {version}: raise it above {old}"
                )));
            }
        }
        self.change_at(now, |change| {
            change
                .db
                .execute("UPDATE head SET rules = ?1, rules_hash = ?2", params![version, hash])?;
            change.event("rules", &json!({"rules": version, "hash": base64url(hash)}))?;
            Ok(())
        })
        .map_err(|refusal| Error::new(refusal.detail))
    }

    /// Frees what an erasure left in the write-ahead log.
    pub(crate) fn truncate(&self) -> Result<(), Error> {
        self.db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    pub(crate) fn db(&self) -> &Connection {
        &self.db
    }

    pub(crate) fn session(&self, id: &str) -> Result<Session, Refusal> {
        session(&self.db, id)
    }

    pub(crate) fn records(
        &self,
        session: &Session,
        purpose: Option<&str>,
    ) -> Result<Vec<Filed>, Error> {
        records(&self.db, self.signer.public(), session, purpose)
    }

    /// Checks the whole journal without a network. Returns what it found.
    pub(crate) fn verify(&self) -> Result<Verified, Error> {
        let mut seen = Verified::default();
        let sql = "SELECT seq, salt, body, signed, code, chain FROM event ORDER BY seq";
        let mut statement = self.db.prepare(sql)?;
        let mut rows = statement.query([])?;
        let mut chain: Hash = [0; 48];
        while let Some(row) = rows.next()? {
            let seq: u64 = row.get(0)?;
            let wrong = |what: &str| Error::new(format!("entry {seq} of the journal: {what}"));
            seen.entries += 1;
            if seq != seen.entries {
                return Err(wrong("the one before it is missing"));
            }
            let (salt, body): (Option<Vec<u8>>, Option<String>) = (row.get(1)?, row.get(2)?);
            let code: Hash = row.get(4)?;
            match (salt, body) {
                (Some(salt), Some(body)) => {
                    if mac(&salt, &[body.as_bytes()]) != code {
                        return Err(wrong("its text was changed"));
                    }
                    seen.opened += 1;
                    if let Some(signed) = row.get::<_, Option<String>>(3)? {
                        let text = self.signer.public().open(RECORD, &signed);
                        let value = |text: &str| serde_json::from_str::<Value>(text).ok();
                        let ours = value(&body).map(|mut whole| whole["record"].take());
                        if text.as_deref().and_then(value) != ours {
                            return Err(wrong("its signature is not good"));
                        }
                        seen.signed += 1;
                    }
                }
                (None, None) => {}
                _ => return Err(wrong("only a part of it is there")),
            }
            chain = next(&chain, seq, &code);
            if chain != row.get::<_, Hash>(5)? {
                return Err(wrong("it does not continue the one before it"));
            }
        }
        if (seen.entries, chain) != (self.head.seq, self.head.chain) {
            return Err(Error::new("the end of the journal is missing"));
        }
        Ok(seen)
    }
}

/// What [`verify`](crate::verify) found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Verified {
    /// The entries of the journal.
    pub entries: u64,
    /// Those with their text. The others are random entries, or were erased.
    pub opened: u64,
    /// Those with a record and its signature.
    pub signed: u64,
}

/// The code over whom a record is about.
fn subject(salt: &[u8], about: &About) -> String {
    // The members have a fixed order, so it is always the same text.
    let text = serde_json::to_vec(about).unwrap_or_default();
    base64url(&mac(salt, &[&text]))
}

fn about_of(
    session: Option<String>,
    party: Option<usize>,
    person: Option<String>,
) -> Result<About, Error> {
    match (session, party, person) {
        (Some(session), Some(party), None) => Ok(About::Participant { session, party }),
        (session, None, Some(person)) => Ok(About::Person { person, session }),
        _ => Err(Error::new("a record is about nobody")),
    }
}

fn read_lines(db: &Connection, sql: &str) -> Result<Vec<Line>, Error> {
    let mut statement = db.prepare(sql)?;
    let line = |row: &rusqlite::Row<'_>| {
        Ok(Line { number: row.get(0)?, act: row.get(1)?, mac: row.get(2)? })
    };
    Ok(statement.query_map([], line)?.collect::<Result<_, _>>()?)
}

pub(crate) fn session(db: &Connection, id: &str) -> Result<Session, Refusal> {
    let sql = "SELECT began, ended, deleted FROM session WHERE id = ?1";
    let found = db.query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
    let Some((began, ended, deleted)) = found.optional()? else {
        return Err(Refusal::new(404, "unknown-session", "there is no such session"));
    };
    let sql = "SELECT place, kind, joined, child, person, number, link FROM party
        WHERE session = ?1 ORDER BY place";
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query([id])?;
    let mut parties = Vec::new();
    while let Some(row) = rows.next()? {
        let link: String = row.get(6)?;
        parties.push(Party {
            place: row.get(0)?,
            kind: from_word(&row.get::<_, String>(1)?)?,
            joined: row.get(2)?,
            child: row.get(3)?,
            person: row.get(4)?,
            number: row.get(5)?,
            link: serde_json::from_str(&link).map_err(|e| Error::new(e.to_string()))?,
        });
    }
    Ok(Session { id: id.to_owned(), began, ended, deleted, parties })
}

/// The records about a conversation and the persons in it, for one purpose. Each
/// signature is checked: one that was changed in the database is an error, and so no
/// answer is a yes.
fn records(
    db: &Connection,
    key: &PublicKey,
    session: &Session,
    purpose: Option<&str>,
) -> Result<Vec<Filed>, Error> {
    let persons: Vec<_> = session.parties.iter().filter_map(|p| p.person.as_deref()).collect();
    let sql = "
        SELECT r.seq, r.session, r.party, r.person, r.salt, e.signed, r.handle,
            EXISTS (
                SELECT 1 FROM disputed d JOIN dispute x ON x.id = d.dispute
                WHERE d.record = r.seq AND x.closed IS NULL
            )
        FROM record r JOIN event e USING (seq)
        WHERE NOT r.void AND (?2 IS NULL OR r.purpose = ?2)
            AND ((r.session = ?1 AND r.person IS NULL)
                OR r.person IN (SELECT value FROM json_each(?3)))
        ORDER BY r.seq";
    let persons = json!(persons).to_string();
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query(params![session.id, purpose, persons])?;
    let mut found: Vec<Filed> = Vec::new();
    while let Some(row) = rows.next()? {
        let handle: String = row.get(6)?;
        let about = about_of(row.get(1)?, row.get(2)?, row.get(3)?)?;
        let (salt, signed): (Vec<u8>, Option<String>) = (row.get(4)?, row.get(5)?);
        let body = signed
            .and_then(|signed| key.open(RECORD, &signed))
            .and_then(|text| serde_json::from_str::<Body>(&text).ok())
            .filter(|body| body.handle == handle && body.subject == subject(&salt, &about))
            .ok_or_else(|| Error::new(format!("record {handle} was changed in the database")))?;
        let replaces = body.replaces.as_ref();
        let replaces = replaces
            .and_then(|name| found.iter().find(|one| one.body.handle == *name))
            .map(|one| one.seq);
        found.push(Filed { seq: row.get(0)?, about, body, replaces, disputed: row.get(7)? });
    }
    Ok(found)
}

impl Change<'_> {
    pub(crate) fn records(
        &self,
        session: &Session,
        purpose: Option<&str>,
    ) -> Result<Vec<Filed>, Error> {
        records(&self.db, self.signer.public(), session, purpose)
    }

    /// Adds an entry to the journal. `text` has no name, number, person, call or
    /// session.
    pub(crate) fn event(&mut self, kind: &str, text: &Value) -> Result<u64, Refusal> {
        let mut body = text.clone();
        body["event"] = kind.into();
        body["time"] = self.now.into();
        self.open_event(&body, None)
    }

    fn open_event(&mut self, body: &Value, signed: Option<&str>) -> Result<u64, Refusal> {
        // The names in `body` are ASCII and in order, and its numbers are whole: that
        // is the canonical form of RFC 8785.
        let text = body.to_string();
        let salt: [u8; 32] = random()?;
        let code = mac(&salt, &[text.as_bytes()]);
        self.chain(Some(&salt), Some(&text), signed, code)
    }

    fn chain(
        &mut self,
        salt: Option<&[u8; 32]>,
        text: Option<&str>,
        signed: Option<&str>,
        code: Hash,
    ) -> Result<u64, Refusal> {
        let head = &mut self.head;
        head.seq += 1;
        head.time = self.now;
        head.chain = next(&head.chain, head.seq, &code);
        let sql = "INSERT INTO event (seq, time, salt, body, signed, code, chain)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)";
        let values = params![head.seq, self.now, salt, text, signed, code, head.chain];
        self.db.prepare_cached(sql)?.execute(values)?;
        Ok(head.seq)
    }

    fn new_epoch(&mut self, why: &str, replayed: Option<usize>) -> Result<(), Refusal> {
        self.head.epoch = random_name("")?;
        let sql = "INSERT INTO epoch (id, since) VALUES (?1, ?2)";
        self.db.execute(sql, params![self.head.epoch, self.head.seq + 1])?;
        let text = json!({"epoch": self.head.epoch, "why": why, "replayed": replayed});
        self.event("epoch", &text)?;
        // Whoever records is to ask at once.
        self.db.execute("UPDATE session SET changed = ?1", [self.head.seq])?;
        Ok(())
    }

    /// Who of the staff did what the last entry of the journal says.
    pub(crate) fn staff_act(&mut self, act: &Value) -> Result<(), Refusal> {
        let sealed = seal(&self.keys.fields, "staff", act.to_string().as_bytes())?;
        let sql = "INSERT INTO staff_act (seq, act) VALUES (?1, ?2)";
        self.db.execute(sql, params![self.head.seq, sealed])?;
        Ok(())
    }

    /// Files a record: signed, in the journal and in the working tables. Returns its
    /// handle.
    pub(crate) fn file(&mut self, filing: Filing<'_>) -> Result<(), Refusal> {
        let Filing { about, since, origin, mut body } = filing;
        let salt: [u8; 32] = random()?;
        body.subject = subject(&salt, &about);
        let whom = if about.person().is_some() { "person" } else { "participant" };
        whom.clone_into(&mut body.about);
        body.since = since;
        let evidence = crate::model::evidence(&body.evidence);
        body.level = evidence.iter().map(|one| one.level().number()).max().unwrap_or(0);
        let value = serde_json::to_value(&body).map_err(|e| Error::new(e.to_string()))?;
        let signed = self.signer.sign(RECORD, &value.to_string())?;
        let seq = self.open_event(
            &json!({"event": "record", "time": self.now, "record": value}),
            Some(&signed),
        )?;
        let sql = "INSERT INTO record (seq, handle, purpose, session, party, person, salt, origin)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)";
        self.db.execute(
            sql,
            params![
                seq,
                body.handle,
                body.purpose,
                about.session(),
                about.party(),
                about.person(),
                salt,
                origin
            ],
        )?;
        self.touch(about.session(), about.person())
    }

    /// Marks the conversations that a change can concern, so that whoever records them
    /// asks at once.
    pub(crate) fn touch(&self, session: Option<&str>, person: Option<&str>) -> Result<(), Refusal> {
        let sql = "UPDATE session SET changed = ?1 WHERE id = ?2
            OR id IN (SELECT session FROM party WHERE person = ?3)";
        self.db.prepare_cached(sql)?.execute(params![self.head.seq, session, person])?;
        Ok(())
    }

    fn add_stop(&mut self, line: &Line, copied: bool) -> Result<(), Refusal> {
        let sql = "INSERT INTO stop (number, act, mac, copied) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![line.number, line.act, line.mac, copied])?;
        self.head.stops = line.number;
        self.head.stop_mac = line.mac;
        Ok(())
    }

    fn exists(&self, sql: &str, id: &str) -> Result<bool, Refusal> {
        Ok(self.db.query_row(sql, [id], |_| Ok(())).optional()?.is_some())
    }

    fn has_session(&self, id: &str) -> Result<bool, Refusal> {
        self.exists("SELECT 1 FROM session WHERE id = ?1", id)
    }

    /// Does an act in the working tables and the journal. After a restore some of what
    /// it names is not there: a yes that was lost needs no stop.
    fn apply(&mut self, act: &Act) -> Result<(), Refusal> {
        match act {
            Act::No { handle, about, purpose, recipient, answer, prompt, by, time } => {
                let what = Refused {
                    handle: handle.clone(),
                    purpose: purpose.clone(),
                    recipient: recipient.clone(),
                };
                self.file_no(what, about.clone(), *time, *answer, prompt.clone(), by)
            }
            Act::Dispute { id, time, person, session, party, refused } => {
                if self.exists("SELECT 1 FROM dispute WHERE id = ?1", id)? {
                    return Ok(());
                }
                if let (Some(person), Some(session)) = (person, session) {
                    for one in refused {
                        let (person, session) = (person.clone(), Some(session.clone()));
                        let about = About::Person { person, session };
                        let refused = AnswerWord::Refused;
                        self.file_no(one.clone(), about, *time, refused, None, "contact")?;
                    }
                }
                self.dispute(id, *time, person.as_deref(), session.as_deref(), *party)
            }
            Act::Delete { session } => {
                self.db.execute("UPDATE session SET deleted = 1 WHERE id = ?1", [session])?;
                self.event("delete", &json!({}))?;
                self.touch(Some(session), None)
            }
            Act::Erase { person, keep } => self.erase(person, *keep),
            Act::ContactAdded { id, person, kind, search, time } => {
                // The one who adds it stores its value too. After a restore that is
                // lost, and what is left is that somebody has this number.
                let sql = "INSERT OR IGNORE INTO contact
                    (id, person, kind, search, since, confirmed) VALUES (?1, ?2, ?3, ?4, ?5, 0)";
                self.db.execute(sql, params![id, person, word(kind), search, time])?;
                self.event("contact-added", &json!({}))?;
                Ok(())
            }
            Act::ContactEnded { id, time } => {
                let sql = "UPDATE contact SET ended = ?2 WHERE id = ?1 AND ended IS NULL";
                self.db.execute(sql, params![id, time])?;
                self.event("contact-ended", &json!({}))?;
                Ok(())
            }
            Act::ContactStopped { id } => {
                self.db.execute("UPDATE contact SET stopped = 1 WHERE id = ?1", [id])?;
                let sql = "UPDATE asked SET state = 'stopped' WHERE contact = ?1
                    AND state = 'waiting'";
                self.db.execute(sql, [id])?;
                self.event("contact-stopped", &json!({}))?;
                Ok(())
            }
            Act::NoStaff { person } => {
                self.db.execute("UPDATE person SET staff = 0 WHERE id = ?1", [person])?;
                self.event("no-staff", &json!({}))?;
                self.touch(None, Some(person))
            }
            Act::Joined { session, party, kind, time } => {
                if !self.has_session(session)? {
                    return Ok(());
                }
                let sql = "INSERT OR IGNORE INTO party (session, place, kind, joined)
                    VALUES (?1, ?2, ?3, ?4)";
                self.db.execute(sql, params![session, party, word(kind), time])?;
                self.event("joined", &json!({"kind": kind}))?;
                self.touch(Some(session), None)
            }
            Act::Child { session, party } => {
                let sql = "UPDATE party SET child = 1 WHERE session = ?1 AND place = ?2";
                self.db.execute(sql, params![session, party])?;
                self.event("child", &json!({}))?;
                self.touch(Some(session), None)
            }
            Act::TakenFor { session, party, person } => {
                let sql = "UPDATE party SET person = ?3 WHERE session = ?1 AND place = ?2
                    AND person IS NULL AND EXISTS (SELECT 1 FROM person WHERE id = ?3)";
                self.db.execute(sql, params![session, party, person])?;
                self.touch(Some(session), None)
            }
        }
    }

    /// Files a no, if it is not there and its conversation is.
    fn file_no(
        &mut self,
        what: Refused,
        about: About,
        time: u64,
        answer: AnswerWord,
        prompt: Option<PromptWord>,
        by: &str,
    ) -> Result<(), Refusal> {
        let Refused { handle, purpose, recipient } = what;
        let lost = match about.session() {
            Some(session) => !self.has_session(session)?,
            None => false,
        };
        if lost || self.exists("SELECT 1 FROM record WHERE handle = ?1", &handle)? {
            return Ok(());
        }
        // Without a session it reaches every conversation of the person.
        let since = about.session().is_none().then_some(0);
        let body = Body {
            handle,
            time,
            about: String::new(),
            subject: String::new(),
            since: None,
            purpose,
            recipient,
            answer,
            detail: None,
            until: None,
            prompt,
            by: by.to_owned(),
            evidence: Vec::new(),
            level: 0,
            replaces: None,
        };
        self.file(Filing { about, since, origin: None, body })
    }

    /// "That was not me": what was filed for the person, and what the lines agreed to
    /// that were taken for them. With a `session` only what comes from that call.
    fn dispute(
        &mut self,
        id: &str,
        time: u64,
        person: Option<&str>,
        session: Option<&str>,
        party: usize,
    ) -> Result<(), Refusal> {
        let sql = "INSERT INTO dispute (id, time, person, session, party)
            VALUES (?1, ?2, ?3, ?4, ?5)";
        self.db.execute(sql, params![id, time, person, session, party])?;
        let sql = "INSERT INTO disputed (dispute, record)
            SELECT ?1, seq FROM record r WHERE
                (person = ?2 AND (?3 IS NULL OR session = ?3 OR origin = ?3))
                OR (person IS NULL AND ?3 IS NOT NULL AND session = ?3 AND party = ?4)
                OR (person IS NULL AND ?3 IS NULL AND EXISTS (
                    SELECT 1 FROM party p
                    WHERE p.session = r.session AND p.place = r.party AND p.person = ?2))";
        self.db.execute(sql, params![id, person, session, party])?;
        let records = handles_of(&self.db, id)?;
        self.event("dispute", &json!({"dispute": id, "records": records}))?;
        self.touch(session, person)
    }

    /// Removes a person: the key of their fields, their contacts, and every link from a
    /// record to them. With `keep` the entries of the journal can still be opened. They
    /// then show that somebody agreed, and not who.
    fn erase(&mut self, person: &str, keep: bool) -> Result<(), Refusal> {
        if !keep {
            let sql = "UPDATE event SET salt = NULL, body = NULL, signed = NULL
                WHERE seq IN (SELECT seq FROM record WHERE person = ?1)";
            self.db.execute(sql, [person])?;
        }
        self.touch(None, Some(person))?;
        for sql in [
            "UPDATE session SET calls = NULL
                WHERE id IN (SELECT session FROM party WHERE person = ?1)",
            "DELETE FROM basis WHERE record IN (SELECT seq FROM record WHERE person = ?1)",
            "DELETE FROM disputed WHERE record IN (SELECT seq FROM record WHERE person = ?1)",
            "DELETE FROM record WHERE person = ?1",
            "UPDATE dispute SET person = NULL WHERE person = ?1",
            "DELETE FROM asked WHERE person = ?1",
            "UPDATE party SET person = NULL, number = NULL, link = '[]' WHERE person = ?1",
            "DELETE FROM contact WHERE person = ?1",
            "DELETE FROM person WHERE id = ?1",
        ] {
            self.db.execute(sql, [person])?;
        }
        self.event("erased", &json!({}))?;
        Ok(())
    }

    /// The key that seals the fields of a person.
    pub(crate) fn person_key(&self, person: &str) -> Result<SealKey, Refusal> {
        person_key(&self.db, self.keys, person)
    }
}

/// The key that seals the fields of a person.
pub(crate) fn person_key(
    db: &Connection,
    keys: &StoreKeys,
    person: &str,
) -> Result<SealKey, Refusal> {
    let sql = "SELECT key FROM person WHERE id = ?1";
    let sealed: Option<Vec<u8>> = db.query_row(sql, [person], |row| row.get(0)).optional()?;
    let sealed =
        sealed.ok_or_else(|| Refusal::new(404, "unknown-person", "there is no such person"))?;
    let key = unseal(&keys.fields, "person", &sealed)?;
    Ok(key.try_into().map_err(|_| Error::new("the key of a person is damaged"))?)
}

pub(crate) fn handles_of(db: &Connection, dispute: &str) -> Result<Vec<String>, Error> {
    let sql = "SELECT handle FROM record JOIN disputed ON record = seq WHERE dispute = ?1
        ORDER BY seq";
    let mut statement = db.prepare(sql)?;
    Ok(statement.query_map([dispute], |row| row.get(0))?.collect::<Result<_, _>>()?)
}

/// Whether `answer` is a yes. Every other one ends a yes.
pub(crate) const fn is_yes(answer: AnswerWord) -> bool {
    matches!(answer, AnswerWord::Given)
}

/// Why a test may end the stop log.
#[cfg(test)]
impl Store {
    pub(crate) fn break_stop_log(&mut self) {
        self.stop_log.break_for_test();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stop_is_in_the_stop_log_or_the_answer_says_that_it_is_not() {
        let place = std::env::temp_dir().join(format!("consent-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, 1000).expect("a store");
        let act = |id: &str| [Act::ContactStopped { id: id.to_owned() }];
        let lines = || {
            std::fs::read_to_string(stops.join("stops.log")).expect("the stop log").lines().count()
        };
        assert_eq!(store.stop(1000, &act("a"), |_| Ok(())).expect("done"), ((), true));
        assert_eq!(lines(), 1);
        // The other volume is gone. The stop holds, and the answer says so.
        store.break_stop_log();
        assert_eq!(store.stop(2000, &act("b"), |_| Ok(())).expect("done"), ((), false));
        assert_eq!((lines(), store.head.stops), (1, 2));
        drop(store);
        // The next start writes what is missing, and that is no reason to stay closed.
        let store = Store::open(&data, &stops, 3000).expect("a store");
        assert_eq!((lines(), &store.closed), (2, &None));
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    #[test]
    fn two_quiet_intervals_have_different_checkpoints() {
        let place = std::env::temp_dir().join(format!("consent-quiet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa87).expect("the directories");
        let mut store = Store::open(&data, &stops, 1000).expect("a store");
        let chains: Vec<_> = (2..5)
            .map(|time| {
                store.checkpoint(time * 1000).expect("a checkpoint");
                store.head.chain
            })
            .collect();
        assert!(chains[0] != chains[1] && chains[1] != chains[2]);
        assert_eq!(store.verify().expect("a good journal").entries, 3);
        drop(store);
        let store = Store::open(&data, &stops, 9000).expect("a store");
        assert_eq!(store.closed, None);
        std::fs::remove_dir_all(&place).expect("removed");
    }
}
