// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The database, the journal in it, and what a start compares.

use std::collections::BTreeSet;
use std::fs::File;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension as _, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::crypto::{
    Hash, PublicKey, SealKey, Signer, SigningAlgorithm, StoreKeys, base64url, from_base64url, hash,
    mac, random, random_name, seal, unseal,
};
use crate::error::Refusal;
use crate::model::{
    About, Act, AnswerWord, Body, DAY_MS, Found, KindWord, Proof, Refused, from_word, word,
};
use crate::rules_file::{Keep, RulesFile};
use crate::stop_log::{self, Line, Mark, StopLog};
use crate::{Error, files, json_error};

const DATABASE: &str = "consent.sqlite";
const STORE_KEY: &str = "store-key";
const SIGNING_KEY: &str = "signing-key.pem";
const PUBLIC_KEY_FILE: &str = "signing-public-key.pem";

mod keep;

pub(crate) use keep::{REMEMBERED_MS, receipt_code};

/// Marks a file as one of this program: "cons".
const APPLICATION_ID: i32 = 0x636f_6e73;
/// The format of the tables. A program refuses every other one.
const FORMAT: i32 = 3;

/// How long after the last entry the clock can say so without somebody who confirms it. A server
/// that runs has a checkpoint each day at least.
const MAX_SILENCE_MS: u64 = 7 * DAY_MS;

/// The kinds of things that are signed.
const RECORD: &str = "consent-record+json";
const CHECKPOINT: &str = "consent-checkpoint+json";

const TABLES: &str = "
    CREATE TABLE head (
        only INTEGER PRIMARY KEY CHECK (only = 1),
        epoch TEXT NOT NULL, seq INTEGER NOT NULL, chain BLOB NOT NULL, time INTEGER NOT NULL,
        stops INTEGER NOT NULL, stop_mac BLOB NOT NULL,
        rules INTEGER, rules_hash BLOB,
        -- An erasure has blanked acts that the stop log still has.
        rewrite INTEGER NOT NULL DEFAULT 0
    ) STRICT;
    CREATE TABLE epoch (id TEXT PRIMARY KEY, since INTEGER NOT NULL) STRICT;
    -- The journal. An erasure removes salt, body and signed; the code stays.
    CREATE TABLE event (
        seq INTEGER PRIMARY KEY, time INTEGER NOT NULL,
        salt BLOB, body TEXT, signed TEXT, code BLOB NOT NULL, chain BLOB NOT NULL
    ) STRICT;
    CREATE TABLE stop (
        number INTEGER PRIMARY KEY, act BLOB, hash BLOB NOT NULL, mac BLOB NOT NULL,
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

/// What format 2 has more than format 1, which 0.1 made: the tokens of signed numbers.
const FORMAT_2: &str = "
    ALTER TABLE party ADD COLUMN signed TEXT;
    ALTER TABLE party ADD COLUMN token TEXT;
    -- Its link was made while the server ran with an emulation.
    ALTER TABLE party ADD COLUMN test INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX party_token ON party (token);
    CREATE TABLE token (
        value TEXT PRIMARY KEY, session TEXT NOT NULL, time INTEGER NOT NULL,
        replayed INTEGER NOT NULL DEFAULT 0
    ) STRICT;
";

/// What format 3 has more than format 2, which 0.2 made.
const FORMAT_3: &str = "
    -- From when on a record counts for all conversations of a person. The signed text does not
    -- have it, and the code of its subject covers it. NULL for one of 0.2, whose text has it.
    ALTER TABLE record ADD COLUMN since INTEGER;
    -- Why it has to stay.
    ALTER TABLE session ADD COLUMN hold TEXT;
    CREATE INDEX session_held ON session (id) WHERE hold IS NOT NULL;
    -- Its Call-IDs and the codes of its numbers were removed.
    ALTER TABLE session ADD COLUMN aged INTEGER NOT NULL DEFAULT 0;
    -- All of its data was removed.
    ALTER TABLE session ADD COLUMN removed INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX session_deleted ON session (id) WHERE deleted AND NOT removed;
    CREATE INDEX record_origin ON record (origin);
    CREATE INDEX decision_session ON decision (session);
    CREATE INDEX asked_session ON asked (session);
    CREATE INDEX dispute_session ON dispute (session);
    CREATE INDEX dispute_open ON dispute (id) WHERE closed IS NULL;
    CREATE INDEX token_session ON token (session);
    CREATE INDEX reference_session ON reference (session);
    -- What is left of a yes after a deletion. The entry of the journal has codes with this salt.
    CREATE TABLE receipt (
        seq INTEGER PRIMARY KEY, session TEXT NOT NULL, party INTEGER NOT NULL, salt BLOB NOT NULL,
        ends INTEGER NOT NULL
    ) STRICT;
    CREATE INDEX receipt_session ON receipt (session);
    -- Who does not want that call data is kept for the interest of the operator: a line of one
    -- call, or a person for all of theirs. And why it is kept all the same.
    CREATE TABLE objection (
        id TEXT PRIMARY KEY, time INTEGER NOT NULL, session TEXT, party INTEGER, person TEXT,
        overruled TEXT
    ) STRICT;
    CREATE INDEX objection_session ON objection (session);
    CREATE INDEX objection_person ON objection (person);
    -- Which conversation or person it is about, so that a hold on that keeps it.
    ALTER TABLE staff_act ADD COLUMN session TEXT;
    ALTER TABLE staff_act ADD COLUMN person TEXT;
    CREATE INDEX staff_act_session ON staff_act (session);
    CREATE INDEX staff_act_person ON staff_act (person);
    -- To find the entries of a decision and of a dispute, which name records.
    CREATE INDEX event_about ON event (coalesce(body ->> '$.decision', body ->> '$.dispute'))
        WHERE coalesce(body ->> '$.decision', body ->> '$.dispute') IS NOT NULL;
";

/// For [`OPEN_SESSIONS`]. It is no part of a format: an earlier version of this program can go on
/// with a database that has it.
const SESSION_OPEN: &str =
    "CREATE INDEX IF NOT EXISTS session_open ON session (began) WHERE ended IS NULL";

/// For [`SESSIONS_BESIDE`], and no part of a format either.
const SESSION_BEGAN: &str = "CREATE INDEX IF NOT EXISTS session_began ON session (began)";

/// For the acts that the stop log lacks, while it cannot be written. It is no part of a format.
const STOP_UNCOPIED: &str =
    "CREATE INDEX IF NOT EXISTS stop_uncopied ON stop (number) WHERE NOT copied";

/// The conversations that began in a time, but for one and for those that were over at another
/// time, with what a recorder knows them by.
const SESSIONS_BESIDE: &str = "SELECT calls, began, ended FROM session INDEXED BY session_began
    WHERE began BETWEEN ?1 AND ?2 AND id != ?3 AND (ended IS NULL OR ended > ?4)
        AND calls IS NOT NULL";

/// The most parties of one conversation. One more is there without being known, and then every
/// answer is no.
pub(crate) const MAX_PARTIES: usize = 64;

/// The calls that go on and began after a time. A recorder asks for them twice a second, so this
/// reads no other ones.
pub(crate) const OPEN_SESSIONS: &str = "SELECT id, calls, changed, deleted, recorder FROM session
    WHERE ended IS NULL AND began > ?1 ORDER BY began";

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
#[expect(clippy::struct_excessive_bools, reason = "each one is about something else")]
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
    /// It runs with an emulation of signed numbers.
    is_test: bool,
    /// The rules have an end for what is stored, so a wrong clock could remove it.
    has_end: bool,
    /// The stop log can lack acts that the database has.
    is_behind: bool,
    pub(crate) last_yes: LastYes,
    /// The day on which all that was too old was last removed, and under which rules.
    swept: Option<(u64, Keep)>,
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
    transaction.execute_batch(FORMAT_2)?;
    transaction.execute_batch(FORMAT_3)?;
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

/// Brings the database of an earlier version to the format of this one.
fn upgrade(db: &mut Connection) -> Result<(), Error> {
    let number = |name| db.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
    let (application, format) = (number("application_id")?, number("user_version")?);
    match format {
        _ if application != APPLICATION_ID => {}
        FORMAT => return Ok(()),
        1 | 2 => {
            let transaction = db.transaction()?;
            if format == 1 {
                transaction.execute_batch(FORMAT_2)?;
            }
            transaction.execute_batch(FORMAT_3)?;
            transaction.pragma_update(None, "user_version", FORMAT)?;
            transaction.commit()?;
            eprintln!(
                "consent-server: the database was one of 0.{format} and has the new format now"
            );
            return Ok(());
        }
        _ => {}
    }
    Err(Error::new("the database is not one of this version of consent-server"))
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
    /// Its number, by which it is known whether a no or a yes was later.
    pub(crate) seq: u64,
    pub(crate) about: About,
    pub(crate) body: Body,
    /// From when on it counts for all conversations of a person.
    pub(crate) since: Option<u64>,
    pub(crate) replaces: Option<u64>,
    pub(crate) disputed: bool,
}

pub(crate) struct Party {
    pub(crate) place: usize,
    pub(crate) kind: KindWord,
    pub(crate) joined: u64,
    pub(crate) child: bool,
    /// There is an open dispute about this line or its person, whatever is on file for them.
    pub(crate) disputed: bool,
    pub(crate) person: Option<String>,
    pub(crate) number: Option<String>,
    pub(crate) link: Vec<Proof>,
}

pub(crate) struct Session {
    pub(crate) id: String,
    pub(crate) began: u64,
    pub(crate) ended: Option<u64>,
    pub(crate) deleted: bool,
    /// Its Call-IDs and the codes of its numbers were removed.
    pub(crate) aged: bool,
    /// All of its data was removed.
    pub(crate) removed: bool,
    pub(crate) parties: Vec<Party>,
}

/// The numbers of the last yeses that can turn out to be somebody's. Nobody has to search for them:
/// at a start both are that of the last entry, and then one more no is filed than has to be.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LastYes {
    /// The last one of a line without a name.
    pub(crate) nobodys: u64,
    /// The last one for all calls of a person, whoever that is.
    pub(crate) for_all: u64,
}

/// A change that is all there or not at all.
pub(crate) struct Change<'a> {
    pub(crate) db: rusqlite::Transaction<'a>,
    pub(crate) keys: &'a StoreKeys,
    signer: &'a Signer,
    is_test: bool,
    head: Head,
    last_yes: LastYes,
    /// The time of this change.
    pub(crate) now: u64,
}

/// The secret of the store.
fn store_keys(data: &Path) -> Result<StoreKeys, Error> {
    let path = data.join(STORE_KEY);
    let secret = from_base64url(files::read_private(&path)?.trim());
    let secret = secret.and_then(|bytes| bytes.try_into().ok());
    let secret =
        secret.ok_or_else(|| Error::new(format!("{}: this is no store key", path.display())))?;
    Ok(StoreKeys::new(&secret))
}

/// For a check that changes nothing: the journal is the same in all formats.
fn check_format(db: &Connection) -> Result<(), Error> {
    let number = |name| db.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
    let is_known = (1..=FORMAT).contains(&number("user_version")?);
    if number("application_id")? != APPLICATION_ID || !is_known {
        return Err(Error::new("the database is not one of this version of consent-server"));
    }
    Ok(())
}

fn read_head(db: &Connection) -> Result<Head, Error> {
    let sql = "SELECT epoch, seq, chain, time, stops, stop_mac FROM head";
    Ok(db.query_row(sql, [], |row| {
        Ok(Head {
            epoch: row.get(0)?,
            seq: row.get(1)?,
            chain: row.get(2)?,
            time: row.get(3)?,
            stops: row.get(4)?,
            stop_mac: row.get(5)?,
        })
    })?)
}

/// How a database and the files beside it fit together.
enum Finding {
    /// They do. With `true` the stop log lacks acts that it could not take earlier.
    Fits(bool),
    /// The database lacks these acts, or is an older copy.
    Behind(Vec<Line>),
    /// Nobody can tell.
    Unclear(String),
}

/// The act in a line. `None` if it is blank.
fn read_act(keys: &StoreKeys, line: &Line) -> Result<Option<Act>, Error> {
    let Some(act) = &line.act else { return Ok(None) };
    let text = unseal(&keys.fields, "stop", act)?;
    let act = serde_json::from_slice(&text);
    act.map(Some).map_err(|_| Error::new("an act of the stop log cannot be read"))
}

/// Whether another act says of each blank line that it blanked it. Without that somebody
/// else could take a withdrawal out of the file, and the chain would still hold.
fn blanks_are_listed(keys: &StoreKeys, lines: &[Line]) -> Result<bool, Error> {
    let mut blank: Vec<_> =
        lines.iter().filter(|line| line.act.is_none()).map(|line| line.number).collect();
    if blank.is_empty() {
        return Ok(true);
    }
    for line in lines {
        if let Some(act) = read_act(keys, line)? {
            blank.retain(|number| !act.blanks().contains(number));
        }
    }
    Ok(blank.is_empty())
}

/// Compares, and changes nothing.
fn examine(
    db: &Connection,
    keys: &StoreKeys,
    key: &PublicKey,
    head: &Head,
    found: stop_log::Found,
) -> Result<Finding, Error> {
    let known = |epoch: &str| {
        let sql = "SELECT 1 FROM epoch WHERE id = ?1";
        Ok::<_, Error>(db.query_row(sql, [epoch], |_| Ok(())).optional()?.is_some())
    };
    let unclear = |why: &str| Ok(Finding::Unclear(why.to_owned()));
    if !blanks_are_listed(keys, &found.lines)? {
        return unclear("an act was taken out of the stop log, and no erasure or deletion did it");
    }
    let mut restored = false;
    let mut marks = vec![(found.mark, None)];
    if let Some(signed) = &found.checkpoint {
        let Some(text) = key.open(CHECKPOINT, signed) else {
            return unclear("the last checkpoint is not signed by this server");
        };
        let parts = || {
            let value: Value = serde_json::from_str(&text).ok()?;
            let mark =
                Mark { epoch: value["epoch"].as_str()?.to_owned(), seq: value["seq"].as_u64()? };
            Some((mark, from_base64url(value["chain"].as_str()?)))
        };
        let Some((mark, chain)) = parts() else {
            return unclear("the last checkpoint cannot be read");
        };
        marks.push((mark, chain));
    }
    for (mark, chain) in marks {
        if !known(&mark.epoch)? || (mark.epoch == head.epoch && mark.seq > head.seq) {
            // It comes from a time after the copy that this database is.
            restored = true;
        } else if let Some(chain) = chain {
            let sql = "SELECT chain FROM event WHERE seq = ?1";
            let ours = db.query_row(sql, [mark.seq], |row| row.get::<_, Vec<u8>>(0));
            if mark.seq > 0 && ours.optional()? != Some(chain) {
                return unclear("the journal is not the one of the last checkpoint");
            }
        }
    }

    let count = found.lines.len() as u64;
    let common = count.min(head.stops);
    if common > 0 {
        let sql = "SELECT mac FROM stop WHERE number = ?1";
        let ours: Vec<u8> = db.query_row(sql, [common], |row| row.get(0))?;
        let theirs = usize::try_from(common).ok().and_then(|n| found.lines.get(n - 1));
        if theirs.is_none_or(|line| line.mac[..] != ours) {
            return unclear("the stop log is not the one of this database");
        }
    }
    if count < head.stops {
        let sql = "SELECT count(*) FROM stop WHERE number > ?1 AND copied";
        let lost: u64 = db.query_row(sql, [count], |row| row.get(0))?;
        if lost > 0 {
            return unclear(&format!("the stop log lacks {lost} acts that it once had"));
        }
    }
    let missing: Vec<_> = found.lines.into_iter().filter(|line| line.number > head.stops).collect();
    Ok(if restored || !missing.is_empty() {
        Finding::Behind(missing)
    } else {
        Finding::Fits(count < head.stops)
    })
}

/// Checks a journal, and the stop log if its directory is given. It changes nothing. The
/// key is the public one in the file `key`, or the one beside the database.
///
/// # Errors
///
/// The first thing that is wrong.
pub fn verify(data: &Path, stop_log: Option<&Path>, key: Option<&Path>) -> Result<Verified, Error> {
    let _lock = files::lock(data)?;
    let path = key.map_or_else(|| data.join(PUBLIC_KEY_FILE), Path::to_owned);
    let key = PublicKey::from_pem(&files::read(&path)?)
        .ok_or_else(|| Error::new(format!("{}: this is no key for ML-DSA", path.display())))?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let db = Connection::open_with_flags(data.join(DATABASE), flags)?;
    check_format(&db)?;
    let head = read_head(&db)?;
    let verified = verify_journal(&db, &key, &head)?;
    if let Some(stop_log) = stop_log {
        let keys = store_keys(data)?;
        let (_log, found) = StopLog::open(stop_log, &keys.stops)?;
        match examine(&db, &keys, &key, &head, found.map_err(Error::new)?)? {
            Finding::Fits(_) => {}
            Finding::Behind(missing) => {
                return Err(Error::new(format!(
                    "the database is behind the stop log or the last mark: the next start does {} \
                     acts again and begins a new epoch",
                    missing.len()
                )));
            }
            Finding::Unclear(why) => return Err(Error::new(why)),
        }
    }
    Ok(verified)
}

impl Store {
    /// Opens the database and compares it with the stop log, the last checkpoint and
    /// the mark. What it lacks is replayed. What is unclear closes it.
    pub(crate) fn open(data: &Path, stop_log: &Path, is_test: bool) -> Result<Self, Error> {
        let lock = files::lock(data)?;
        let keys = store_keys(data)?;
        let path = data.join(SIGNING_KEY);
        let signer = Signer::from_pem(&files::read_private(&path)?)
            .map_err(|error| Error::new(format!("{}: {error}", path.display())))?;

        let mut db = connect(&data.join(DATABASE), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        upgrade(&mut db)?;
        db.execute(SESSION_OPEN, [])?;
        db.execute(SESSION_BEGAN, [])?;
        db.execute(STOP_UNCOPIED, [])?;
        let head = read_head(&db)?;
        let (stop_log, found) = StopLog::open(stop_log, &keys.stops)?;
        let last_yes = LastYes { nobodys: head.seq, for_all: head.seq };
        let mut store = Self {
            db,
            keys,
            signer,
            head,
            stop_log,
            closed: None,
            failed: false,
            is_test,
            has_end: false,
            is_behind: false,
            last_yes,
            swept: None,
            _lock: lock,
        };
        let compared = match found {
            Ok(found) => store.compare(found)?,
            Err(why) => Err(why),
        };
        store.closed = compared.err();
        store.is_behind = true;
        Ok(store)
    }

    /// The comparison at a start. The inner error is why the server stays closed.
    fn compare(&mut self, found: stop_log::Found) -> Result<Result<(), String>, Error> {
        match examine(&self.db, &self.keys, self.signer.public(), &self.head, found)? {
            Finding::Fits(false) => {}
            Finding::Fits(true) => {
                self.is_behind = true;
                self.copy_stops();
            }
            Finding::Unclear(why) => return Ok(Err(why)),
            Finding::Behind(missing) => {
                self.catch_up(&missing)?;
                // What an act removed again is overwritten in the file too.
                self.truncate()?;
            }
        }
        self.rewrite_stops();
        Ok(Ok(()))
    }

    /// Does the acts again that the database lacks.
    fn catch_up(&mut self, missing: &[Line]) -> Result<(), Error> {
        let acts = missing.iter().map(|line| read_act(&self.keys, line));
        let acts = acts.collect::<Result<Vec<_>, Error>>()?;
        // With the time of the last entry: whether the clock is right is judged afterwards.
        self.change_at(self.head.time, |change| {
            if !missing.is_empty() {
                // The stop log goes on after what the copy has, so it got all of that later.
                change.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
            }
            for (act, line) in acts.iter().zip(missing) {
                change.add_stop(line)?;
                // One without its text is about somebody or something that is removed further on.
                if let Some(act) = act {
                    change.apply(act)?;
                }
            }
            change.new_epoch("restore", Some(missing.len()))
        })
        .map_err(|refusal| Error::new(refusal.detail))?;
        eprintln!(
            "consent-server: the database was behind the stop log or the last mark, as after a \
             restore or a crash. {} acts were done again, and a new epoch began.",
            missing.len()
        );
        Ok(())
    }

    /// The time of an act that is done `now`: that of the last entry if the clock is earlier, or
    /// so much later that it can be wrong. So a wrong clock makes no act look old, and nothing
    /// else either.
    pub(crate) fn act_time(&self, now: u64) -> u64 {
        if self.is_far_later(now) { self.head.time } else { now.max(self.head.time) }
    }

    /// Whether so long nothing happened that the clock can be wrong. That only matters if what is
    /// stored has an end: it would be gone for good.
    const fn is_far_later(&self, now: u64) -> bool {
        self.has_end && self.head.seq > 0 && now > self.head.time.saturating_add(MAX_SILENCE_MS)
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
        if self.is_far_later(now) {
            // The usual reason is a server that was off, and then a release is all it needs.
            return Err(format!(
                "the clock is far later than the last entry, which is of {}. Somebody has to \
                 confirm that it is right",
                keep::day_text(self.head.time)
            ));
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
        self.run(now, &[], work).map(|(result, _)| result)
    }

    /// Does acts that end a yes: in the stop log before they count here. What `more` does
    /// is part of the same change, and can still refuse all of it. Returns whether both
    /// copies are on the disk.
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
            let line = Line::new(&self.keys.stops, &before, number, act);
            before = line.mac;
            lines.push(line);
        }
        self.run(now, &lines, |change| {
            for (act, line) in acts.iter().zip(&lines) {
                change.add_stop(line)?;
                change.apply(act)?;
            }
            more(change)
        })
    }

    /// Makes a change. `lines` go to the stop log when nothing can refuse the change any
    /// more, and before it counts.
    fn run<T>(
        &mut self,
        now: u64,
        lines: &[Line],
        work: impl FnOnce(&mut Change<'_>) -> Result<T, Refusal>,
    ) -> Result<(T, bool), Refusal> {
        if self.failed {
            return Err(Refusal::new(503, "not-ready", "the storage failed"));
        }
        // Also without a line: whoever says something again hears whether it is in both.
        let has_all = self.copy_stops();
        let now = self.act_time(now);
        let db = self.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut change = Change {
            db,
            keys: &self.keys,
            signer: &self.signer,
            is_test: self.is_test,
            head: self.head.clone(),
            last_yes: self.last_yes,
            now,
        };
        let result = work(&mut change)?;
        let Change { db, head, last_yes, .. } = change;
        if head != self.head {
            let sql = "UPDATE head SET epoch = ?1, seq = ?2, chain = ?3, time = ?4, stops = ?5,
                stop_mac = ?6";
            let Head { epoch, seq, chain, time, stops, stop_mac } = &head;
            db.execute(sql, params![epoch, seq, chain, time, stops, stop_mac])?;
        }
        // If only this fails, the stop still holds, and the answer says so.
        let copied = has_all && {
            let added = if lines.is_empty() { Ok(()) } else { self.stop_log.add(lines) };
            added.inspect_err(|error| eprintln!("consent-server: {error}")).is_ok()
        };
        if let (Some(first), false) = (lines.first(), copied) {
            db.execute("UPDATE stop SET copied = 0 WHERE number >= ?1", [first.number])?;
        }
        crash_point("after-stop-log");
        crash_point("before-commit");
        if let Err(error) = db.commit() {
            // The stop log can be ahead of the database. The next start does these acts.
            self.failed = true;
            return Err(error.into());
        }
        crash_point("after-commit");
        self.is_behind |= !copied;
        self.last_yes = last_yes;
        if head != self.head {
            let new_epoch = head.epoch != self.head.epoch;
            self.head = head;
            if let Err(error) = self.stop_log.mark(&self.head.mark(), new_epoch) {
                eprintln!("consent-server: {error}");
            }
        }
        Ok((result, copied))
    }

    /// Writes the acts to the stop log that it could not take earlier. Returns whether
    /// it has them all.
    pub(crate) fn copy_stops(&mut self) -> bool {
        if !self.is_behind {
            return true;
        }
        let copy = |store: &mut Self| -> Result<(), Error> {
            let lines = read_lines(&store.db, "WHERE NOT copied")?;
            if !lines.is_empty() {
                store.stop_log.add(&lines)?;
                store.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
            }
            Ok(())
        };
        let copied = copy(self).inspect_err(|error| eprintln!("consent-server: {error}")).is_ok();
        self.is_behind = !copied;
        copied
    }

    /// The numbers of the acts that name a person.
    pub(crate) fn acts_naming(&self, person: &str) -> Result<Vec<u64>, Error> {
        let mut found = Vec::new();
        for line in read_lines(&self.db, "WHERE act IS NOT NULL")? {
            if read_act(&self.keys, &line)?.is_some_and(|act| act.person() == Some(person)) {
                found.push(line.number);
            }
        }
        Ok(found)
    }

    /// Removes from the stop log what an erasure has blanked here. If it cannot, it is
    /// tried again at each checkpoint and at each start. Returns whether it is done. While the
    /// server is closed it waits for the release: the file can have acts that nobody has here, and
    /// with one of the database alone the next start would not see that.
    pub(crate) fn rewrite_stops(&mut self) -> bool {
        if self.closed.is_some() {
            return false;
        }
        let rewrite = |store: &mut Self| -> Result<(), Error> {
            let sql = "SELECT rewrite FROM head";
            if store.db.query_row(sql, [], |row| row.get::<_, bool>(0))? {
                store.stop_log.rewrite(&read_lines(&store.db, "WHERE copied")?)?;
                store.db.execute("UPDATE head SET rewrite = 0", [])?;
            }
            Ok(())
        };
        rewrite(self).inspect_err(|error| eprintln!("consent-server: {error}")).is_ok()
    }

    /// Signs where the journal is, after one random entry, so that nobody sees from
    /// outside whether anything happened.
    pub(crate) fn checkpoint(&mut self, now: u64) -> Result<(), Refusal> {
        self.change(now, |change| {
            let code = random()?;
            change.chain(None, None, None, code)
        })?;
        self.copy_stops();
        self.rewrite_stops();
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
        let is_other_time = self.act_time(now) != now;
        let act = json!({"act": "release", "by": by, "reason": reason, "closed": self.closed});
        self.change_at(now, |change| {
            if is_other_time {
                change.now = now;
            }
            change.new_epoch("release", None)?;
            change.staff_act(&act, None, None)
        })?;
        let lines = read_lines(&self.db, "")?;
        let checkpoint = self.signed_checkpoint()?;
        self.stop_log.replace(
            &self.keys.stops,
            &lines,
            &self.head.mark(),
            Some(&checkpoint),
            now,
        )?;
        self.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
        (self.closed, self.is_behind) = (None, false);
        self.rewrite_stops();
        Ok(())
    }

    /// Whether the stop log is on the volume of `data`.
    pub(crate) fn shares_volume(&self, data: &Path) -> Result<bool, Error> {
        self.stop_log.shares_volume(data)
    }

    /// Stores which rules are in force, and refuses others with the same version.
    pub(crate) fn set_rules(&mut self, now: u64, rules: &RulesFile) -> Result<(), Error> {
        let (version, hash) = (rules.rules.version(), &rules.hash);
        let sql = "SELECT rules, rules_hash FROM head";
        let known: (Option<u64>, Option<Vec<u8>>) =
            self.db.query_row(sql, [], |row| Ok((row.get(0)?, row.get(1)?)))?;
        if let (Some(old), Some(old_hash)) = known {
            if old == version && old_hash == hash {
                self.has_end = rules.keep != Keep::default();
                return Ok(());
            }
            if version <= old {
                return Err(Error::new(format!(
                    "the rules were changed, and their version is {version}: raise it above {old}"
                )));
            }
        }
        self.has_end = rules.keep != Keep::default();
        self.change_at(now, |change| {
            change
                .db
                .execute("UPDATE head SET rules = ?1, rules_hash = ?2", params![version, hash])?;
            change.rules_event(rules)
        })
        .map_err(|refusal| Error::new(refusal.detail))
    }

    /// Frees what an erasure left in the write-ahead log.
    pub(crate) fn truncate(&self) -> Result<(), Error> {
        self.db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
        Ok(())
    }

    /// The text of a record or a receipt, if this server signed it.
    pub(crate) fn open_record(&self, signed: &str) -> Option<Value> {
        serde_json::from_str(&self.signer.public().open(RECORD, signed)?).ok()
    }

    pub(crate) fn db(&self) -> &Connection {
        &self.db
    }

    pub(crate) fn session(&self, id: &str) -> Result<Session, Refusal> {
        session(&self.db, id, self.is_test)
    }

    pub(crate) fn records(
        &self,
        session: &Session,
        purposes: Option<&[&str]>,
    ) -> Result<Vec<Filed>, Error> {
        records(&self.db, self.signer.public(), session, purposes, self.is_test, false)
    }

    /// The same, for whoever must not lose a no: a record that was changed in the database is one,
    /// to all recipients, because nobody can tell what it was.
    pub(crate) fn records_in_doubt(&self, session: &Session) -> Result<Vec<Filed>, Error> {
        records(&self.db, self.signer.public(), session, None, self.is_test, true)
    }

    /// Whether anything here is about this person. After a restore that can be without their file.
    pub(crate) fn knows(&self, person: &str) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM person WHERE id = ?1)
            OR EXISTS (SELECT 1 FROM contact WHERE person = ?1)
            OR EXISTS (SELECT 1 FROM party WHERE person = ?1)
            OR EXISTS (SELECT 1 FROM record WHERE person = ?1)";
        Ok(self.db.query_row(sql, [person], |row| row.get(0))?)
    }

    /// The number of the last yes of a person, or of a line that is taken for them. 0 if there is
    /// none.
    pub(crate) fn last_yes_of(&self, person: &str) -> Result<u64, Error> {
        let sql = "SELECT coalesce(max(seq), 0) FROM (
                SELECT seq FROM record WHERE person = ?1
                UNION ALL SELECT r.seq FROM party p JOIN record r
                    ON r.session = p.session AND r.party = p.place AND r.person IS NULL
                    WHERE p.person = ?1
            ) JOIN event USING (seq) WHERE coalesce(body ->> '$.record.answer', 'given') = 'given'";
        Ok(self.db.prepare_cached(sql)?.query_row([person], |row| row.get(0))?)
    }

    /// The purposes to which there is a record that a stop of this conversation or person can
    /// reach. This needs the text of none.
    pub(crate) fn purposes_of(
        &self,
        session: &str,
        person: Option<&str>,
    ) -> Result<Vec<String>, Error> {
        let sql = "SELECT DISTINCT purpose FROM record WHERE session = ?1 OR person = ?2
            OR session IN (SELECT session FROM party WHERE person = ?2)";
        let mut statement = self.db.prepare_cached(sql)?;
        let found = statement.query_map([Some(session), person], |row| row.get(0))?;
        Ok(found.collect::<Result<_, _>>()?)
    }

    /// When other conversations had a Call-ID of this one, as far as that is still stored. Each
    /// counts for a day at most, because no recorder looks after it any longer.
    pub(crate) fn shared_times(
        &self,
        session: &Session,
        now: u64,
    ) -> Result<Vec<(u64, u64)>, Refusal> {
        let sql = "SELECT calls FROM session WHERE id = ?1";
        let own = self.db.query_row(sql, [&session.id], |row| row.get::<_, Option<Vec<u8>>>(0))?;
        let Some(own) = own else { return Ok(Vec::new()) };
        let own = CallIds::open(&self.keys, &own)?;
        let mut statement = self.db.prepare_cached(SESSIONS_BESIDE)?;
        let began = session.began;
        // Also after its end: a recorder that did not hear of that can go on.
        let until = now.min(began.saturating_add(DAY_MS));
        let from = began.saturating_sub(DAY_MS);
        let mut rows = statement.query(params![from, until, session.id, began])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let calls = CallIds::open(&self.keys, &row.get::<_, Vec<u8>>(0)?)?;
            if own.has_one_of(&self.keys, &calls) {
                let (began, ended): (u64, Option<u64>) = (row.get(1)?, row.get(2)?);
                let last = began.saturating_add(DAY_MS);
                found.push((began, ended.map_or(last, |ended| ended.min(last))));
            }
        }
        Ok(found)
    }

    /// Whether somebody of a conversation objected, and no member of staff overruled it.
    pub(crate) fn has_objection(&self, session: &str) -> Result<bool, Refusal> {
        let sql = "SELECT EXISTS (SELECT 1 FROM objection WHERE overruled IS NULL
            AND (session = ?1 OR person IN (SELECT person FROM party WHERE session = ?1)))";
        Ok(self.db.query_row(sql, [session], |row| row.get(0))?)
    }
}

/// Checks the whole journal without a network. Returns what it found.
fn verify_journal(db: &Connection, key: &PublicKey, head: &Head) -> Result<Verified, Error> {
    let mut seen = Verified { key: key.id(), ..Verified::default() };
    let sql = "SELECT seq, salt, body, signed, code, chain FROM event ORDER BY seq";
    let mut statement = db.prepare(sql)?;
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
                    let text = key.open(RECORD, &signed);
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
    if (seen.entries, chain) != (head.seq, head.chain) {
        return Err(Error::new("the end of the journal is missing"));
    }
    Ok(seen)
}

/// What [`verify`](crate::verify) found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Verified {
    /// The name of the key that signed the records.
    pub key: String,
    /// The entries of the journal.
    pub entries: u64,
    /// Those with their text. The others are random entries, or were erased.
    pub opened: u64,
    /// Those with a record and its signature.
    pub signed: u64,
}

/// The Call-IDs of a conversation. After an erasure there are only codes over them, with which it
/// can still be seen that another conversation has the same one.
#[derive(Debug, Default)]
pub(crate) struct CallIds {
    pub(crate) plain: BTreeSet<String>,
    codes: BTreeSet<String>,
}

/// Before a code. No Call-ID has it.
const CODE: char = '\0';

impl CallIds {
    pub(crate) fn open(keys: &StoreKeys, sealed: &[u8]) -> Result<Self, Error> {
        let all = unseal(&keys.fields, "calls", sealed)?;
        let all: BTreeSet<String> = serde_json::from_slice(&all)
            .map_err(|error| Error::new(json_error::problem(&error)))?;
        let (codes, plain) = all.into_iter().partition(|one| one.starts_with(CODE));
        Ok(Self { plain, codes })
    }

    fn code(keys: &StoreKeys, id: &str) -> String {
        format!("{CODE}{}", base64url(&keys.search("call-id", &[id])))
    }

    /// Whether this is all that is left of them.
    pub(crate) fn is_erased(&self) -> bool {
        !self.codes.is_empty()
    }

    /// Whether `id` is one of them.
    pub(crate) fn has(&self, keys: &StoreKeys, id: &str) -> bool {
        self.plain.contains(id) || (self.is_erased() && self.codes.contains(&Self::code(keys, id)))
    }

    fn has_one_of(&self, keys: &StoreKeys, other: &Self) -> bool {
        !self.codes.is_disjoint(&other.codes)
            || self.plain.iter().any(|id| other.has(keys, id))
            || other.plain.iter().any(|id| self.has(keys, id))
    }

    /// Only the codes, sealed.
    fn erased(keys: &StoreKeys, sealed: &[u8]) -> Result<Vec<u8>, Error> {
        let Self { plain, mut codes } = Self::open(keys, sealed)?;
        codes.extend(plain.iter().map(|id| Self::code(keys, id)));
        seal(&keys.fields, "calls", json!(codes).to_string().as_bytes())
    }
}

/// Whether the dispute `x` is about the record `r`, whenever that was filed: about what is
/// there for its person, in all calls or in its own, about what its line agreed to, about what
/// lines agreed to that were taken for its person, and about what was filed in its call for the
/// person whom its line is taken for.
const IS_ABOUT: &str = "(
    (r.person = x.person AND (x.session IS NULL OR x.session IN (r.session, r.origin)))
    OR (r.person IS NULL AND r.session = x.session AND r.party = x.party)
    OR (r.person IS NULL AND (x.session IS NULL OR x.session = r.session) AND EXISTS (
        SELECT 1 FROM party p
        WHERE p.session = r.session AND p.place = r.party AND p.person = x.person))
    OR (r.person IS NOT NULL AND x.person IS NULL AND x.session IN (r.session, r.origin)
        AND EXISTS (SELECT 1 FROM party p
            WHERE p.session = x.session AND p.place = x.party AND p.person = r.person))
)";

/// The yeses for all calls in the dispute `?1` that were given in a call that is deleted. If it
/// was somebody else, nobody can say of these who gave them.
pub(crate) const LOST_CALL: &str = "SELECT r.seq FROM record r
    JOIN disputed d ON d.record = r.seq JOIN event e ON e.seq = r.seq
    WHERE d.dispute = ?1 AND r.session IS NULL AND r.origin IS NULL
        AND e.body ->> '$.record.answer' = 'given'";

/// The code over whom a record is about, and from when on it counts for all conversations.
fn subject(salt: &[u8], about: &About, since: Option<u64>) -> String {
    // The members have a fixed order, so it is always the same text. It ends with its last
    // brace, so what follows is no part of it.
    let text = serde_json::to_vec(about).unwrap_or_default();
    let since = since.map(|time| time.to_string()).unwrap_or_default();
    base64url(&mac(salt, &[&text, since.as_bytes()]))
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

/// The acts, all of them or those that `which` finds.
fn read_lines(db: &Connection, which: &str) -> Result<Vec<Line>, Error> {
    let sql = format!("SELECT number, act, hash, mac FROM stop {which} ORDER BY number");
    Ok(db.prepare(&sql)?.query_map([], line)?.collect::<Result<_, _>>()?)
}

fn line(row: &rusqlite::Row<'_>) -> rusqlite::Result<Line> {
    Ok(Line { number: row.get(0)?, act: row.get(1)?, hash: row.get(2)?, mac: row.get(3)? })
}

/// Calls `see` with each act that is not blank, in their order, until it returns false. There can
/// be very many, so no more than one is in memory.
fn see_acts(
    db: &Connection,
    keys: &StoreKeys,
    mut see: impl FnMut(u64, Act) -> bool,
) -> Result<(), Error> {
    let sql = "SELECT number, act, hash, mac FROM stop WHERE act IS NOT NULL ORDER BY number";
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let line = line(row)?;
        if let Some(act) = read_act(keys, &line)?
            && !see(line.number, act)
        {
            break;
        }
    }
    Ok(())
}

/// Leaves out what counts for nothing: a signed number whose token came in two calls,
/// and one of an emulation if the server runs without it.
fn keep_good(db: &Connection, proofs: &mut Vec<Proof>, is_test: bool) -> Result<(), Error> {
    let mut failure = None;
    proofs.retain(|proof| {
        let Proof::SignedNumber { token, test, .. } = proof else { return true };
        let sql = "SELECT replayed FROM token WHERE value = ?1";
        let replayed = db.query_row(sql, [token], |row| row.get::<_, bool>(0)).optional();
        match replayed {
            Ok(replayed) => !replayed.unwrap_or(false) && (is_test || !test),
            Err(error) => {
                failure = Some(error);
                false
            }
        }
    });
    failure.map_or(Ok(()), |error| Err(error.into()))
}

fn session(db: &Connection, id: &str, is_test: bool) -> Result<Session, Refusal> {
    let sql = "SELECT began, ended, deleted, aged, removed FROM session WHERE id = ?1";
    let found = db.query_row(sql, [id], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
    });
    let Some((began, ended, deleted, aged, removed)) = found.optional()? else {
        return Err(Refusal::new(404, "unknown-session", "there is no such session"));
    };
    let sql = "SELECT place, kind, joined, child, person, number, link, test,
            EXISTS (SELECT 1 FROM dispute x INDEXED BY dispute_open WHERE x.closed IS NULL
                AND ((x.session = party.session AND x.party = party.place)
                    OR (x.person = party.person
                        AND (x.session IS NULL OR x.session = party.session))))
        FROM party WHERE session = ?1 ORDER BY place";
    let mut statement = db.prepare_cached(sql)?;
    let mut rows = statement.query([id])?;
    let mut parties = Vec::new();
    while let Some(row) = rows.next()? {
        let link: String = row.get(6)?;
        let mut link: Vec<Proof> =
            serde_json::from_str(&link).map_err(|error| Error::new(json_error::problem(&error)))?;
        if row.get(7)? && !is_test {
            link.clear();
        }
        keep_good(db, &mut link, is_test)?;
        let (place, kind) = (row.get(0)?, from_word(&row.get::<_, String>(1)?)?);
        parties.push(Party {
            place,
            // Whoever comes after this one is not counted, so it stands for all of them.
            kind: if place < MAX_PARTIES { kind } else { KindWord::Unknown },
            joined: row.get(2)?,
            child: row.get(3)?,
            disputed: row.get(8)?,
            person: row.get(4)?,
            number: row.get(5)?,
            link,
        });
    }
    Ok(Session { id: id.to_owned(), began, ended, deleted, aged, removed, parties })
}

/// The records about a conversation and the persons in it, for these purposes or all. Each
/// signature is checked: one that was changed in the database is an error, and so no
/// answer is a yes. `in_doubt` it is a no instead.
fn records(
    db: &Connection,
    key: &PublicKey,
    session: &Session,
    purposes: Option<&[&str]>,
    is_test: bool,
    in_doubt: bool,
) -> Result<Vec<Filed>, Error> {
    let persons: Vec<_> = session.parties.iter().filter_map(|p| p.person.as_deref()).collect();
    let sql = format!(
        "SELECT r.seq, r.session, r.party, r.person, r.salt, e.signed, r.handle,
            EXISTS (
                SELECT 1 FROM disputed d JOIN dispute x ON x.id = d.dispute
                WHERE d.record = r.seq AND x.closed IS NULL
            ) OR EXISTS (SELECT 1 FROM dispute x INDEXED BY dispute_open
                WHERE x.closed IS NULL AND {IS_ABOUT}), r.since, r.purpose, e.time
        FROM record r JOIN event e USING (seq)
        WHERE NOT r.void AND (?2 IS NULL OR r.purpose IN (SELECT value FROM json_each(?2)))
            AND ((r.session = ?1 AND r.person IS NULL)
                OR r.person IN (SELECT value FROM json_each(?3)))
        ORDER BY r.seq"
    );
    let persons = json!(persons).to_string();
    let purposes = purposes.map(|purposes| json!(purposes).to_string());
    let mut statement = db.prepare_cached(&sql)?;
    let mut rows = statement.query(params![session.id, purposes, persons])?;
    let mut found: Vec<Filed> = Vec::new();
    while let Some(row) = rows.next()? {
        let handle: String = row.get(6)?;
        let about = about_of(row.get(1)?, row.get(2)?, row.get(3)?)?;
        let (salt, signed): (Vec<u8>, Option<String>) = (row.get(4)?, row.get(5)?);
        let since = row.get(8)?;
        let body = signed
            .and_then(|signed| key.open(RECORD, &signed))
            .and_then(|text| serde_json::from_str::<Body>(&text).ok())
            .filter(|body| body.handle == handle && body.subject == subject(&salt, &about, since));
        let mut body = match body {
            Some(body) => body,
            None if in_doubt => {
                let what = Refused { handle, purpose: row.get(9)?, recipient: None };
                Body::no(what, AnswerWord::Withdrawn, row.get(10)?, "unknown".to_owned())
            }
            None => {
                return Err(Error::new(format!("record {handle} was changed in the database")));
            }
        };
        // An emulation says nothing about anybody. Its no does no harm.
        if body.test && is_yes(body.answer) && !is_test {
            continue;
        }
        keep_good(db, &mut body.evidence, is_test)?;
        let replaces = body.replaces.as_ref();
        let replaces = replaces
            .and_then(|name| found.iter().find(|one| one.body.handle == *name))
            .map(|one| one.seq);
        let since = since.or(body.since);
        let (seq, disputed) = (row.get(0)?, row.get(7)?);
        let seq = body.stands_at.filter(|_| !is_yes(body.answer)).unwrap_or(seq);
        found.push(Filed { seq, about, body, since, replaces, disputed });
    }
    Ok(found)
}

impl Change<'_> {
    pub(crate) fn records(
        &self,
        session: &Session,
        purposes: Option<&[&str]>,
    ) -> Result<Vec<Filed>, Error> {
        records(&self.db, self.signer.public(), session, purposes, self.is_test, false)
    }

    /// Adds an entry to the journal. `text` has no name, number, person, call or
    /// session.
    pub(crate) fn event(&mut self, kind: &str, text: &Value) -> Result<u64, Refusal> {
        let mut body = text.clone();
        body["event"] = kind.into();
        if self.is_test {
            body["test"] = true.into();
        }
        body["time"] = self.now.into();
        self.open_event(&body, None)
    }

    /// Which rules are in force. What they let the operator keep without a yes is signed.
    fn rules_event(&mut self, rules: &RulesFile) -> Result<(), Refusal> {
        let (mut event, record) = rules.event();
        let Some(mut record) = record else {
            self.event("rules", &event)?;
            return Ok(());
        };
        record["time"] = self.now.into();
        let signed = self.signer.sign(RECORD, &record.to_string())?;
        event["event"] = "rules".into();
        event["time"] = self.now.into();
        event["record"] = record;
        if self.is_test {
            event["test"] = true.into();
        }
        self.open_event(&event, Some(&signed))?;
        Ok(())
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

    /// Who of the staff did what the last entry of the journal says, and about which
    /// conversation or person.
    pub(crate) fn staff_act(
        &mut self,
        act: &Value,
        session: Option<&str>,
        person: Option<&str>,
    ) -> Result<(), Refusal> {
        let sealed = seal(&self.keys.fields, "staff", act.to_string().as_bytes())?;
        let sql = "INSERT INTO staff_act (seq, act, session, person) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![self.head.seq, sealed, session, person])?;
        Ok(())
    }

    /// Files a record: signed, in the journal and in the working tables. Returns its
    /// handle.
    pub(crate) fn file(&mut self, filing: Filing<'_>) -> Result<(), Refusal> {
        let Filing { about, since, origin, mut body } = filing;
        let salt: [u8; 32] = random()?;
        body.subject = subject(&salt, &about, since);
        let whom = if about.person().is_some() { "person" } else { "participant" };
        whom.clone_into(&mut body.about);
        body.test = self.is_test;
        let evidence = crate::model::evidence(&body.evidence);
        body.level = evidence.iter().map(|one| one.level().number()).max().unwrap_or(0);
        let value = serde_json::to_value(&body).map_err(|e| Error::new(e.to_string()))?;
        let signed = self.signer.sign(RECORD, &value.to_string())?;
        let mut event = json!({"event": "record", "time": self.now, "record": value});
        if self.is_test {
            event["test"] = true.into();
        }
        let seq = self.open_event(&event, Some(&signed))?;
        let sql = "INSERT INTO record (seq, handle, purpose, session, party, person, salt, origin,
                since)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)";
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
                origin,
                since
            ],
        )?;
        if is_yes(body.answer) {
            let sql = "SELECT EXISTS (SELECT 1 FROM party
                WHERE session = ?1 AND place = ?2 AND person IS NOT NULL)";
            match (about.session(), about.party()) {
                (None, _) => self.last_yes.for_all = seq,
                (Some(session), Some(party))
                    if !self.db.query_row(sql, params![session, party], |row| row.get(0))? =>
                {
                    self.last_yes.nobodys = seq;
                }
                _ => {}
            }
        }
        // Whoever looks at an open dispute sees it too.
        let sql = format!(
            "INSERT INTO disputed (dispute, record) SELECT x.id, r.seq FROM record r, dispute x
                WHERE r.seq = ?1 AND x.closed IS NULL AND {IS_ABOUT}"
        );
        self.db.prepare_cached(&sql)?.execute([seq])?;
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

    fn add_stop(&mut self, line: &Line) -> Result<(), Refusal> {
        let sql = "INSERT INTO stop (number, act, hash, mac, copied) VALUES (?1, ?2, ?3, ?4, 1)";
        self.db.execute(sql, params![line.number, line.act, line.hash, line.mac])?;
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
    #[expect(clippy::too_many_lines, reason = "one arm for each act")]
    fn apply(&mut self, act: &Act) -> Result<(), Refusal> {
        match act {
            Act::No {
                handle,
                about,
                purpose,
                recipient,
                answer,
                prompt,
                by,
                time,
                answer_id,
                stands_at,
            } => {
                let (handle, purpose) = (handle.clone(), purpose.clone());
                let what = Refused { handle, purpose, recipient: recipient.clone() };
                let mut body = Body::no(what, *answer, *time, by.clone());
                (body.prompt, body.answer_id) = (prompt.clone(), answer_id.clone());
                // Done again after a restore, it is later than each yes of the copy. A number that
                // the copy has not reached would also be later than those that are still to come.
                body.stands_at = stands_at.filter(|number| *number <= self.head.seq);
                self.file_no(about.clone(), body)
            }
            Act::Objection { id, time, about } => self.object(id, *time, about),
            Act::Dispute { id, time, person, session, party, refused, lines } => {
                if self.exists("SELECT 1 FROM dispute WHERE id = ?1", id)? {
                    return Ok(());
                }
                if let (Some(person), Some(session)) = (person, session) {
                    for one in refused {
                        let (person, session) = (person.clone(), Some(session.clone()));
                        let about = About::Person { person, session };
                        let by = "contact".to_owned();
                        let mut body = Body::no(one.clone(), AnswerWord::Refused, *time, by);
                        body.answer_id = Some(id.clone());
                        self.file_no(about, body)?;
                    }
                }
                self.dispute(id, *time, person.as_deref(), session.as_deref(), *party, lines)
            }
            Act::DisputeClosed { id, time, outcome, calls, person } => {
                self.close_dispute(id, *time, *outcome, calls, person.as_deref())
            }
            Act::Delete { session, blanks, gone } => {
                self.blank_stops(blanks)?;
                let gone = *gone || !blanks.is_empty();
                if self.has_session(session)? { self.delete(session, gone) } else { Ok(()) }
            }
            Act::Hold { session, reason } => self.hold(session, Some(*reason)),
            Act::HoldEnded { session } => self.hold(session, None),
            Act::Aged { blanks } => self.blank_stops(blanks),
            Act::Erase { person, keep, blanks } => {
                self.blank_stops(blanks)?;
                match self.find_person(person)? {
                    Some(id) => self.erase(&id, *keep),
                    None => Ok(()),
                }
            }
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
            Act::Replayed { token } => self.replayed(token),
            Act::TakenFor { session, party, person } => {
                // After a restore the file of this person can be missing. What they said no to is
                // in later acts, and has to find the line.
                let sql = "UPDATE party SET person = ?3 WHERE session = ?1 AND place = ?2
                    AND person IS NULL";
                self.db.execute(sql, params![session, party, person])?;
                self.touch(Some(session), None)
            }
        }
    }

    /// The token of a signed number came in a second call, and counts in none.
    fn replayed(&mut self, token: &str) -> Result<(), Refusal> {
        let sql = "INSERT INTO token (value, session, time, replayed)
            VALUES (?1, '', ?2, 1) ON CONFLICT (value) DO UPDATE SET replayed = 1";
        self.db.execute(sql, params![token, self.now])?;
        self.event("replayed", &json!({}))?;
        let sql = "UPDATE session SET changed = ?1
            WHERE id IN (SELECT session FROM party WHERE token = ?2)";
        self.db.execute(sql, params![self.head.seq, token])?;
        Ok(())
    }

    /// Files a no, if it is not there and its conversation is.
    fn file_no(&mut self, about: About, body: Body) -> Result<(), Refusal> {
        let lost = match about.session() {
            Some(session) => !self.has_session(session)?,
            None => false,
        };
        if lost || self.exists("SELECT 1 FROM record WHERE handle = ?1", &body.handle)? {
            return Ok(());
        }
        // Without a session it reaches every conversation of the person.
        let since = about.session().is_none().then_some(0);
        self.file(Filing { about, since, origin: None, body })
    }

    /// Files an objection. It ends no yes, only what is kept without one.
    fn object(&mut self, id: &str, time: u64, about: &About) -> Result<(), Refusal> {
        if let Some(session) = about.session()
            && !self.has_session(session)?
        {
            return Ok(());
        }
        let sql = "INSERT OR IGNORE INTO objection (id, time, session, party, person)
            VALUES (?1, ?2, ?3, ?4, ?5)";
        let values = params![id, time, about.session(), about.party(), about.person()];
        self.db.execute(sql, values)?;
        self.event("objection", &json!({}))?;
        self.touch(about.session(), about.person())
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
        lines: &[(String, usize)],
    ) -> Result<(), Refusal> {
        let sql = "INSERT INTO dispute (id, time, person, session, party)
            VALUES (?1, ?2, ?3, ?4, ?5)";
        self.db.execute(sql, params![id, time, person, session, party])?;
        let sql = format!(
            "INSERT INTO disputed (dispute, record)
                SELECT x.id, r.seq FROM record r, dispute x WHERE x.id = ?1 AND {IS_ABOUT}"
        );
        self.db.execute(&sql, [id])?;
        for (session, party) in lines {
            let sql = "INSERT OR IGNORE INTO disputed (dispute, record)
                SELECT ?1, seq FROM record WHERE person IS NULL AND session = ?2 AND party = ?3";
            self.db.execute(sql, params![id, session, party])?;
            self.touch(Some(session), None)?;
        }
        let records = handles_of(&self.db, id)?;
        self.event("dispute", &json!({"dispute": id, "records": records}))?;
        self.touch(session, person)
    }

    /// Closes a dispute that is open. `code` is that of the person whom it was about. In an older
    /// copy the dispute can be missing, or its line, and what somebody else agreed to in this
    /// name must not count there either.
    fn close_dispute(
        &mut self,
        id: &str,
        time: u64,
        outcome: Found,
        calls: &[String],
        code: Option<&str>,
    ) -> Result<(), Refusal> {
        // Without a person whom it reached, it is about whomever its line is taken for.
        let sql = "SELECT person, session, coalesce(person, (SELECT p.person FROM party p
                WHERE p.session = x.session AND p.place = x.party))
            FROM dispute x WHERE id = ?1 AND closed IS NULL";
        let found = self.db.query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        let found: Option<(Option<String>, Option<String>, Option<String>)> = found.optional()?;
        let is_open = found.is_some();
        let (person, session, whom) = found.unwrap_or_default();
        let whom = match (whom, code) {
            (None, Some(code)) => self.find_person(code)?,
            (whom, _) => whom,
        };
        if !is_open && whom.is_none() {
            return Ok(());
        }
        self.db.execute("UPDATE dispute SET closed = ?2 WHERE id = ?1", params![id, time])?;
        if outcome == Found::OtherPerson {
            let sql = format!("UPDATE record SET void = 1 WHERE seq IN ({LOST_CALL})");
            self.db.execute(&sql, [id])?;
            // What its lines agreed to is nobody's from now on.
            self.last_yes.nobodys = self.head.seq;
        }
        for call in calls {
            // What somebody else agreed to in this name never counts again, and the call is no
            // longer one of this person.
            let sql = "UPDATE record SET void = 1 WHERE person = ?1
                AND (session = ?2 OR origin = ?2) AND handle IN
                (SELECT handle FROM record JOIN event USING (seq)
                    WHERE body ->> '$.record.answer' = 'given')";
            self.db.execute(sql, params![whom, call])?;
            let sql = "UPDATE party SET person = NULL, link = '[]'
                WHERE session = ?2 AND person = ?1";
            self.db.execute(sql, params![whom, call])?;
            self.touch(Some(call), None)?;
        }
        self.event("dispute-closed", &json!({"dispute": id, "outcome": outcome}))?;
        self.touch(session.as_deref(), person.as_deref())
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
        self.erase_calls(person)?;
        // What the lines of this person agreed to is nobody's from now on.
        self.last_yes.nobodys = self.head.seq;
        for sql in [
            "DELETE FROM basis WHERE record IN (SELECT seq FROM record WHERE person = ?1)",
            "DELETE FROM disputed WHERE record IN (SELECT seq FROM record WHERE person = ?1)",
            "DELETE FROM record WHERE person = ?1",
            "UPDATE dispute SET person = NULL WHERE person = ?1",
            "DELETE FROM asked WHERE person = ?1",
            "DELETE FROM objection WHERE person = ?1",
            "UPDATE staff_act SET person = NULL WHERE person = ?1",
            "UPDATE party SET person = NULL, number = NULL, link = '[]', signed = NULL, token = NULL
                WHERE person = ?1",
            "DELETE FROM contact WHERE person = ?1",
            "DELETE FROM person WHERE id = ?1",
        ] {
            self.db.execute(sql, [person])?;
        }
        self.event("erased", &json!({}))?;
        Ok(())
    }

    /// Removes the Call-IDs of the conversations of a person. For a day after the end there are
    /// codes over them, so that no recorder takes one of these calls for another one. The empty
    /// name of a recorder marks them.
    fn erase_calls(&self, person: &str) -> Result<(), Refusal> {
        let sql = "SELECT id, calls FROM session WHERE calls IS NOT NULL
            AND id IN (SELECT session FROM party WHERE person = ?1)";
        let calls: Vec<(String, Vec<u8>)> = {
            let mut statement = self.db.prepare(sql)?;
            let rows = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (id, sealed) in calls {
            // What cannot be read has no code, and goes all the same.
            let codes = CallIds::erased(self.keys, &sealed).ok();
            let mark = codes.is_some().then_some("");
            let sql = "UPDATE session SET calls = ?2, recorder = ?3 WHERE id = ?1";
            self.db.execute(sql, params![id, codes, mark])?;
        }
        self.end_day()
    }

    /// Removes what is needed for a day only: the codes over Call-IDs, and the messages that are
    /// about no call, or about one that was deleted.
    fn end_day(&self) -> Result<(), Refusal> {
        let sql = "DELETE FROM asked WHERE session IS NULL AND time < ?1";
        self.db.execute(sql, [self.now.saturating_sub(DAY_MS)])?;
        let sql = "UPDATE session SET calls = NULL, recorder = NULL
            WHERE recorder = '' AND coalesce(ended, began) < ?1";
        self.db.execute(sql, [self.now.saturating_sub(DAY_MS)])?;
        Ok(())
    }

    /// The id of the person with this [code](person_code), if anything here has it.
    fn find_person(&self, code: &str) -> Result<Option<String>, Refusal> {
        let sql = "SELECT id FROM person UNION SELECT person FROM contact
            UNION SELECT person FROM party UNION SELECT person FROM record";
        let mut statement = self.db.prepare(sql)?;
        let ids = statement.query_map([], |row| row.get::<_, Option<String>>(0))?;
        let ids = ids.collect::<Result<Vec<_>, _>>()?;
        Ok(ids.into_iter().flatten().find(|id| person_code(self.keys, id) == code))
    }

    /// Removes the text of the acts that named a person. Their place in the chain stays.
    fn blank_stops(&self, numbers: &[u64]) -> Result<(), Refusal> {
        if numbers.is_empty() {
            return Ok(());
        }
        let sql = "UPDATE stop SET act = NULL WHERE number IN (SELECT value FROM json_each(?1))";
        self.db.execute(sql, [json!(numbers).to_string()])?;
        self.db.execute("UPDATE head SET rewrite = 1", [])?;
        Ok(())
    }

    /// The key that seals the fields of a person.
    pub(crate) fn person_key(&self, person: &str) -> Result<SealKey, Refusal> {
        person_key(&self.db, self.keys, person)
    }

    pub(crate) fn session(&self, id: &str) -> Result<Session, Refusal> {
        session(&self.db, id, self.is_test)
    }

    /// Stores what speaks for a line being its person. It was read with
    /// [`session`](Self::session), so nothing of an emulation is in it without one.
    pub(crate) fn set_link(&self, id: &str, party: usize, link: &[Proof]) -> Result<(), Refusal> {
        let sql = "UPDATE party SET link = ?3, test = ?4 WHERE session = ?1 AND place = ?2";
        self.db.execute(sql, params![id, party, json!(link).to_string(), self.is_test])?;
        Ok(())
    }
}

/// How the act of an erasure names a person.
pub(crate) fn person_code(keys: &StoreKeys, person: &str) -> String {
    base64url(&keys.search("person", &[person]))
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
    fn a_recorder_that_asks_reads_no_call_that_is_over() {
        let place = std::env::temp_dir().join(format!("consent-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let store = Store::open(&data, &stops, false).expect("a store");
        let plan = format!("EXPLAIN QUERY PLAN {OPEN_SESSIONS}");
        let mut statement = store.db().prepare(&plan).expect("a plan");
        let found = statement.query_map([0], |row| row.get::<_, String>(3)).expect("a plan");
        let found: Vec<_> = found.collect::<Result<_, _>>().expect("a plan");
        assert_eq!(found, ["SEARCH session USING INDEX session_open (began>?)"]);
        drop(statement);
        let plan = format!("EXPLAIN QUERY PLAN {SESSIONS_BESIDE}");
        let mut statement = store.db().prepare(&plan).expect("a plan");
        let found = statement.query_map(params![0, 0, "", 0], |row| row.get::<_, String>(3));
        let found: Vec<_> = found.expect("a plan").collect::<Result<_, _>>().expect("a plan");
        assert_eq!(found, ["SEARCH session USING INDEX session_began (began>? AND began<?)"]);
        drop(statement);
        // Nor does the end of what is too old read all entries about decisions.
        let plan = format!("EXPLAIN QUERY PLAN SELECT {} FROM dispute x", keep::OPENED);
        let mut statement = store.db().prepare(&plan).expect("a plan");
        let found = statement.query_map([], |row| row.get::<_, String>(3)).expect("a plan");
        let found: Vec<_> = found.collect::<Result<_, _>>().expect("a plan");
        let is_direct = |step: &String| step == "SEARCH o USING INDEX event_about (<expr>=?)";
        assert!(found.iter().any(is_direct), "{found:?}");
        drop(statement);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    #[test]
    fn a_stop_is_in_the_stop_log_or_the_answer_says_that_it_is_not() {
        let place = std::env::temp_dir().join(format!("consent-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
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
        let store = Store::open(&data, &stops, false).expect("a store");
        assert_eq!((lines(), &store.closed), (2, &None));
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// An act of 0.3.0 or 0.3.1 has the numbers of others if the data was removed with it.
    #[test]
    fn a_deletion_that_was_done_is_done_in_a_copy_in_which_the_call_runs() {
        let place = std::env::temp_dir().join(format!("consent-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        for (id, act, is_gone) in [
            ("a", json!({"act": "delete", "session": "a", "blanks": []}), false),
            ("b", json!({"act": "delete", "session": "b", "blanks": [1]}), true),
            ("c", json!({"act": "delete", "session": "c", "blanks": [], "gone": true}), true),
        ] {
            let sql = "INSERT INTO session (id, began, changed) VALUES (?1, 1000, 0)";
            store.db.execute(sql, [id]).expect("a call");
            let act: Act = serde_json::from_value(act).expect("an act");
            store.stop(1000, &[act], |_| Ok(())).expect("done");
            let session = store.session(id).expect("the call");
            assert_eq!((session.deleted, session.removed), (true, is_gone), "{id}");
        }
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// The tables that 0.1 and 0.2 made.
    #[test]
    fn an_older_database_gets_the_new_format() {
        let mut db = Connection::open_in_memory().expect("a database");
        db.execute_batch(TABLES).expect("the tables of 0.1");
        assert!(upgrade(&mut db).is_err(), "it is not marked as one of this program");
        db.pragma_update(None, "application_id", APPLICATION_ID).expect("marked");
        db.pragma_update(None, "user_version", 1).expect("marked");
        let sql = "INSERT INTO party (session, place, kind, joined) VALUES ('s', 0, 'human', 1)";
        db.execute(sql, []).expect("a party");
        for _ in 0..2 {
            upgrade(&mut db).expect("the new format");
            let sql = "SELECT count(*) FROM party WHERE signed IS NULL AND token IS NULL";
            let count: u64 = db.query_row(sql, [], |row| row.get(0)).expect("the party");
            assert_eq!(count, 1);
        }
        db.pragma_update(None, "user_version", FORMAT + 1).expect("marked");
        assert!(upgrade(&mut db).is_err(), "it comes from a later version");
    }

    /// 0.2 signed from when on a record counts, and the exact age of a contact.
    #[test]
    fn a_record_of_0_2_counts_as_before_and_a_changed_start_does_not() {
        let place = std::env::temp_dir().join(format!("consent-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let about = About::Person { person: "per_john".to_owned(), session: None };
        let salt: [u8; 32] = random().expect("random numbers");
        let day = crate::model::DAY_MS / 1000;
        let value = json!({
            "handle": "rec_old", "time": 1000, "about": "person",
            "subject": subject(&salt, &about, None), "since": 900, "purpose": "train",
            "answer": "given", "by": "text-message", "level": 2,
            "evidence": [{
                "kind": "confirmation", "channel": "text-message", "unchanged_s": 8 * day,
                "confirmed_ago_s": 8 * day, "same_number": false,
            }],
        });
        let signed = store.signer.sign(RECORD, &value.to_string()).expect("signed");
        let filed = store.change(1000, |change| {
            let seq = change.open_event(&json!({"event": "record"}), Some(&signed))?;
            let sql = "INSERT INTO record (seq, handle, purpose, person, salt)
                VALUES (?1, 'rec_old', 'train', 'per_john', ?2)";
            change.db.execute(sql, params![seq, salt])?;
            let sql = "INSERT INTO session (id, began, changed) VALUES ('s', 1, 0)";
            change.db.execute(sql, [])?;
            let sql = "INSERT INTO party (session, place, kind, person, joined)
                VALUES ('s', 0, 'human', 'per_john', 1)";
            change.db.execute(sql, [])?;
            Ok(())
        });
        filed.expect("filed");
        let session = store.session("s").expect("the session");
        let found = store.records(&session, None).expect("the records");
        assert_eq!((found.len(), found[0].since), (1, Some(900)));
        let levels = crate::model::evidence(&found[0].body.evidence);
        assert_eq!(levels.iter().map(|one| one.level().number()).max(), Some(2));
        store.db.execute("UPDATE record SET since = 1", []).expect("changed");
        assert!(store.records(&session, None).is_err());
        std::fs::remove_dir_all(&place).expect("removed");
    }

    #[test]
    fn an_erased_person_is_in_no_act_any_more() {
        let place = std::env::temp_dir().join(format!("consent-erase-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let person = |id: &str| (id.to_owned(), store_person(id));
        let ((john, johns), (jane, janes)) = (person("per_john"), person("per_jane"));
        store.stop(1000, &johns, |_| Ok(())).expect("done");
        store.stop(1000, &janes, |_| Ok(())).expect("done");
        // As a release leaves it.
        std::fs::copy(stops.join("stops.log"), stops.join("stops.log-before-7")).expect("copied");
        std::fs::create_dir(place.join("backup")).expect("a directory");
        store.truncate().expect("written");
        let copy = |from: &Path, to: &Path| {
            for name in [DATABASE, STORE_KEY, SIGNING_KEY] {
                std::fs::copy(from.join(name), to.join(name)).expect("copied");
            }
        };
        copy(&data, &place.join("backup"));

        let blanks = store.acts_naming(&john).expect("the acts");
        assert_eq!(blanks.len(), johns.len());
        let act = Act::Erase { person: person_code(&store.keys, &john), keep: false, blanks };
        store.stop(2000, &[act], |_| Ok(())).expect("done");
        assert!(store.rewrite_stops());
        drop(store);
        let check = |stage: &str| {
            let keys = store_keys(&data).expect("the keys");
            let db = Connection::open(data.join(DATABASE)).expect("the database");
            let ours = read_lines(&db, "").expect("the acts");
            let (log, found) = StopLog::open(&stops, &keys.stops).expect("the stop log");
            drop(log);
            let theirs = found.expect("the chain holds").lines;
            assert_eq!(ours, theirs, "{stage}");
            assert_eq!(theirs.len(), johns.len() + janes.len() + 1);
            let mut texts = String::new();
            for line in &theirs {
                let Some(act) = &line.act else { continue };
                let text = unseal(&keys.fields, "stop", act).expect("an act");
                texts += &String::from_utf8(text).expect("a text");
            }
            assert!(!texts.contains(&john) && !texts.contains("search-per_john"), "{texts}");
            assert!(texts.contains(&jane) && texts.contains("search-per_jane"), "{texts}");
            assert!(!stops.join("stops.log-before-7").exists());
        };
        check("after the erasure");
        // An older copy of the database has the acts, and the next start removes them.
        std::fs::remove_file(data.join(DATABASE)).expect("removed");
        copy(&place.join("backup"), &data);
        let store = Store::open(&data, &stops, false).expect("a store");
        assert_eq!(store.closed, None);
        drop(store);
        check("after a restore");
        // Somebody without a key blanks an act of Jane: the chain holds, and no erasure
        // says so.
        let path = stops.join("stops.log");
        let text = std::fs::read_to_string(&path).expect("the stop log");
        let line = text.lines().nth(johns.len() + 1).expect("an act of Jane");
        let mut parts: Vec<_> = line.split(' ').collect();
        assert!(parts[1].len() > 1, "it is not blank yet");
        parts[1] = "-";
        std::fs::write(&path, text.replace(line, &parts.join(" "))).expect("written");
        let store = Store::open(&data, &stops, false).expect("a store");
        assert!(store.closed.as_ref().is_some_and(|why| why.contains("no erasure")));
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// One act of each kind that names a person.
    fn store_person(id: &str) -> Vec<Act> {
        let id = id.to_owned();
        vec![
            Act::ContactAdded {
                id: format!("ctc-{id}"),
                person: id.clone(),
                kind: crate::model::ContactKind::PersonalMobile,
                search: format!("search-{id}"),
                time: 1000,
            },
            Act::No {
                handle: format!("rec-{}", id.len() + usize::from(id.ends_with('n'))),
                time: 1000,
                about: About::Person { person: id.clone(), session: None },
                purpose: "share".to_owned(),
                recipient: None,
                answer: AnswerWord::Withdrawn,
                prompt: None,
                by: "line".to_owned(),
                answer_id: None,
                stands_at: None,
            },
            Act::Objection {
                id: format!("obj-{id}"),
                time: 1000,
                about: About::Person { person: id.clone(), session: None },
            },
            Act::Dispute {
                id: format!("dis-{}", id.len() + usize::from(id.ends_with('n'))),
                time: 1000,
                person: Some(id.clone()),
                session: None,
                party: 0,
                refused: Vec::new(),
                lines: Vec::new(),
            },
            Act::TakenFor { session: "ses".to_owned(), party: 0, person: id.clone() },
            Act::NoStaff { person: id },
        ]
    }

    #[test]
    fn two_quiet_intervals_have_different_checkpoints() {
        let place = std::env::temp_dir().join(format!("consent-quiet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa87).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let chains: Vec<_> = (2..5)
            .map(|time| {
                store.checkpoint(time * 1000).expect("a checkpoint");
                store.head.chain
            })
            .collect();
        assert!(chains[0] != chains[1] && chains[1] != chains[2]);
        let found = verify_journal(&store.db, store.signer.public(), &store.head);
        assert_eq!(found.expect("a good journal").entries, 3);
        drop(store);
        let store = Store::open(&data, &stops, false).expect("a store");
        assert_eq!(store.closed, None);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// The deletions that 0.2 only marked are all done by a later version, a part at a time.
    #[test]
    fn many_deletions_are_done_in_parts_and_a_bad_one_stops_no_other() {
        let place = std::env::temp_dir().join(format!("consent-many-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let sql = "WITH RECURSIVE n (i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1005)
            INSERT INTO session (id, began, ended, deleted, changed, hold)
            SELECT printf('s%04d', i), 1, 1, i != 1005, 0, CASE i WHEN 1 THEN 'billing' END FROM n;
            CREATE TRIGGER bad BEFORE UPDATE OF removed ON session WHEN NEW.id = 's0002'
            BEGIN SELECT RAISE(ABORT, 'a test'); END;";
        store.db.execute_batch(sql).expect("the calls");
        let no = |session: &str| Act::No {
            handle: format!("rec-{session}"),
            time: 1000,
            about: About::Participant { session: session.to_owned(), party: 0 },
            purpose: "record".to_owned(),
            recipient: None,
            answer: AnswerWord::Refused,
            prompt: None,
            by: "line".to_owned(),
            answer_id: None,
            stands_at: None,
        };
        let acts = [no("s0003"), no("s1005"), no("s0003")];
        store.stop(1000, &acts, |_| Ok(())).expect("done");
        let left = |store: &Store| -> Vec<String> {
            let sql = "SELECT id FROM session WHERE deleted AND NOT removed ORDER BY id";
            let mut statement = store.db.prepare(sql).expect("the calls");
            let ids = statement.query_map([], |row| row.get(0)).expect("the calls");
            ids.collect::<Result<_, _>>().expect("the calls")
        };
        assert!(store.sweep(1000, Keep::default()).is_err(), "one could not be done");
        assert_eq!(left(&store), ["s0001", "s0002", "s1002", "s1003", "s1004"]);
        assert!(store.sweep(1000, Keep::default()).is_err());
        assert_eq!(left(&store), ["s0001", "s0002"]);
        store.db.execute_batch("DROP TRIGGER bad").expect("it is good now");
        store.sweep(1000, Keep::default()).expect("done");
        assert_eq!(left(&store), ["s0001"], "it is on hold");
        // Each took its own acts out of the stop log, and no other one.
        let sql = "SELECT number FROM stop WHERE act IS NULL ORDER BY number";
        let mut statement = store.db.prepare(sql).expect("the acts");
        let blank = statement.query_map([], |row| row.get(0)).expect("the acts");
        let blank: Vec<u64> = blank.collect::<Result<_, _>>().expect("the acts");
        assert_eq!(blank, [1, 3]);
        drop(statement);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }
}
