// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The database, the journal in it, and what a start compares.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension as _, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use self::merge::ToFile;
use crate::crypto::{
    Hash, PublicKey, SealKey, Signer, SigningAlgorithm, StoreKeys, base64url, from_base64url, hash,
    mac, random, random_name, seal, unseal,
};
use crate::error::Refusal;
use crate::metrics::Waiting;
use crate::model::{
    About, Act, AnswerWord, Body, DAY_MS, DetailWord, Found, Heard, Hearings, HoldWord, KindWord,
    LessWord, Mark, Proof, Refused, TheirCall, from_word, word,
};
use crate::place::Place;
use crate::rules_file::{Keep, RulesFile};
use crate::stop_log::{self, Again, Damaged, Line, StopLog};
use crate::{Error, files, json_error};

const DATABASE: &str = "consent.sqlite";
const STORE_KEY: &str = "store-key";
const SIGNING_KEY: &str = "signing-key.pem";
const PUBLIC_KEY_FILE: &str = "signing-public-key.pem";

mod keep;
mod less;
mod merge;
mod names;

use keep::WAITS;
pub(crate) use keep::{HOLD, REMEMBERED_MS, TWO_STORIES, receipt_code, unconfirmed};
pub(crate) use less::CUT_DOWN;
pub(crate) use merge::Stories;
pub(crate) use names::{NAME_REMOVED, Taken, lines_of, lines_to_keep, noes_of_line};

/// Marks a file as one of this program: "cons".
const APPLICATION_ID: i32 = 0x636f_6e73;
/// How many statements stay compiled. It is more than there are calls of `prepare_cached`, so
/// none takes the place of another one.
const COMPILED: usize = 64;
/// The format of the tables. A program refuses every other one.
pub(crate) const FORMAT: i32 = 5;

/// How long after the last entry the clock can say so without somebody who confirms it. A server
/// that runs has a checkpoint each day at least.
const MAX_SILENCE_MS: u64 = 7 * DAY_MS;

/// The kinds of things that are signed.
/// Each dispute that is open and each conversation on hold. If nobody knows since when one is on
/// hold, it is since it began.
pub(crate) const HOLDS: &str = "(SELECT 1 AS is_dispute, id AS name, time AS since, session
        FROM dispute WHERE closed IS NULL
    UNION ALL SELECT 0, hold, coalesce(held_since, began), id FROM session
        WHERE hold IS NOT NULL
    UNION ALL SELECT 0, 'two-stories', stories, id FROM session WHERE stories IS NOT NULL
    UNION ALL SELECT 0, 'can-be-lost', can_be_lost, session FROM recording
        WHERE can_be_lost IS NOT NULL
    -- Of a call that is not here. The stop log has why.
    UNION ALL SELECT 0, iif(held & 2, 'two-stories', ''), day, session FROM recording
        WHERE held & 3)";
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

/// What format 4 has more than format 3, which 0.3 made.
const FORMAT_4: &str = "
    -- For a yes of a person to one conversation: the line on which it was asked. The code of its
    -- subject covers it. NULL for one of 0.3.
    ALTER TABLE record ADD COLUMN line INTEGER;
    -- The last number of the journal when this no was said again, which made no new record. And
    -- whether the stop log has that.
    ALTER TABLE record ADD COLUMN said INTEGER;
    ALTER TABLE record ADD COLUMN said_copied INTEGER NOT NULL DEFAULT 1;
    CREATE INDEX record_said ON record (seq) WHERE said IS NOT NULL;
    CREATE INDEX record_uncopied ON record (seq) WHERE NOT said_copied;
    -- Noes that were said again and that this database does not have, as after a restore of an older
    -- copy. A newer copy can have them, so the stop log keeps them. The name says nothing.
    CREATE TABLE said_elsewhere (
        handle TEXT PRIMARY KEY, place TEXT NOT NULL, heard TEXT NOT NULL
    ) STRICT;
    -- A yes that a restore brought back, and that was cut down since: it counts for no call that
    -- began at this time or later.
    ALTER TABLE record ADD COLUMN ends_for INTEGER;
    -- When a yes was said, or a no each time. NULL for one from before the update.
    ALTER TABLE record ADD COLUMN heard TEXT;
    -- What was heard by such a clock was said before the time of one that is right.
    CREATE TABLE clock (id TEXT PRIMARY KEY, before INTEGER NOT NULL) STRICT;
    -- It is from before the update. What it had taken the place of then does not count again.
    ALTER TABLE record ADD COLUMN old INTEGER NOT NULL DEFAULT 0;
    UPDATE record SET old = 1;
    -- It is from a backup, and what was taken back after that is lost. So it allows nothing.
    ALTER TABLE session ADD COLUMN unsure INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE person ADD COLUMN unsure INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE contact ADD COLUMN unsure INTEGER NOT NULL DEFAULT 0;
    -- The stop log has the act of its format.
    ALTER TABLE head ADD COLUMN format INTEGER NOT NULL DEFAULT 0;
    -- A code of the name that the switchboard has for this line.
    ALTER TABLE party ADD COLUMN leg TEXT;
    -- Staff found that the person whom it was taken for was not on it.
    ALTER TABLE party ADD COLUMN lost INTEGER NOT NULL DEFAULT 0;
    -- When the server started with a database that can lack what came last. NULL until that start has
    -- looked at its clock.
    ALTER TABLE epoch ADD COLUMN restored INTEGER DEFAULT 0;
    -- That of 0.3 began with the time of the last entry of the copy. The one after it tells more. If
    -- there is none, it was today.
    UPDATE epoch SET restored = (
        SELECT e.time FROM event e WHERE e.seq > epoch.since
            AND e.time > (SELECT time FROM event WHERE seq = epoch.since)
        ORDER BY e.seq LIMIT 1
    ) WHERE since > 0 AND coalesce((
        SELECT body ->> '$.why' FROM event WHERE seq = epoch.since
    ), 'restore') = 'restore';
    -- After a restore, 0.3 counted what it did again in the epoch before. The journal that was lost
    -- has the same numbers in it, so no other copy knows a place in one that is over.
    UPDATE epoch SET id = id || '-' || lower(hex(randomblob(8)))
        WHERE since < (SELECT max(since) FROM epoch);
    -- When somebody left: when that was filed, and what the report says if that is earlier.
    ALTER TABLE party ADD COLUMN left_at INTEGER;
    ALTER TABLE party ADD COLUMN left_said INTEGER;
    -- Since when it is on hold. NULL if nobody knows it, as after a restore of 0.3.
    ALTER TABLE session ADD COLUMN held_since INTEGER;
    UPDATE session SET held_since = (
        SELECT max(e.time) FROM staff_act a JOIN event e USING (seq)
        WHERE a.session = session.id AND e.body ->> '$.event' = 'hold'
    ) WHERE hold IS NOT NULL;
    -- Nobody can tell who said what in it, so each answer is no. And since when this holds it.
    ALTER TABLE session ADD COLUMN doubt INTEGER NOT NULL DEFAULT 0;
    ALTER TABLE session ADD COLUMN stories INTEGER;
    CREATE INDEX session_stories ON session (id) WHERE stories IS NOT NULL;
    -- What waits for whoever is put on file with this code.
    CREATE TABLE mark (
        person TEXT PRIMARY KEY, words TEXT NOT NULL,
        -- Whoever was on file at the release has heard it.
        said INTEGER NOT NULL
    ) STRICT;
    -- 0.3.1 and 0.3.2 made these at each start.
    CREATE INDEX IF NOT EXISTS session_open ON session (began) WHERE ended IS NULL;
    CREATE INDEX IF NOT EXISTS session_began ON session (began);
    CREATE INDEX IF NOT EXISTS stop_uncopied ON stop (number) WHERE NOT copied;
";

/// What format 5 has more than format 4, which 0.4 made. A copy that comes back later gets it too, so
/// each step has to be right beside a stop log of this format. What the acts say of a STOP is
/// filed by [`stop_numbers`].
const FORMAT_5: &str = "
    -- It began before the update, so the rule of then says who could agree on its lines.
    ALTER TABLE session ADD COLUMN old INTEGER NOT NULL DEFAULT 0;
    UPDATE session SET old = 1;
    -- The last entry before the update. That rule is for a yes up to there.
    ALTER TABLE head ADD COLUMN old_until INTEGER NOT NULL DEFAULT 0;
    UPDATE head SET old_until = seq;
    -- The line through which it came, also if it is about all that a person said. NULL if nobody
    -- knows it.
    ALTER TABLE dispute ADD COLUMN through TEXT;
    ALTER TABLE dispute ADD COLUMN through_party INTEGER;
    -- What a recorder has to hear: each call in the order of its last change.
    CREATE INDEX session_changed ON session (recorder, changed, id);
    -- Its Call-IDs are codes only, because somebody in it was erased. Before the update an empty name
    -- of the recorder said so, and the name is lost.
    ALTER TABLE session ADD COLUMN codes_only INTEGER NOT NULL DEFAULT 0;
    UPDATE session SET codes_only = 1, recorder = NULL WHERE recorder = '';
    -- Whoever was on it is erased, and an objection of theirs can be lost since a release.
    ALTER TABLE party ADD COLUMN unsure INTEGER NOT NULL DEFAULT 0;
    -- What the recorder of a call has to hear, or staff if nobody knows who recorded it: that the
    -- recording has to go (deleted), or that somebody in it was erased and on which lines. It stays when
    -- the call is gone, and can be about one that this copy never had. The number is that of its
    -- last change, as in session. The bits of held: 1 a hold, 2 two stories, 4 a dispute. can_be_lost is since when
    -- a hold of it can be lost.
    CREATE TABLE recording (
        session TEXT PRIMARY KEY, recorder TEXT, number INTEGER NOT NULL, day INTEGER NOT NULL,
        deleted INTEGER NOT NULL DEFAULT 0, confirmed INTEGER,
        erased INTEGER NOT NULL DEFAULT 0, erased_confirmed INTEGER,
        lines TEXT NOT NULL DEFAULT '[]', held INTEGER NOT NULL DEFAULT 0, can_be_lost INTEGER
    ) STRICT, WITHOUT ROWID;
    CREATE INDEX recording_recorder ON recording (recorder, number, session);
    INSERT INTO recording (session, recorder, number, day, deleted)
        SELECT id, recorder, changed, coalesce(ended, began) / 86400000 * 86400000, 1
        FROM session WHERE deleted;
    -- A report that is sent twice: a code over its key, and one over what it says. And whether a
    -- request has named the call since.
    ALTER TABLE session ADD COLUMN key TEXT;
    ALTER TABLE session ADD COLUMN report TEXT;
    ALTER TABLE session ADD COLUMN is_named INTEGER NOT NULL DEFAULT 0;
    -- When a yes for less in it ends that only the stop log has, so that its age is that of the
    -- database which had the yes.
    ALTER TABLE session ADD COLUMN ends INTEGER NOT NULL DEFAULT 0;
    -- A no in the place of such a yes does not say when that ends. So it keeps the call from its own time on.
    UPDATE session SET ends = no.time FROM (
        SELECT r.session, max(max(e.time, coalesce(e.body ->> '$.record.time', 0))) AS time
        FROM record r JOIN event e USING (seq)
        WHERE e.body ->> '$.record.by' = 'cut-down' AND r.session IS NOT NULL GROUP BY r.session
    ) no WHERE no.session = session.id;
    UPDATE session SET is_named = 1;
    CREATE UNIQUE INDEX session_key ON session (key) WHERE key IS NOT NULL;
    -- A yes of which nobody can say who gave it is no yes, and still says for how much. Before this
    -- step it was marked as one of somebody else.
    UPDATE record SET void = 0, ends_for = 0
        WHERE void AND session IS NULL AND origin IS NULL;
";

/// The steps from the tables of 0.1 to those of this version. The first one leads to format 2.
const STEPS: [&str; 4] = [FORMAT_2, FORMAT_3, FORMAT_4, FORMAT_5];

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
    /// The place of the last entry.
    fn place(&self) -> Place {
        Place::new(self.epoch.clone(), self.seq)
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
    /// The name of the clock by which it hears what is said now.
    clock: String,
    stop_log: StopLog,
    /// Why every answer is no, until a member of staff releases the server.
    pub(crate) closed: Option<String>,
    /// The numbers of the acts that can be read neither here nor in the stop log.
    unread: RefCell<BTreeSet<u64>>,
    /// What waits for whoever has a number next, if somebody has looked.
    kept_numbers: RefCell<Option<Vec<(u64, String, bool)>>>,
    /// A write failed, and nobody knows what is on the disk.
    failed: bool,
    /// It runs with an emulation of signed numbers.
    is_test: bool,
    /// The rules have an end for what is stored, so a wrong clock could remove it.
    has_end: bool,
    /// The stop log can lack acts that the database has.
    is_behind: bool,
    /// The number of the last yes, whoever gave it. Nobody has to search for it: at a start it is
    /// that of the next entry.
    pub(crate) last_yes: u64,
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
    db.set_prepared_statement_cache_capacity(COMPILED);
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
    for step in STEPS {
        transaction.execute_batch(step)?;
    }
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
    StopLog::create(stop_log, &Place::new(epoch, 0))
}

/// How many people agreed to a transcript in all their calls and not to the recording in all of them.
fn transcripts_alone(db: &Connection) -> Result<u64, Error> {
    let sql = "SELECT count(DISTINCT t.person) FROM record t JOIN event e USING (seq)
        WHERE t.session IS NULL AND t.purpose = 'transcribe' AND NOT t.void
            AND e.body ->> '$.record.answer' = 'given'
            AND NOT EXISTS (SELECT 1 FROM record n WHERE n.person = t.person AND n.seq > t.seq
                AND n.session IS NULL AND n.purpose IN ('transcribe', 'record')
                AND (SELECT body ->> '$.record.answer' FROM event WHERE seq = n.seq) != 'given')
            AND NOT EXISTS (SELECT 1 FROM record r JOIN event o USING (seq)
                WHERE r.person = t.person AND r.session IS NULL AND r.purpose = 'record'
                    AND NOT r.void AND o.body ->> '$.record.answer' = 'given')";
    Ok(db.query_row(sql, [], |row| row.get(0))?)
}

/// In a call that begins after the update that is not enough.
fn tell_of_transcripts(db: &Connection) -> Result<(), Error> {
    let count = transcripts_alone(db)?;
    if count > 0 {
        eprintln!(
            "consent-server: from this version on a transcript needs a yes to the recording too. \
             {count} people agreed to a transcript of all their calls and not to the recording. \
             That goes on for the calls of before the update, and for a new one ask them for both"
        );
    }
    Ok(())
}

/// An earlier version did not keep who recorded a call that it deleted.
fn tell_of_files(db: &Connection) -> Result<(), Error> {
    let sql = format!(
        "SELECT count(*) FROM recording WHERE recorder IS NULL AND {}",
        keep::unconfirmed()
    );
    let count: u64 = db.query_row(&sql, [], |row| row.get(0))?;
    if count > 0 {
        eprintln!(
            "consent-server: calls deleted before the update: {count}. Nothing says who recorded \
             them, so no recorder hears of them. Look for their files, and confirm each call: GET \
             /v1/holds has them in unconfirmed"
        );
    }
    Ok(())
}

/// A STOP holds for its number, whoever has it. 0.4 filed it for the contact alone, and removed one
/// that had ended by its age, so what the acts have of such a contact is filed again. An act that is
/// blank or cannot be read says nothing here, and the start judges it later.
fn stop_numbers(db: &Connection, keys: &StoreKeys) -> Result<(), Error> {
    let mut statement = db.prepare("SELECT act FROM stop WHERE act IS NOT NULL ORDER BY number")?;
    let mut rows = statement.query([])?;
    let mut contacts = HashMap::new();
    while let Some(row) = rows.next()? {
        let act = unseal(&keys.fields, "stop", &row.get::<_, Vec<u8>>(0)?);
        let act: Option<Act> = act.ok().and_then(|text| serde_json::from_slice(&text).ok());
        match act {
            Some(Act::ContactAdded { id, person, kind, search, time }) => {
                contacts.insert(id, (person, word(&kind), search, time));
            }
            Some(Act::ContactStopped { id, .. }) => {
                if let Some((person, kind, search, time)) = contacts.get(&id) {
                    let sql = "INSERT OR IGNORE INTO contact
                        (id, person, kind, search, since, confirmed, stopped, ended)
                        VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?5)";
                    db.execute(sql, params![id, person, kind, search, time])?;
                }
            }
            _ => {}
        }
    }
    let open = "SELECT count(*) FROM contact WHERE ended IS NULL AND stopped";
    let before: u64 = db.query_row(open, [], |row| row.get(0))?;
    let sql = "UPDATE contact SET stopped = 1
        WHERE search IN (SELECT search FROM contact WHERE stopped)";
    db.execute(sql, [])?;
    let now: u64 = db.query_row(open, [], |row| row.get(0))?;
    if now > before {
        eprintln!(
            "consent-server: STOP holds for a number now, whoever has it: {} more contacts get no \
             messages until START comes from their number",
            now - before
        );
    }
    Ok(())
}

/// Brings the database of an earlier version to the format of this one, or leaves it as it is.
fn upgrade(db: &mut Connection, keys: &StoreKeys) -> Result<(), Error> {
    let number = |name| db.pragma_query_value(None, name, |row| row.get::<_, i32>(0));
    let (application, format) = (number("application_id")?, number("user_version")?);
    let steps = usize::try_from(format - 1).ok().and_then(|done| STEPS.get(done..));
    let Some(steps) = steps.filter(|_| application == APPLICATION_ID) else {
        return Err(Error::new("the database is not one of this version of consent-server"));
    };
    if steps.is_empty() {
        return Ok(());
    }
    let transaction = db.transaction()?;
    for step in steps {
        transaction.execute_batch(step)?;
    }
    if steps.contains(&FORMAT_5) {
        stop_numbers(&transaction, keys)?;
        tell_of_transcripts(&transaction)?;
        tell_of_files(&transaction)?;
    }
    transaction.pragma_update(None, "user_version", FORMAT)?;
    crash_point("in-upgrade");
    transaction.commit()?;
    eprintln!("consent-server: the database was one of 0.{format} and has the new format now");
    Ok(())
}

/// What is needed to file a record.
pub(crate) struct Filing<'a> {
    pub(crate) about: About,
    pub(crate) since: Option<u64>,
    pub(crate) origin: Option<&'a str>,
    /// The line on which a person was asked for this conversation.
    pub(crate) line: Option<usize>,
    pub(crate) body: Body,
}

/// A record with what the working tables know of it.
#[derive(Debug, Clone)]
pub(crate) struct Filed {
    /// By this it is known whether a no or a yes was later. That of a no is the last one of the
    /// journal when it was last said, which can be that of a yes from just before it.
    pub(crate) seq: u64,
    pub(crate) about: About,
    pub(crate) body: Body,
    /// From when on it counts for all conversations of a person.
    pub(crate) since: Option<u64>,
    /// The line on which a person was asked for this conversation, if it says so.
    pub(crate) line: Option<usize>,
    pub(crate) replaces: Option<u64>,
    /// The last yes that this one limits, if that is not each one from before it.
    pub(crate) limits_until: Option<u64>,
    /// It is a yes that a restore ended, or that somebody else gave on this line. It is none any more,
    /// and what it was less for still counts.
    pub(crate) has_ended: bool,
    pub(crate) disputed: bool,
    /// When it was said. It is empty for a yes from before the update.
    pub(crate) heard: Heard,
    /// The same for each clock by which it was heard.
    pub(crate) hearings: Hearings,
    /// The call in which a yes was given, if that is not deleted.
    pub(crate) origin: Option<String>,
    /// It is from before 0.4, and does not say all that a later one says.
    pub(crate) old: bool,
}

impl Filed {
    /// Whether this no can reach what the other one is about: the same line, or the same person.
    fn is_near(&self, other: &Self, session: &Session) -> bool {
        self.is_near_line(other.about.party().or(other.line), other.about.person(), session)
    }

    /// The same for a line or a person.
    pub(crate) fn is_near_line(
        &self,
        line: Option<usize>,
        person: Option<&str>,
        session: &Session,
    ) -> bool {
        let of = |place: Option<usize>| {
            place.and_then(|place| session.parties.get(place)?.person.as_deref())
        };
        let own = self.about.party();
        let (ours, theirs) = (self.about.person().or(of(own)), person.or(of(line)));
        (own.is_some() && own == line) || (ours.is_some() && ours == theirs)
    }

    /// From when on it counts for what was recorded: a yes when it was both said and filed, a no as
    /// soon as one of the two is so. The time of a no is that already, if the clock was right.
    pub(crate) fn counts_from(&self) -> u64 {
        let (time, heard) = (self.body.time, &self.heard);
        if is_yes(self.body.answer) {
            return heard.here.as_ref().map_or(time, |(at, _)| time.max(*at));
        }
        heard.earliest().map_or(time, |at| time.min(at))
    }

    /// From when on it can take something away: also a yes, of the one whose place it takes.
    pub(crate) fn takes_from(&self) -> u64 {
        let heard = self.heard.here.as_ref().filter(|_| is_yes(self.body.answer));
        heard.map_or_else(|| self.counts_from(), |(at, _)| self.body.time.min(*at))
    }

    /// Whether this yes was said later than that no. Of one from before the update nobody knows.
    fn is_said_after(&self, no: &Self) -> bool {
        self.heard.here.as_ref().is_none_or(|(at, call)| no.heard.is_before(*at, call))
    }

    /// Whether this yes was surely said before that no. One from before the update is taken for it.
    fn is_said_before(&self, no: &Self) -> bool {
        self.heard.here.as_ref().is_none_or(|(at, call)| no.heard.is_after(*at, call))
    }
}

#[derive(Clone)]
pub(crate) struct Party {
    pub(crate) place: usize,
    pub(crate) kind: KindWord,
    pub(crate) joined: u64,
    pub(crate) left: Option<u64>,
    /// When they had left, if that was reported later.
    pub(crate) left_said: Option<u64>,
    pub(crate) child: bool,
    /// There is an open dispute about this line or its person, whatever is on file for them.
    pub(crate) disputed: bool,
    pub(crate) person: Option<String>,
    pub(crate) number: Option<String>,
    pub(crate) link: Vec<Proof>,
}

#[expect(clippy::struct_excessive_bools, reason = "none of them says anything of another one")]
#[derive(Clone)]
pub(crate) struct Session {
    pub(crate) id: String,
    pub(crate) began: u64,
    pub(crate) ended: Option<u64>,
    pub(crate) deleted: bool,
    /// Nobody can tell who said what in it.
    pub(crate) doubt: bool,
    /// Its Call-IDs and the codes of its numbers were removed.
    pub(crate) aged: bool,
    /// All of its data was removed.
    pub(crate) removed: bool,
    /// If it began before the update to format 5: the last entry of then. A yes up to there needs no
    /// other one to the recording. 0 for each other call.
    pub(crate) old_until: u64,
    pub(crate) parties: Vec<Party>,
}

/// A change that is all there or not at all.
pub(crate) struct Change<'a> {
    pub(crate) db: rusqlite::Transaction<'a>,
    pub(crate) keys: &'a StoreKeys,
    signer: &'a Signer,
    is_test: bool,
    /// The server is closed. Then nothing may be stored that helps a yes.
    pub(crate) is_closed: bool,
    head: Head,
    last_yes: u64,
    /// The time of this change.
    pub(crate) now: u64,
    /// The number of the last entry before this change, and the calls and persons that it touched before
    /// it had one of its own: whoever has read the list up to that number has to hear of them.
    first: u64,
    early: RefCell<Vec<(Option<String>, Option<String>)>>,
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
fn blanks_are_listed(keys: &StoreKeys, lines: &[Line]) -> bool {
    unlisted(keys, lines).is_empty()
}

/// The numbers of the blank lines of which no other one says that it blanked them.
fn unlisted(keys: &StoreKeys, lines: &[Line]) -> Vec<u64> {
    let mut blank: Vec<_> =
        lines.iter().filter(|line| line.act.is_none()).map(|line| line.number).collect();
    if blank.is_empty() {
        return blank;
    }
    let mut listed = HashSet::new();
    for line in lines {
        // One that cannot be read says nothing.
        if let Ok(Some(act)) = read_act(keys, line) {
            listed.extend(act.blanks().iter().copied());
        }
    }
    blank.retain(|number| !listed.contains(number));
    blank
}

/// Whether this checkpoint says that the stop log has the file of what was said again. That of a
/// version before 0.4 does not.
fn tells_of_again(key: &PublicKey, checkpoint: Option<&str>) -> bool {
    let text = checkpoint.and_then(|signed| key.open(CHECKPOINT, signed));
    let value = text.and_then(|text| serde_json::from_str::<Value>(&text).ok());
    value.is_some_and(|value| value["repeated"] == true)
}

/// Lines, each with its call.
type Places = [(String, usize)];

const TAKEN_OUT: &str = "an act was taken out of the stop log, and no erasure or deletion did it";

/// What a member of staff says of the database, if the stop log cannot tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum DatabaseWord {
    /// It is the one that was in use.
    Current,
    /// It is a backup.
    Restored,
}

/// Why every answer is no, in a word for programs. It names no file and no day, so everybody may
/// know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotReady {
    StorageFailed,
    Closed,
    ClockBehind,
    ClockAhead,
}

impl NotReady {
    pub(crate) const ALL: [Self; 4] =
        [Self::StorageFailed, Self::Closed, Self::ClockBehind, Self::ClockAhead];

    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::StorageFailed => "storage-failed",
            Self::Closed => "closed",
            Self::ClockBehind => "clock-behind",
            Self::ClockAhead => "clock-ahead",
        }
    }

    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::StorageFailed => "every answer is no: the storage failed. The log says how",
            Self::Closed => {
                "every answer is no until somebody of the staff has looked and sent a release. \
                 The log says why"
            }
            Self::ClockBehind => "every answer is no: the clock is earlier than the last entry",
            Self::ClockAhead => {
                "every answer is no: the clock is far later than the last entry. If it is right, \
                 somebody of the staff has to send a release"
            }
        }
    }
}

/// What no file can say after a release with a backup.
pub(crate) const LOST_SINCE: &str = "deletions and erasures since the backup are not known here: do them again from your own \
     records. Each yes has ended, and a contact counts when it is put on file again";

/// What a member of staff says for a release.
#[derive(Default, Clone, Copy)]
pub(crate) struct Order<'a> {
    pub(crate) by: &'a str,
    pub(crate) reason: &'a str,
    /// The numbers of the acts that nobody can read.
    pub(crate) give_up: &'a [u64],
    pub(crate) database: Option<DatabaseWord>,
    pub(crate) two_stories: Option<&'a Stories>,
    /// The purposes of the rules.
    pub(crate) rules: &'a [String],
    /// Each of them, and what is made from it.
    pub(crate) made: &'a [(String, Vec<String>)],
}

/// What a release did.
pub(crate) struct Released {
    /// The numbers of the acts that nobody can read.
    pub(crate) gave_up: Vec<u64>,
    /// What the member of staff said of the database, if that was needed.
    pub(crate) database: Option<DatabaseWord>,
    /// The holds and open disputes of the stop log that were not taken over.
    pub(crate) left_out: Vec<Value>,
    /// Blank acts of which no act says why.
    pub(crate) blank: Vec<u64>,
    /// The calls of which there are two stories.
    pub(crate) in_doubt: Vec<String>,
}

/// The stops that the files have and this database lacks, as acts that can be done here, and
/// those that nobody can read.
#[derive(Default)]
struct Lacking {
    merge: merge::Merge,
    /// Up to this number the files and the database have the same acts.
    common: u64,
    again: Vec<Again>,
    unread: BTreeSet<u64>,
    /// Something was removed here, and these acts are from before it.
    is_late: bool,
    /// What the acts that only the files have say is blank, by the numbers of here.
    listed: HashSet<u64>,
}

/// Where the acts that a release gives up can stand.
struct LostPart {
    /// No earlier than at this number.
    first: u64,
    /// Whether the database had acts from there on.
    is_here: bool,
    /// When they were given up.
    since: u64,
}

/// Whether the file of what was said again has to be there, and is not.
fn lacks_again(
    db: &Connection,
    key: &PublicKey,
    found: &stop_log::Found,
) -> Result<Option<String>, Error> {
    let sql = "SELECT EXISTS (SELECT 1 FROM record WHERE said IS NOT NULL AND said_copied)";
    let is_lost = matches!(found.repeated, Ok(None))
        && (tells_of_again(key, found.checkpoint.as_deref())
            || db.query_row(sql, [], |row| row.get(0))?);
    Ok(is_lost
        .then(|| "the file repeated.log is missing in the directory of the stop log".to_owned()))
}

/// The place in the journal that a checkpoint is about, and the chain there.
fn place_of_checkpoint(value: &Value) -> Option<(Place, Option<Vec<u8>>)> {
    let place = Place::new(value["epoch"].as_str()?.to_owned(), value["seq"].as_u64()?);
    Some((place, from_base64url(value["chain"].as_str()?)))
}

/// Whether the journal has another chain at the number of a checkpoint.
fn is_other_chain(db: &Connection, number: u64, chain: Option<Vec<u8>>) -> Result<bool, Error> {
    let Some(chain) = chain.filter(|_| number > 0) else { return Ok(false) };
    let sql = "SELECT chain FROM event WHERE seq = ?1";
    let ours = db.query_row(sql, [number], |row| row.get::<_, Vec<u8>>(0)).optional()?;
    Ok(ours != Some(chain))
}

/// Compares, and changes nothing. `in_file` is how many acts the file has, whatever is in `found`. What
/// a closed server did itself is in the head, and in no file: so nothing here takes the number of its
/// acts for what the file had.
fn examine(
    db: &Connection,
    key: &PublicKey,
    head: &Head,
    found: stop_log::Found,
    in_file: usize,
) -> Result<Finding, Error> {
    let unclear = |why: &str| Ok(Finding::Unclear(why.to_owned()));
    let mut restored = false;
    let (mut marks, mut stops) = (vec![(found.mark, None, 0)], 0);
    if let Some(signed) = &found.checkpoint {
        let Some(text) = key.open(CHECKPOINT, signed) else {
            return unclear("the last checkpoint is not signed by this server");
        };
        let value: Value = serde_json::from_str(&text).unwrap_or_default();
        let Some((place, chain)) = place_of_checkpoint(&value) else {
            return unclear("the last checkpoint cannot be read");
        };
        marks.push((place, chain, value["stops"].as_u64().unwrap_or_default()));
    }
    for (mark, chain, acts) in marks {
        let Some(number) = mark.find(db)? else {
            // It comes from a time after the copy that this database is. Only the file can have the acts
            // of that time.
            (restored, stops) = (true, acts.max(stops));
            continue;
        };
        if is_other_chain(db, number, chain)? {
            return unclear("the journal is not the one of the last checkpoint");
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
    let in_file = in_file as u64;
    if in_file < stops {
        return unclear(&format!("the stop log lacks {} acts that it once had", stops - in_file));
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
    if db.pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))? < 5 {
        tell_of_transcripts(&db)?;
    }
    if let Some(stop_log) = stop_log {
        let keys = store_keys(data)?;
        let (_log, found) = StopLog::open(stop_log, &keys.stops)?;
        let mut found = found.map_err(|damaged| Error::new(damaged.why))?;
        if !blanks_are_listed(&keys, &found.lines) {
            return Err(Error::new(TAKEN_OUT));
        }
        // An earlier version has no such file, and its records do not say whether it needs one.
        let format: i32 = db.pragma_query_value(None, "user_version", |row| row.get(0))?;
        let lacks = if format < 4 { None } else { lacks_again(&db, &key, &found)? };
        if let Some(why) = found.take_again().1.or(lacks) {
            return Err(Error::new(why));
        }
        let in_file = found.lines.len();
        match examine(&db, &key, &head, found, in_file)? {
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
        upgrade(&mut db, &keys)?;
        let head = read_head(&db)?;
        let (stop_log, found) = StopLog::open(stop_log, &keys.stops)?;
        // Another journal, which was lost or which another copy has, can have a yes after the last
        // entry of this one.
        let last_yes = head.seq + 1;
        let mut store = Self {
            db,
            keys,
            signer,
            head,
            clock: random_name("")?,
            stop_log,
            closed: None,
            unread: RefCell::default(),
            kept_numbers: RefCell::default(),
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
            Err(damaged) => Err(store.use_good(damaged)?),
        };
        store.closed = compared.err();
        if store.closed.is_some() {
            // What is filed until the release gets no number that the files can have for something
            // else. So what they prove now they prove then too, also if better ones are put there.
            let begun = store.change_at(store.head.time, |change| change.new_epoch("closed", None));
            begun.map_err(|refusal| Error::new(refusal.detail))?;
            store.last_yes = store.head.seq + 1;
        } else if let Err(error) = store.stop_log.settle(&store.head.place()) {
            eprintln!("consent-server: {error}");
        }
        store.is_behind = true;
        Ok(store)
    }

    /// The comparison at a start. The inner error is why the server stays closed.
    fn compare(&mut self, mut found: stop_log::Found) -> Result<Result<(), String>, Error> {
        if !blanks_are_listed(&self.keys, &found.lines) {
            return Ok(Err(TAKEN_OUT.to_owned()));
        }
        let lacks_again = lacks_again(&self.db, self.signer.public(), &found)?;
        let (again, damaged) = found.take_again();
        let lacks_again = damaged.or(lacks_again);
        let is_told = tells_of_again(self.signer.public(), found.checkpoint.as_deref());
        let count = found.lines.len();
        let finding = examine(&self.db, self.signer.public(), &self.head, found, count)?;
        let (missing, lacks_acts) = match finding {
            Finding::Fits(lacks_acts) => (None, lacks_acts),
            Finding::Behind(missing) => (Some(missing), false),
            Finding::Unclear(why) => return Ok(Err(why)),
        };
        // The process can have ended after the log had them and before the database knew it.
        let sql = "UPDATE stop SET copied = 1 WHERE NOT copied AND number <= ?1";
        self.db.execute(sql, [count])?;
        // It can have all acts, and lack that one of them was said again.
        let missing = match missing {
            None if self.lacks_place(&again)? => Some(Vec::new()),
            missing => missing,
        };
        let is_restored = missing.is_some();
        if let Some(missing) = missing {
            self.catch_up(&missing, &again)?;
            // What an act removed again is overwritten in the file too.
            self.truncate()?;
            self.last_yes = self.head.seq + 1;
        } else {
            // What was said again adds no entry to the journal, so a crash can leave it out.
            if !again.is_empty() {
                let taken = self.change_at(self.head.time, |change| {
                    again
                        .iter()
                        .try_for_each(|one| change.say_again(&one.handle, &one.place, &one.heard))
                });
                taken.map_err(|refusal| Error::new(refusal.detail))?;
            }
            if lacks_acts {
                self.is_behind = true;
                self.copy_stops();
            }
        }
        self.see_acts(|_, _| true)?;
        // What the good files have is done before this closes the server.
        if let Some(why) = lacks_again.or_else(|| self.why_unread()) {
            return Ok(Err(why));
        }
        self.rewrite_stops();
        // The file can be an older one. And from the first start of 0.4 on it has to be there. The
        // last checkpoint can be one of the journal that was lost: the next start would find that
        // again.
        let has_checkpoint = is_told && !is_restored;
        let written = self
            .rewrite_again()
            .and_then(|()| if has_checkpoint { Ok(()) } else { self.write_checkpoint() });
        if let Err(error) = written {
            eprintln!("consent-server: {error}");
        }
        Ok(Ok(()))
    }

    /// Whether the files prove that this database is a copy from before their time. Both are written
    /// after an entry is in the database. Acts that it lacks prove nothing: a crash leaves one out.
    fn is_older(&self) -> Result<bool, Error> {
        let (mark, checkpoint) = self.stop_log.marks();
        let text = checkpoint.and_then(|signed| self.signer.public().open(CHECKPOINT, &signed));
        let value = text.and_then(|text| serde_json::from_str(&text).ok());
        let checkpoint = value.and_then(|value: Value| place_of_checkpoint(&value));
        for (place, chain) in mark.map(|mark| (mark, None)).into_iter().chain(checkpoint) {
            let Some(number) = place.find(&self.db)? else { return Ok(true) };
            if is_other_chain(&self.db, number, chain)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Does the acts from before the first one that is damaged, if this database lacks them. The
    /// server stays closed. Returns why.
    fn use_good(&mut self, damaged: Damaged) -> Result<String, Error> {
        let Damaged { why, mut lines } = damaged;
        let common = self.common(&lines)?;
        if common as u64 == self.head.stops && lines.len() > common {
            self.catch_up(&lines.split_off(common), &[])?;
        }
        Ok(why)
    }

    /// How many of these acts are the first ones here too.
    fn common(&self, lines: &[Line]) -> Result<usize, Error> {
        let sql = "SELECT mac FROM stop WHERE number = ?1";
        let mut statement = self.db.prepare(sql)?;
        for (count, line) in lines.iter().enumerate() {
            let ours =
                statement.query_row([line.number], |row| row.get::<_, Hash>(0)).optional()?;
            if ours != Some(line.mac) {
                return Ok(count);
            }
        }
        Ok(lines.len())
    }

    /// The name of each act of the database, with its number.
    fn names(&self) -> Result<HashMap<String, u64>, Error> {
        let mut statement = self.db.prepare("SELECT number, act, hash, mac FROM stop")?;
        let lines = statement.query_map([], line)?;
        let named = |line: Line| (merge::name_of(&self.keys, &line), line.number);
        Ok(lines.map(|line| line.map(named)).collect::<Result<_, _>>()?)
    }

    /// What the files have now that this database lacks, and why they cannot be used, if that is
    /// so. Somebody can have put good ones in their place. What was done here since the server was
    /// closed has the numbers of other acts there.
    fn lacking(&mut self) -> Result<(Lacking, Option<String>), Error> {
        let mut found = match self.stop_log.look(&self.keys.stops) {
            Ok(found) => Ok(found),
            Err(Damaged { why, lines }) => Err((why, lines)),
        };
        let lines = match &mut found {
            Ok(found) => &mut found.lines,
            Err((_, lines)) => lines,
        };
        let are_listed = blanks_are_listed(&self.keys, lines);
        let (in_file, common) = (lines.len(), self.common(lines)?);
        let known = self.names()?;
        let mut names: HashMap<u64, String> =
            lines.iter().map(|line| (line.number, merge::name_of(&self.keys, line))).collect();
        // Until here they are the same, also if one is blank and cannot say its first name.
        for (name, number) in &known {
            if *number <= common as u64 {
                names.insert(*number, name.clone());
            }
        }
        let more = lines.split_off(common);
        // An act that both had once and only one has now: they are not of one server, or one of the
        // files is an older one.
        let sql = "SELECT count(*) FROM stop WHERE number > ?1 AND copied";
        let lost: u64 = self.db.query_row(sql, [common], |row| row.get(0))?;
        let mut lacking = Lacking { common: common as u64, ..Lacking::default() };
        let (mut there, mut both) = (Vec::new(), Vec::new());
        for line in &*lines {
            // If only the file has one that cannot be read, the database has it.
            if let Ok(Some(act)) = read_act(&self.keys, line) {
                both.push((names[&line.number].clone(), act));
            }
        }
        for line in more.into_iter().filter(|_| lost == 0 || common > 0) {
            let name = names[&line.number].clone();
            match read_act(&self.keys, &line) {
                Ok(Some(act)) if known.contains_key(&name) => both.push((name, act)),
                Ok(Some(act)) => {
                    let sealed = line.act.unwrap_or_default();
                    let filed = merge::filed_of(&self.keys, &sealed);
                    there.push(merge::Named { name, filed, act, sealed });
                }
                Ok(None) => {}
                Err(_) => _ = lacking.unread.insert(line.number),
            }
        }
        let why = match found {
            Err((why, _)) => Some(why),
            Ok(_) if !are_listed => Some(TAKEN_OUT.to_owned()),
            Ok(mut found) => {
                let lost = lacks_again(&self.db, self.signer.public(), &found)?;
                let (again, damaged) = found.take_again();
                lacking.again = again;
                let compared = examine(&self.db, self.signer.public(), &self.head, found, in_file)?;
                let unclear = if let Finding::Unclear(why) = compared { Some(why) } else { None };
                damaged.or(lost).or(unclear)
            }
        };
        // An act is common by its name, wherever it stands. What is blank in one of the two is read in
        // the other one.
        let in_file: HashMap<&String, u64> = names.iter().map(|(at, name)| (name, *at)).collect();
        let of: HashMap<u64, &String> = known.iter().map(|(name, at)| (*at, name)).collect();
        let (mut own, mut common) = (Vec::new(), Vec::new());
        self.see_acts(|number, act| {
            match of.get(&number) {
                Some(name) if in_file.contains_key(name) => common.push((number, act)),
                _ => own.push((number, act)),
            }
            true
        })?;
        let read: HashSet<u64> = common.iter().map(|(number, _)| *number).collect();
        common.extend(both.into_iter().filter_map(|(name, act)| {
            known.get(&name).filter(|at| !read.contains(at)).map(|at| (*at, act))
        }));
        common.sort_by_key(|(number, _)| *number);
        let common: Vec<Act> = common.into_iter().map(|(_, act)| act).collect();
        let numbers: HashMap<u64, u64> =
            names.iter().filter_map(|(at, name)| Some((*at, *known.get(name)?))).collect();
        let listed = there.iter().flat_map(|one| one.act.blanks());
        lacking.listed = listed.filter_map(|number| numbers.get(number).copied()).collect();
        lacking.is_late = !there.is_empty() && own.iter().any(|(_, act)| act.removes());
        lacking.merge = self.merge(&common, &own, there, &numbers)?;
        Ok((lacking, why))
    }

    /// Blanks what came from a number while the server was closed, if a release has done it. What came
    /// from a number that nobody has is for whoever has it next. If the clock of the closed server waited
    /// for somebody to confirm it, that has the time of an older entry, and waits `since` the release.
    fn done_for_numbers(&self, since: Option<u64>) -> Result<Vec<Act>, Error> {
        let (mut blanks, mut waiting) = (Vec::new(), BTreeSet::new());
        for (number, search, no) in self.numbers_kept()? {
            if self.has_number(&search)? {
                blanks.push(number);
            } else if since.is_some() {
                blanks.push(number);
                waiting.insert((search, no));
            }
        }
        let mut acts = Vec::new();
        if !blanks.is_empty() {
            acts.push(Act::Aged { blanks });
        }
        if let Some(time) = since {
            let again = waiting.into_iter();
            acts.extend(again.map(|(search, no)| Act::FromNumber { search, time, no }));
        }
        Ok(acts)
    }

    /// What came by a clock that was ahead has a time after `now`, at which staff confirm the right
    /// one, and nobody can tell when it was. So a call that began then, or in which somebody joined,
    /// left or said yes, is in doubt, and one with the same Call-ID with it. A yes for all calls ends,
    /// with each one that it reached. A dispute was opened after the last entry with a time that
    /// can be right. Adds the `acts`, which hold in each copy too, and returns the calls.
    fn still_to_come(
        &self,
        now: u64,
        made: &[(String, Vec<String>)],
        acts: &mut Vec<Act>,
    ) -> Result<BTreeSet<String>, Error> {
        let yes = "SELECT r.*, e.body ->> '$.record.recipient' AS recipient,
                e.body ->> '$.record.detail' AS detail, e.body ->> '$.record.until' AS until
            FROM record r JOIN event e USING (seq)
            WHERE r.seq > (SELECT coalesce(max(seq), 0) FROM event WHERE time <= ?1)
                AND e.body ->> '$.record.answer' = 'given'";
        let sql = format!(
            "SELECT id FROM session WHERE began > ?1 OR NOT doubt AND (id IN (SELECT session FROM party WHERE max(joined,
                    coalesce(left_at, 0), coalesce(left_said, 0)) > ?1)
                OR id IN (SELECT coalesce(session, origin) FROM ({yes}))) ORDER BY id"
        );
        let mut statement = self.db.prepare(&sql)?;
        let calls = statement.query_map([now], |row| row.get(0))?;
        let calls = self.with_same_calls(calls.collect::<Result<_, _>>()?, now)?;
        let held = Some(now);
        acts.extend(calls.iter().map(|call| Act::InDoubt { session: call.clone(), held }));
        let sql = format!(
            "SELECT person, purpose, recipient, 'summary', 0, 0 FROM ({yes}) WHERE session IS NULL
            UNION SELECT person, purpose, recipient, detail, until, since FROM ({yes})
                WHERE session IS NULL"
        );
        let mut statement = self.db.prepare(&sql)?;
        // The first one ends each one for all calls, and the other one what these limited.
        let ended = statement.query_map([now], |row| {
            Ok(Act::CutDown {
                about: About::Person { person: row.get(0)?, session: None },
                purpose: row.get(1)?,
                recipient: row.get(2)?,
                detail: if row.get::<_, String>(3)? == "full" {
                    DetailWord::Full
                } else {
                    DetailWord::Summary
                },
                until: row.get(4)?,
                since: row.get(5)?,
                why: LessWord::Filed,
                heard: None,
                began: None,
            })
        })?;
        let sql = "SELECT id, person, (SELECT max(time) FROM event WHERE time <= ?1) FROM dispute
            WHERE time > ?1 AND closed IS NULL AND session IS NULL
                AND person IS NOT NULL";
        let mut statement = self.db.prepare(sql)?;
        let opened = statement.query_map([now], |row| {
            Ok(Act::Dispute {
                id: row.get(0)?,
                time: row.get::<_, Option<u64>>(2)?.unwrap_or(0),
                person: row.get(1)?,
                session: None,
                party: 0,
                refused: Vec::new(),
                lines: Vec::new(),
                heard: None,
                through: None,
            })
        })?;
        for act in ended {
            let act = act?;
            self.end_limited(&act, made, acts)?;
            acts.push(act);
        }
        for act in opened {
            acts.push(act?);
        }
        Ok(calls)
    }

    /// A yes for more to another recipient, and one to what is made from the purpose of this yes for less,
    /// can have been limited by it alone. Nobody can tell which call began later than it was said, so each
    /// of them ends for all calls.
    fn end_limited(
        &self,
        act: &Act,
        made: &[(String, Vec<String>)],
        acts: &mut Vec<Act>,
    ) -> Result<(), Error> {
        let Act::CutDown { about, purpose: source, recipient: to, until: 1.., .. } = act else {
            return Ok(());
        };
        let sql = "SELECT DISTINCT e.body ->> '$.record.recipient' AS recipient
            FROM record r JOIN event e USING (seq)
            WHERE r.person = ?1 AND r.session IS NULL AND r.purpose = ?2
                AND e.body ->> '$.record.answer' = 'given'
                AND (?3 IS NULL OR recipient IS NULL OR recipient = ?3)";
        let mut statement = self.db.prepare_cached(sql)?;
        let made = made.iter().filter(|(purpose, _)| purpose == source).flat_map(|(_, made)| made);
        for one in std::iter::once(source).chain(made) {
            let found = statement.query_map(params![about.person(), one, to], |row| row.get(0))?;
            for other in found.collect::<Result<Vec<Option<String>>, _>>()? {
                // These end already.
                if one == source && other == *to {
                    continue;
                }
                let mut less = act.clone();
                if let Act::CutDown { purpose, recipient, since, .. } = &mut less {
                    purpose.clone_from(one);
                    *recipient = other;
                    *since = 0;
                }
                if self.has_yes_for_more(&less)? {
                    acts.push(less);
                }
            }
        }
        Ok(())
    }

    /// The `calls`, and each one with a Call-ID of theirs that was not over at the last entry with a
    /// time that can be right, but for those that are in doubt already.
    fn with_same_calls(
        &self,
        mut calls: BTreeSet<String>,
        now: u64,
    ) -> Result<BTreeSet<String>, Error> {
        if calls.is_empty() {
            return Ok(calls);
        }
        let sql = "SELECT id, calls, doubt FROM session
            WHERE ended IS NULL OR ended > (SELECT max(time) FROM event WHERE time <= ?1)";
        let mut statement = self.db.prepare(sql)?;
        let mut rows = statement.query([now])?;
        let (mut codes, mut others) = (BTreeSet::new(), Vec::new());
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let own = match row.get::<_, Option<Vec<u8>>>(1)? {
                Some(own) => CallIds::open(&self.keys, &own)?.into_codes(&self.keys),
                None => BTreeSet::new(),
            };
            let is_in_doubt = row.get(2)?;
            if calls.contains(&id) {
                codes.extend(own);
                if is_in_doubt {
                    calls.remove(&id);
                }
            } else if !is_in_doubt {
                others.push((id, own));
            }
        }
        let same = others.into_iter().filter(|(_, own)| !own.is_disjoint(&codes));
        calls.extend(same.map(|(id, _)| id));
        Ok(calls)
    }

    /// The first thing that this version writes in a stop log.
    pub(crate) fn say_format(&mut self) -> Result<(), Error> {
        let version = FORMAT.unsigned_abs();
        let sql = "SELECT format FROM head";
        let is_said = self.db.query_row(sql, [], |row| row.get::<_, u32>(0))? >= version;
        if is_said || self.closed.is_some() {
            return Ok(());
        }
        let done = self.stop(self.head.time, &[Act::NewFormat { version }], |_| Ok(()));
        done.map(|_| ()).map_err(|refusal| Error::new(refusal.detail))
    }

    /// Whether a no that is here was said again at a place that this journal does not have.
    fn lacks_place(&self, again: &[Again]) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM record WHERE handle = ?1)";
        for one in again {
            if one.place.find(&self.db)?.is_none()
                && self.db.prepare_cached(sql)?.query_row([&one.handle], |row| row.get(0))?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Does the acts again that the database lacks.
    fn catch_up(&mut self, missing: &[Line], again: &[Again]) -> Result<(), Error> {
        // One that cannot be read is there without being done, and that closes the server.
        let acts = missing.iter().map(|line| read_act(&self.keys, line).ok().flatten());
        let acts: Vec<_> = acts.collect();
        self.kept_numbers.take();
        // With the time of the last entry: whether the clock is right is judged afterwards.
        self.change_at(self.head.time, |change| {
            // Each entry from here on is one of another journal than what came after the copy.
            change.new_epoch("restore", Some(missing.len()))?;
            if !missing.is_empty() {
                // The stop log goes on after what the copy has, so it got all of that later.
                change.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
            }
            let mut for_later_names = Vec::new();
            for (act, line) in acts.iter().zip(missing) {
                change.add_stop(line)?;
                // One without its text is about somebody or something that is removed further on.
                match act {
                    Some(act @ Act::CutDown { .. }) => {
                        change.keep_end(act)?;
                        if change.cut_down(act)? {
                            for_later_names.push(act);
                        }
                    }
                    Some(act) => change.apply(act)?,
                    None => {}
                }
            }
            // Each line has its name now, and each yes here is older than these acts.
            for act in for_later_names {
                change.cut_down(act)?;
            }
            // After the acts, which file the noes that the copy lacks.
            again.iter().try_for_each(|one| change.say_again(&one.handle, &one.place, &one.heard))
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

    /// When a no was heard that is said `now`. A yes has to be later than this. If nobody has confirmed
    /// the clock yet, the time of the act is older, and a yes from between them would end it.
    pub(crate) fn heard_at(&self, now: u64) -> u64 {
        now.max(self.head.time)
    }

    /// What is said `now`, or was at this time of the switchboard of a call.
    pub(crate) fn hearing(&self, now: u64, here: Option<(u64, String)>) -> Hearings {
        let heard = if here.is_some() {
            Heard { here, ..Heard::default() }
        } else {
            Heard::at(self.heard_at(now))
        };
        // Whether nobody can say what time it is.
        let unsure = now < self.head.time || self.is_far_later(now);
        Hearings::one(&self.clock, Heard { unsure, ..heard })
    }

    /// The clock is right `now`, and all that was heard by these was said before. An older copy can
    /// have it without this time, so that is in the stop log too.
    fn settle(&mut self, now: u64, clocks: BTreeSet<String>) -> Result<(), Refusal> {
        if clocks.is_empty() {
            return Ok(());
        }
        let clocks = clocks.into_iter().collect();
        // What is said from now on is later.
        self.clock = random_name("")?;
        self.stop(now, &[Act::Settled { time: now, clocks }], |_| Ok(()))?;
        Ok(())
    }

    /// Before somebody says something in this conversation: each no in it to one of these purposes
    /// whose time says nothing gets one, if the clock is right `now`.
    pub(crate) fn settle_first(
        &mut self,
        now: u64,
        session: &Session,
        purposes: Option<&[&str]>,
    ) -> Result<(), Refusal> {
        if self.ready(now).is_err() { Ok(()) } else { self.settle_for(now, session, purposes) }
    }

    /// The same for those that can end a yes to one of these purposes in this conversation.
    pub(crate) fn settle_for(
        &mut self,
        now: u64,
        session: &Session,
        purposes: Option<&[&str]>,
    ) -> Result<(), Refusal> {
        let mut noes = self.records(session, purposes)?;
        noes.retain(|one| !is_yes(one.body.answer) && one.heard.is_wrong(now));
        let clocks = noes.iter().flat_map(|no| no.hearings.wrong(now)).map(ToOwned::to_owned);
        self.settle(now, clocks.collect())
    }

    /// Whether so long nothing happened that the clock can be wrong. That only matters if what is
    /// stored has an end: it would be gone for good.
    const fn is_far_later(&self, now: u64) -> bool {
        self.has_end && self.head.seq > 0 && now > self.head.time.saturating_add(MAX_SILENCE_MS)
    }

    /// Why no answer can be yes at `now`, if that is so.
    pub(crate) fn not_ready(&self, now: u64) -> Option<NotReady> {
        if self.failed {
            Some(NotReady::StorageFailed)
        } else if self.closed.is_some() {
            Some(NotReady::Closed)
        } else if now < self.head.time {
            Some(NotReady::ClockBehind)
        } else {
            self.is_far_later(now).then_some(NotReady::ClockAhead)
        }
    }

    /// Whether answers can be yes at `now`, or why not, for whoever has a token.
    pub(crate) fn ready(&self, now: u64) -> Result<(), String> {
        Err(match self.not_ready(now) {
            None => return Ok(()),
            Some(NotReady::StorageFailed) => "the storage failed".to_owned(),
            Some(NotReady::Closed) => self.closed.clone().unwrap_or_default(),
            Some(NotReady::ClockBehind) => "the clock is earlier than the last entry".to_owned(),
            // The usual reason is a server that was off, and then a release is all it needs.
            Some(NotReady::ClockAhead) => format!(
                "the clock is far later than the last entry, which is of {}. Somebody has to \
                 confirm that it is right",
                keep::day_text(self.head.time)
            ),
        })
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
        self.run(now, &[], &[], work).map(|(result, _)| result)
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
        self.stop_again(now, acts, Vec::new(), more)
    }

    /// The same, and the noes with these handles were said again: they are later than each yes that
    /// is there, and there is no new record of them.
    pub(crate) fn stop_again<T>(
        &mut self,
        now: u64,
        acts: &[Act],
        handles: Vec<String>,
        more: impl FnOnce(&mut Change<'_>) -> Result<T, Refusal>,
    ) -> Result<(T, bool), Refusal> {
        if acts.iter().any(Act::removes) {
            self.can_remove()?;
        }
        self.do_acts(now, acts, handles, more)
    }

    /// Whether something can be removed or changed. A release does what only the stop log has after
    /// what this server took while it was closed. So that can only be a no, or something it needs:
    /// after an erasure, a no of before it would find no line of this person.
    pub(crate) fn can_remove(&self) -> Result<(), Refusal> {
        self.closed.as_ref().map_or(Ok(()), |why| {
            let text = format!("send this again after the release. The server is closed: {why}");
            Err(Refusal::new(503, "not-ready", text))
        })
    }

    fn do_acts<T>(
        &mut self,
        now: u64,
        acts: &[Act],
        handles: Vec<String>,
        more: impl FnOnce(&mut Change<'_>) -> Result<T, Refusal>,
    ) -> Result<(T, bool), Refusal> {
        let place = self.head.place();
        let again = handles.into_iter().map(|handle| Again {
            handle,
            place: place.clone(),
            heard: Hearings::default(),
        });
        let acts: Vec<_> = acts.iter().map(|act| ToFile::from(act.clone())).collect();
        self.file(now, &acts, &again.collect::<Vec<_>>(), more)
    }

    fn file<T>(
        &mut self,
        now: u64,
        acts: &[ToFile],
        again: &[Again],
        more: impl FnOnce(&mut Change<'_>) -> Result<T, Refusal>,
    ) -> Result<(T, bool), Refusal> {
        if acts.iter().any(|one| one.act.changes_kept_numbers()) {
            self.kept_numbers.take();
        }
        let mut lines: Vec<Line> = Vec::with_capacity(acts.len());
        let (mut number, mut before) = (self.head.stops, self.head.stop_mac);
        // The first entry of this change. What was filed before it was there when this was said.
        let place = Place::new(self.head.epoch.clone(), self.head.seq + 1);
        for ToFile { act, sealed, first } in acts {
            let act = if let Some(sealed) = sealed {
                sealed.clone()
            } else {
                let mut text = serde_json::to_value(act).map_err(|e| Error::new(e.to_string()))?;
                let filed = if let Some(first) = first {
                    text["first"] = first.name.as_str().into();
                    first.filed.clone()
                } else {
                    Some(place.clone())
                };
                if let Some(filed) = filed {
                    text["filed"] = json!(filed);
                }
                seal(&self.keys.fields, "stop", text.to_string().as_bytes())?
            };
            number += 1;
            let line = Line::new(&self.keys.stops, &before, number, act);
            before = line.mac;
            lines.push(line);
        }
        self.run(now, &lines, again, |change| {
            again
                .iter()
                .try_for_each(|one| change.say_again(&one.handle, &one.place, &one.heard))?;
            for (ToFile { act, .. }, line) in acts.iter().zip(&lines) {
                change.add_stop(line)?;
                change.apply(act)?;
            }
            more(change)
        })
    }

    /// Makes a change. `lines` and `again` go to the stop log when nothing can refuse the change
    /// any more, and before it counts.
    fn run<T>(
        &mut self,
        now: u64,
        lines: &[Line],
        again: &[Again],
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
            is_closed: self.closed.is_some(),
            head: self.head.clone(),
            last_yes: self.last_yes,
            now,
            first: self.head.seq,
            early: RefCell::default(),
        };
        let result = work(&mut change)?;
        change.touch_late()?;
        let Change { db, head, last_yes, .. } = change;
        if head != self.head {
            let sql = "UPDATE head SET epoch = ?1, seq = ?2, chain = ?3, time = ?4, stops = ?5,
                stop_mac = ?6";
            let Head { epoch, seq, chain, time, stops, stop_mac } = &head;
            db.prepare_cached(sql)?.execute(params![epoch, seq, chain, time, stops, stop_mac])?;
        }
        // If only this fails, the stop still holds, and the answer says so.
        let copied = has_all && {
            // The acts are last: none of them can be there twice, and what was said again can.
            let key = &self.keys.stops;
            let mut added = Ok(());
            if !again.is_empty() {
                // When it was said is known by now.
                let mut again = again.to_vec();
                for one in &mut again {
                    one.heard = heard_of(&db, &one.handle)?.unwrap_or_default().to_log();
                }
                added = self.stop_log.add_again(key, &again);
            }
            if added.is_ok() && !lines.is_empty() {
                added = self.stop_log.add(lines);
            }
            added.inspect_err(|error| eprintln!("consent-server: {error}")).is_ok()
        };
        let commit = |db: rusqlite::Transaction<'_>| -> rusqlite::Result<()> {
            if let (Some(first), false) = (lines.first(), copied) {
                db.execute("UPDATE stop SET copied = 0 WHERE number >= ?1", [first.number])?;
            }
            for one in again.iter().filter(|_| !copied) {
                db.execute("UPDATE record SET said_copied = 0 WHERE handle = ?1", [&one.handle])?;
            }
            crash_point("after-stop-log");
            crash_point("before-commit");
            db.commit()
        };
        if let Err(error) = commit(db) {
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
            if let Err(error) = self.stop_log.mark(&self.head.place(), new_epoch) {
                eprintln!("consent-server: {error}");
            }
        }
        Ok((result, copied))
    }

    /// Writes the acts to the stop log that it could not take earlier. Returns whether
    /// it has them all.
    pub(crate) fn copy_stops(&mut self) -> bool {
        // The log is not the one of this database, or cannot be read. A line more would only be one
        // that nobody can use. The release writes them all.
        if self.closed.is_some() {
            return false;
        }
        if !self.is_behind {
            return true;
        }
        let copy = |store: &mut Self| -> Result<(), Error> {
            let mut lines = read_lines(&store.db, "WHERE NOT copied")?;
            if !lines.is_empty() {
                lines.retain(|line| Some(line.number) > store.stop_log.last());
                store.stop_log.add(&lines)?;
                store.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
            }
            let again = read_again(&store.db, "NOT said_copied")?;
            if !again.is_empty() {
                store.stop_log.add_again(&store.keys.stops, &again)?;
                let sql = "UPDATE record SET said_copied = 1 WHERE NOT said_copied";
                store.db.execute(sql, [])?;
            }
            Ok(())
        };
        let copied = copy(self).inspect_err(|error| eprintln!("consent-server: {error}")).is_ok();
        self.is_behind = !copied;
        copied
    }

    /// Calls `see` with each act that is not blank, in their order, until it returns false. There
    /// can be very many, so no more than one is in memory. One that the database cannot read is
    /// read from the stop log, and the database gets it back. If neither has it, nobody can say
    /// whom it stops: it stays, and closes the server.
    pub(crate) fn see_acts(&self, mut see: impl FnMut(u64, Act) -> bool) -> Result<(), Error> {
        let sql = "SELECT number, act, hash, mac FROM stop WHERE act IS NOT NULL ORDER BY number";
        let mut statement = self.db.prepare(sql)?;
        let mut rows = statement.query([])?;
        let mut mended = Vec::new();
        while let Some(row) = rows.next()? {
            let line = line(row)?;
            let act = if let Ok(Some(act)) = read_act(&self.keys, &line) {
                act
            } else {
                let copy = self.stop_log.find(line.number).filter(|copy| copy.mac == line.mac);
                let act = copy.as_ref().and_then(|copy| read_act(&self.keys, copy).ok().flatten());
                let (Some(copy), Some(act)) = (copy, act) else {
                    self.unread.borrow_mut().insert(line.number);
                    continue;
                };
                mended.push(copy);
                act
            };
            if !see(line.number, act) {
                break;
            }
        }
        for line in mended {
            let sql = "UPDATE stop SET act = ?2 WHERE number = ?1";
            self.db.execute(sql, params![line.number, line.act])?;
        }
        Ok(())
    }

    /// How many acts can be read in neither copy, as far as somebody looked.
    pub(crate) fn unread(&self) -> usize {
        self.unread.borrow().len()
    }

    /// Why an act that can be read in neither copy closes the server.
    fn why_unread(&self) -> Option<String> {
        let numbers: Vec<_> = self.unread.borrow().iter().map(u64::to_string).collect();
        let text = "these acts can be read neither in the database nor in the stop log, and nobody \
                    can say whom they stop";
        (!numbers.is_empty()).then(|| format!("{text}: {}", numbers.join(", ")))
    }

    /// The acts that name a person, with their numbers, and each close of a dispute: one can take the
    /// name from a line.
    fn acts_naming(&self, person: &str) -> Result<Vec<(u64, Act)>, Error> {
        let mut found = Vec::new();
        self.see_acts(|number, act| {
            if act.person() == Some(person) || matches!(act, Act::DisputeClosed { .. }) {
                found.push((number, act));
            }
            true
        })?;
        Ok(found)
    }

    /// Removes from the stop log what an erasure has blanked here. If it cannot, it is
    /// tried again at each checkpoint and at each start. Returns whether it is done. While the
    /// server is closed it waits for the release: the file can have acts that nobody has here, and
    /// with one of the database alone the next start would not see that.
    pub(crate) fn rewrite_stops(&mut self) -> bool {
        if self.closed.is_none() {
            self.closed = self.why_unread();
            if let Some(why) = &self.closed {
                eprintln!("consent-server: every answer is no until a release: {why}");
            }
        }
        if self.closed.is_some() {
            return false;
        }
        let rewrite = |store: &mut Self| -> Result<(), Error> {
            let sql = "SELECT rewrite FROM head";
            if store.db.query_row(sql, [], |row| row.get::<_, bool>(0))? {
                store.stop_log.rewrite(&read_lines(&store.db, "WHERE copied")?)?;
                // It has names of records that are gone now.
                store.rewrite_again()?;
                store.db.execute("UPDATE head SET rewrite = 0", [])?;
            }
            Ok(())
        };
        rewrite(self).inspect_err(|error| eprintln!("consent-server: {error}")).is_ok()
    }

    /// Writes the noes that were said again anew in the stop log, one line for each.
    fn rewrite_again(&mut self) -> Result<(), Error> {
        let mut again = read_again(&self.db, "said IS NOT NULL")?;
        let sql = "SELECT handle, place, heard FROM said_elsewhere ORDER BY handle";
        let mut statement = self.db.prepare(sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let heard = read_heard(row.get(2)?, 0)?;
            again.push(Again { handle: row.get(0)?, place: row.get(1)?, heard });
        }
        drop(rows);
        drop(statement);
        self.stop_log.rewrite_again(&self.keys.stops, &again)?;
        self.db.execute("UPDATE record SET said_copied = 1 WHERE NOT said_copied", [])?;
        Ok(())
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
        if self.stop_log.is_again_long() {
            self.rewrite_again()?;
        }
        self.write_checkpoint()?;
        Ok(())
    }

    fn write_checkpoint(&mut self) -> Result<(), Error> {
        let signed = self.signed_checkpoint()?;
        self.stop_log.add_checkpoint(&signed)
    }

    fn signed_checkpoint(&self) -> Result<String, Error> {
        let Head { epoch, seq, chain, time, stops, .. } = &self.head;
        // While the server is closed only a release writes one, and that makes the file.
        let repeated = self.closed.is_some() || self.stop_log.has_again();
        let text = json!({
            "epoch": epoch, "seq": seq, "chain": base64url(chain), "time": time, "stops": stops,
            "repeated": repeated,
        });
        self.signer.sign(CHECKPOINT, &text.to_string())
    }

    /// If this start did a restore, that was now.
    pub(crate) fn date_restore(&self, now: u64) -> Result<(), Error> {
        let now = self.act_time(now);
        self.db.execute("UPDATE epoch SET restored = ?1 WHERE restored IS NULL", [now])?;
        Ok(())
    }

    /// Whether the database can lack what came just before this time or later.
    pub(crate) fn was_restored_since(&self, time: u64) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM epoch WHERE restored >= max(?1, 1))";
        Ok(self.db.query_row(sql, [time], |row| row.get(0))?)
    }

    /// Opens a server that was closed, on the word of a member of staff. The stop log
    /// is written anew from the database, and a new epoch begins.
    /// It gives up the acts that no copy can read, and they have to be in `give_up`: whoever
    /// releases has to know which they are. Returns their numbers.
    pub(crate) fn release(&mut self, now: u64, order: &Order<'_>) -> Result<Released, Refusal> {
        let Order { by, reason, give_up, database, two_stories, rules, made } = *order;
        // Somebody can have put a good file in the place of the damaged one.
        self.unread.take();
        self.see_acts(|_, _| true)?;
        let here = self.unread.borrow().clone();
        let was_closed = self.closed.is_some();
        let (mut lacking, why) = if was_closed { self.lacking()? } else { Default::default() };
        self.unread.borrow_mut().extend(&lacking.unread);
        if let Some(why) = self.why_unread()
            && self.unread.borrow().iter().any(|number| !give_up.contains(number))
        {
            let text = format!("{why}. If no better copy is left, name them in give_up");
            return Err(Refusal::new(409, "unread-acts", text));
        }
        if let (Some(why), None) = (&why, database) {
            let text = format!(
                "{why}. Put a good stop log in its place, or say in database which one this is: \
                 \"current\", the one that was in use, or \"restored\", a backup, or if you are \
                 not sure. With \"restored\" each yes ends"
            );
            return Err(Refusal::new(409, "which-database", text));
        }
        if why.is_some() && database == Some(DatabaseWord::Current) && self.is_older()? {
            let text = "the files beside the stop log are from a later time than this database, \
                        so this database is a backup: say \"restored\"";
            return Err(Refusal::new(409, "older-database", text));
        }
        if lacking.is_late && database != Some(DatabaseWord::Restored) {
            let text = "this database has a deletion or an erasure that the stop log lacks, and \
                        the stop log has acts that this database lacks. A no can be about a line \
                        that is gone, so say \"restored\"";
            return Err(Refusal::new(409, "older-database", text));
        }
        self.say_stories(&lacking.merge, two_stories)?;
        let lost: Vec<_> = self.unread.take().into_iter().collect();
        // A line that only the file has gets another number, or none.
        let mut blanks: Vec<_> = here.into_iter().collect();
        // If the files are good, they say it.
        let database = database.filter(|_| why.is_some() || lacking.is_late);
        let is_backup = database == Some(DatabaseWord::Restored);
        let is_other_time = self.act_time(now) != now;
        let time = if is_other_time { now } else { self.act_time(now) };
        let part = (is_backup || !lost.is_empty()).then(|| {
            let first = lost.iter().copied().fold(lacking.common + 1, u64::min);
            LostPart { first, is_here: self.head.stops >= first, since: time }
        });
        let left_out = lacking.merge.left_out.clone();
        let mut in_doubt: Vec<_> = lacking.merge.calls.iter().cloned().collect();
        let listed = std::mem::take(&mut lacking.listed);
        let done_again = self.do_merge(now, lacking, is_backup.then_some(time))?;
        self.say_marks(now, rules)?;
        let mut done = self.done_for_numbers((was_closed && is_other_time).then_some(time))?;
        in_doubt.extend(self.still_to_come(now, made, &mut done)?);
        if let Some(part) = part {
            done.extend(self.can_be_held(&part)?);
        }
        self.do_acts(now, &done, Vec::new(), |change| change.cut_all_down(&done))?;
        let not_listed = unlisted(&self.keys, &read_lines(&self.db, "")?);
        let blank: Vec<_> =
            not_listed.iter().copied().filter(|number| !listed.contains(number)).collect();
        let act = json!({
            "act": "release", "by": by, "reason": reason, "closed": self.closed, "gave_up": lost,
            "done_again": done_again, "database": database,
            "detail": is_backup.then_some(LOST_SINCE), "left_out": left_out,
            "blank": blank,
        });
        self.change_at(now, |change| {
            if is_other_time {
                change.set_right(now)?;
            }
            change.new_epoch("release", None)?;
            if was_closed {
                // Without a good stop log nobody can tell whether the database is an older copy.
                let sql = "UPDATE epoch SET restored = ?1 WHERE id = ?2";
                change.db.execute(sql, params![change.now, change.head.epoch])?;
            }
            change.staff_act(&act, None, None)
        })?;
        // The new file cannot have an act that nobody can read. What said that one is blank can be
        // lost, or blank itself, or was not done again.
        blanks.extend(not_listed);
        if !blanks.is_empty() {
            let aged = [Act::Aged { blanks: blanks.clone() }];
            self.do_acts(now, &aged, Vec::new(), |_| Ok(()))?;
        }
        // The steps before that looked at them once more.
        self.unread.take();
        let lines = read_lines(&self.db, "")?;
        let checkpoint = self.signed_checkpoint()?;
        self.stop_log.replace(
            &self.keys.stops,
            &lines,
            &self.head.place(),
            Some(&checkpoint),
            now,
        )?;
        self.db.execute("UPDATE stop SET copied = 1 WHERE NOT copied", [])?;
        self.rewrite_again()?;
        (self.closed, self.is_behind) = (None, false);
        self.settle_all(now)?;
        self.rewrite_stops();
        self.say_format()?;
        Ok(Released { gave_up: lost, database, left_out, in_doubt, blank })
    }

    /// Refuses a release that finds two stories, unless staff said that they know what it does.
    fn say_stories(&self, merge: &merge::Merge, known: Option<&Stories>) -> Result<(), Refusal> {
        let stories = self.stories(merge)?;
        if stories != Stories::default() && known != Some(&stories) {
            let text = "this server and the stop log contradict each other. two_stories says \
                        about how many calls and people that is. After the release these calls \
                        are no for good, and on hold if their data is here. Whoever goes off file \
                        has to be put on file again. If you want that: stop the server, copy its \
                        database, start it, and send the same release with these numbers in \
                        two_stories";
            let refusal = Refusal::new(409, "two-stories", text);
            return Err(refusal.beside("Nothing was done", json!({"two_stories": stories})));
        }
        Ok(())
    }

    /// Does what only the stop log has, and what two stories come to, whole or not at all. Returns how
    /// many acts that were.
    fn do_merge(
        &mut self,
        now: u64,
        lacking: Lacking,
        restored: Option<u64>,
    ) -> Result<usize, Refusal> {
        let Lacking { merge, again, .. } = lacking;
        let merge::Merge {
            mut acts, torn, calls, mut marks, mut erased, mut noes, mut less, ..
        } = merge;
        acts.extend(restored.map(|time| Act::Restored { time }.into()));
        // An older copy can lack the file of a person who has no contact. So the acts say whose file is
        // unsure from now on.
        if acts.iter().any(|one| matches!(one.act, Act::Restored { .. })) {
            for person in self.persons()? {
                marks.entry(person_code(&self.keys, &person)).or_insert_with(Mark::unsure).unsure =
                    true;
            }
        }
        for code in &torn {
            let words =
                marks.get(code).map_or((false, false), |mark| (mark.objection, mark.unsure));
            let elsewhere = (
                erased.remove(code).unwrap_or_default(),
                noes.remove(code).unwrap_or_default(),
                less.remove(code).unwrap_or_default(),
            );
            acts.push(self.erase_torn(code, words, elsewhere, &acts)?.into());
        }
        // A call whose data is not here has nothing to look at, and nobody could end its hold.
        let is_gone = |one: &ToFile| match &one.act {
            // One from before 0.3.2 that only has the numbers of others says it by now.
            Act::Delete { session, gone: true, .. } => Some(session.clone()),
            _ => None,
        };
        let gone: HashSet<String> = acts.iter().filter_map(is_gone).collect();
        let sql = "SELECT EXISTS (SELECT 1 FROM session WHERE id = ?1 AND NOT removed)";
        for session in calls {
            let is_here = !gone.contains(&session)
                && self.db.query_row(sql, [&session], |row| row.get::<_, bool>(0))?;
            let held = is_here.then(|| self.act_time(now));
            acts.push(Act::InDoubt { session, held }.into());
        }
        acts.extend(marks.into_iter().map(|(person, mark)| Act::Mark { person, mark }.into()));
        if acts.is_empty() && again.is_empty() {
            return Ok(0);
        }
        self.file(now, &acts, &[], |change| {
            // The yes for less that did this is not in this copy.
            for one in &acts {
                change.keep_end(&one.act)?;
                change.cut_down(&one.act)?;
            }
            again.iter().try_for_each(|one| change.say_again(&one.handle, &one.place, &one.heard))
        })?;
        Ok(acts.len())
    }

    /// Whoever is on file and has a mark of this release hears it at once. If the process ends before
    /// that, the next release does it.
    fn say_marks(&mut self, now: u64, rules: &[String]) -> Result<(), Refusal> {
        let sql = "SELECT EXISTS (SELECT 1 FROM mark WHERE NOT said)";
        if !self.db.query_row(sql, [], |row| row.get(0))? {
            return Ok(());
        }
        let mut acts = Vec::new();
        for person in self.persons()? {
            let sql = "SELECT words FROM mark WHERE person = ?1 AND NOT said";
            let code = person_code(&self.keys, &person);
            let words: Option<String> =
                self.db.query_row(sql, [code], |row| row.get(0)).optional()?;
            if words.is_some()
                && let Some(mark) = self.any_mark_of(&person)?
            {
                acts.extend(self.acts_of_mark(&person, &mark, rules, now)?);
                acts.extend(self.lines_with_another(&person, &mark, now)?);
            }
        }
        self.doubt_lines_of_two(&mut acts, now);
        self.do_acts(now, &acts, Vec::new(), |change| {
            change.db.execute("UPDATE mark SET said = 1", [])?;
            Ok(())
        })?;
        Ok(())
    }

    /// All noes whose time says nothing or is still to come, now that staff say that the clock is right.
    fn settle_all(&mut self, now: u64) -> Result<(), Refusal> {
        if self.ready(now).is_err() {
            return Ok(());
        }
        let mut clocks = BTreeSet::new();
        each_no(&self.db, |_, heard| {
            clocks.extend(heard.wrong(now).map(ToOwned::to_owned));
            Ok(())
        })?;
        self.settle(now, clocks)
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
        serde_json::from_str(&self.signer.open(RECORD, signed)?).ok()
    }

    pub(crate) fn db(&self) -> &Connection {
        &self.db
    }

    /// What waits for the staff or for another disk.
    pub(crate) fn waiting_for_staff(&self) -> Result<Waiting, Error> {
        let unconfirmed = unconfirmed();
        let sql = format!(
            "SELECT count(*) FILTER (WHERE is_dispute), count(*) FILTER (WHERE NOT is_dispute),
                min(since), (SELECT count(*) FROM session WHERE deleted AND NOT removed),
                (SELECT count(*) FROM stop WHERE NOT copied)
                    + (SELECT count(*) FROM record WHERE NOT said_copied),
                (SELECT count(*) FROM recording WHERE {unconfirmed} AND recorder IS NOT NULL),
                (SELECT count(*) FROM recording WHERE {unconfirmed} AND recorder IS NULL)
            FROM {HOLDS}"
        );
        Ok(self.db.prepare_cached(&sql)?.query_row([], |row| {
            Ok(Waiting {
                disputes: row.get(0)?,
                holds: row.get(1)?,
                oldest: row.get(2)?,
                deletions: row.get(3)?,
                uncopied: row.get(4)?,
                unconfirmed: row.get(5)?,
                unrecorded: row.get(6)?,
            })
        })?)
    }

    /// Why and since when calls that are not here are on hold, as the stop log has it.
    pub(crate) fn why_held(&self) -> Result<HashMap<String, (HoldWord, Option<u64>)>, Error> {
        let mut found = HashMap::new();
        self.see_acts(|_, act| {
            if let Act::Hold { session, reason, since } = act
                && reason != HoldWord::CanBeLost
            {
                found.insert(session, (reason, since));
            }
            true
        })?;
        Ok(found)
    }

    /// Who put this conversation on hold for this reason at this time, and what they wrote: `by` and
    /// `note`. Nothing if nobody knows it: only the database has it, so a restore can have lost it.
    pub(crate) fn who_held(&self, session: &str, word: &str, since: u64) -> Result<Value, Error> {
        let sql = "SELECT a.act FROM staff_act a JOIN event e USING (seq)
            WHERE a.session = ?1 AND e.time = ?3 AND e.body ->> '$.event' = 'hold'
                AND e.body ->> '$.reason' = ?2 ORDER BY seq DESC LIMIT 1";
        let found =
            self.db.prepare_cached(sql)?.query_row(params![session, word, since], |row| row.get(0));
        self.staff_text(found.optional()?)
    }

    /// What staff found about a dispute, and who did and why: `by` and `reason`. `None` if it is
    /// open, or if its entry is gone.
    pub(crate) fn who_closed(&self, dispute: &str) -> Result<Option<(Value, Value)>, Error> {
        let sql =
            "SELECT e.body ->> '$.outcome', a.act FROM event e LEFT JOIN staff_act a USING (seq)
            WHERE coalesce(e.body ->> '$.decision', e.body ->> '$.dispute') = ?1
                AND e.body ->> '$.event' = 'dispute-closed' ORDER BY seq DESC LIMIT 1";
        let found = self.db.prepare_cached(sql)?.query_row([dispute], |row| {
            Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<Vec<u8>>>(1)?))
        });
        let Some((outcome, act)) = found.optional()? else { return Ok(None) };
        Ok(Some((json!(outcome), self.staff_text(act)?)))
    }

    /// What [`Change::staff_act`] has written.
    fn staff_text(&self, act: Option<Vec<u8>>) -> Result<Value, Error> {
        let Some(act) = act else { return Ok(Value::Null) };
        let text = unseal(&self.keys.fields, "staff", &act)?;
        serde_json::from_slice(&text).map_err(|error| Error::new(json_error::problem(&error)))
    }

    pub(crate) fn session(&self, id: &str) -> Result<Session, Refusal> {
        session(&self.db, id, self.is_test)
    }

    pub(crate) fn records(
        &self,
        session: &Session,
        purposes: Option<&[&str]>,
    ) -> Result<Vec<Filed>, Error> {
        let mut found = self.records_with_ended(session, purposes)?;
        found.retain(|one| !one.has_ended);
        Ok(found)
    }

    /// The same with each yes that a restore ended, which still says for how much.
    pub(crate) fn records_with_ended(
        &self,
        session: &Session,
        purposes: Option<&[&str]>,
    ) -> Result<Vec<Filed>, Error> {
        records(&self.db, &self.signer, session, purposes, self.is_test, false)
    }

    /// Whether anything here is about this person. After a restore that can be without their file.
    pub(crate) fn knows(&self, person: &str) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM person WHERE id = ?1)
            OR EXISTS (SELECT 1 FROM contact WHERE person = ?1)
            OR EXISTS (SELECT 1 FROM party WHERE person = ?1)
            OR EXISTS (SELECT 1 FROM record WHERE person = ?1)
            OR EXISTS (SELECT 1 FROM objection WHERE person = ?1)
            OR EXISTS (SELECT 1 FROM dispute WHERE person = ?1)";
        Ok(self.db.query_row(sql, [person], |row| row.get(0))?)
    }

    /// Whether what somebody agreed to in this call for all of their calls still holds at `now`.
    pub(crate) fn has_yes_for_all(
        &self,
        session: &Session,
        place: usize,
        now: u64,
    ) -> Result<bool, Error> {
        let person = session.parties.get(place).and_then(|line| line.person.as_deref());
        let records = self.records(session, None)?;
        let is_ended = |yes: &Filed| {
            records.iter().any(|no| {
                !is_yes(no.body.answer)
                    && no.seq >= yes.seq
                    && no.since == Some(0)
                    && no.about == yes.about
                    && no.body.purpose == yes.body.purpose
                    && (no.body.recipient.is_none() || no.body.recipient == yes.body.recipient)
            })
        };
        Ok(records.iter().any(|yes| {
            is_yes(yes.body.answer)
                && yes.about.session().is_none()
                && yes.about.person() == person
                && yes.origin.as_deref() == Some(&session.id)
                && yes.body.until.is_some_and(|until| until > now)
                && !is_ended(yes)
        }))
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
        // After a restore without a good stop log one can be lost, of all that was on file then. In a
        // call in doubt nobody can tell who objected.
        let sql = "SELECT EXISTS (SELECT 1 FROM objection WHERE overruled IS NULL
                AND (session = ?1 OR person IN (SELECT person FROM party WHERE session = ?1)))
            OR EXISTS (SELECT 1 FROM session WHERE id = ?1 AND (unsure OR doubt))
            OR EXISTS (SELECT 1 FROM party p WHERE p.session = ?1 AND (p.unsure
                OR EXISTS (SELECT 1 FROM person WHERE id = p.person AND unsure)
                OR EXISTS (SELECT 1 FROM party o JOIN session s ON s.id = o.session
                    WHERE o.person = p.person AND s.unsure)))";
        if self.db.query_row(sql, [session], |row| row.get(0))? {
            return Ok(true);
        }
        let sql = "SELECT person FROM party WHERE session = ?1 AND person IS NOT NULL
            AND person NOT IN (SELECT id FROM person)";
        let mut statement = self.db.prepare_cached(sql)?;
        for person in statement.query_map([session], |row| row.get::<_, String>(0))? {
            if self.any_mark_of(&person?)?.is_some_and(|mark| mark.unsure) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Checks the whole journal without a network. Returns what it found.
fn verify_journal(db: &Connection, key: &PublicKey, head: &Head) -> Result<Verified, Error> {
    let mut seen = Verified { key: key.id().to_owned(), ..Verified::default() };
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

    fn into_codes(self, keys: &StoreKeys) -> BTreeSet<String> {
        let Self { plain, mut codes } = self;
        codes.extend(plain.iter().map(|id| Self::code(keys, id)));
        codes
    }

    /// Only the codes, sealed.
    fn erased(keys: &StoreKeys, sealed: &[u8]) -> Result<Vec<u8>, Error> {
        let codes = Self::open(keys, sealed)?.into_codes(keys);
        seal(&keys.fields, "calls", json!(codes).to_string().as_bytes())
    }
}

/// Whether the dispute `x` is about the record `r`, whenever that was filed: about what is
/// there for its person, in all calls or in its own, about what its line agreed to or a person on
/// it, and about what lines agreed to that were taken for its person. A record of 0.3 does not say
/// on which line a person was asked, so it is one of each line that is taken for them.
const IS_ABOUT: &str = "(
    (r.person = x.person AND (x.session IS NULL OR x.session IN (r.session, r.origin)))
    OR (r.person IS NULL AND r.session = x.session AND r.party = x.party)
    OR (r.person IS NOT NULL AND x.person IS NULL AND x.session IN (r.session, r.origin)
        AND (r.line = x.party OR (r.line IS NULL AND EXISTS (
            SELECT 1 FROM party p
            WHERE p.session = x.session AND p.place = x.party AND p.person = r.person))))
    OR (r.person IS NULL AND (x.session IS NULL OR x.session = r.session) AND EXISTS (
        SELECT 1 FROM party p
        WHERE p.session = r.session AND p.place = r.party AND p.person = x.person))
)";

/// Whether the record `r` is from before the last restore, and its person has an open dispute about one
/// call that is from before it too, or not here. What that dispute reached can be lost, and then this must
/// not take its place. It keeps no data.
const CAN_STAND_FOR_LOST: &str = "(
    r.seq < (SELECT coalesce(max(since), 0) FROM epoch WHERE restored IS NOT 0)
    AND EXISTS (SELECT 1 FROM dispute x INDEXED BY dispute_open
        WHERE x.closed IS NULL AND x.session IS NOT NULL
            AND (r.person = x.person OR (r.person IS NULL AND EXISTS (
                SELECT 1 FROM party p
                WHERE p.session = r.session AND p.place = r.party AND p.person = x.person)))
            AND NOT EXISTS (SELECT 1 FROM session c WHERE c.id = x.session AND c.began > (
                SELECT restored FROM epoch WHERE restored IS NOT 0 ORDER BY since DESC LIMIT 1))))";

/// Whether the record `r` is from before the last restore, and its person got a line of the call `?1` that
/// had another name before. If the call is from before that restore too, this copy can lack what the line had
/// asked for less, and nothing would say so.
const CAN_LACK_LESS: &str =
    "(EXISTS (SELECT 1 FROM party p WHERE p.session = ?1 AND p.person = r.person AND p.lost)
    AND r.seq < (SELECT coalesce(max(since), 0) FROM epoch WHERE restored IS NOT 0)
    AND NOT EXISTS (SELECT 1 FROM session c WHERE c.id = ?1 AND c.began > (
        SELECT restored FROM epoch WHERE restored IS NOT 0 ORDER BY since DESC LIMIT 1)))";

/// The yeses for all calls in the dispute `?1` that were given in a call that is deleted. If it
/// was somebody else, nobody can say of these who gave them. So they are no yes any more, and still
/// limit the other ones.
pub(crate) const LOST_CALL: &str = "SELECT r.seq FROM record r
    JOIN disputed d ON d.record = r.seq JOIN event e ON e.seq = r.seq
    WHERE d.dispute = ?1 AND r.session IS NULL AND r.origin IS NULL
        AND e.body ->> '$.record.answer' = 'given'";

/// The code over whom a record is about, from when on it counts for all conversations, and on
/// which line it was asked.
fn subject(salt: &[u8], about: &About, since: Option<u64>, line: Option<usize>) -> String {
    // The members have a fixed order, so it is always the same text. It ends with its last
    // brace, so what follows is no part of it. Without a line it is the text of 0.3.
    let text = serde_json::to_vec(about).unwrap_or_default();
    let since = since.map(|time| time.to_string()).unwrap_or_default();
    let line = line.map(|line| format!("/{line}")).unwrap_or_default();
    base64url(&mac(salt, &[&text, since.as_bytes(), line.as_bytes()]))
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

/// The noes that were said again, those that `which` finds.
fn read_again(db: &Connection, which: &str) -> Result<Vec<Again>, Error> {
    let sql = format!("SELECT handle, said FROM record WHERE {which} ORDER BY seq");
    let mut statement = db.prepare_cached(&sql)?;
    let mut rows = statement.query([])?;
    let mut again = Vec::new();
    while let Some(row) = rows.next()? {
        let handle: String = row.get(0)?;
        let heard = heard_of(db, &handle)?.unwrap_or_default().to_log();
        again.push(Again { handle, place: Place::of(db, row.get(1)?)?, heard });
    }
    Ok(again)
}

/// When a no was said, if it is here.
fn heard_of(db: &Connection, handle: &str) -> Result<Option<Hearings>, Error> {
    let sql = "SELECT r.heard, coalesce(e.body ->> '$.record.time', e.time)
        FROM record r JOIN event e USING (seq) WHERE r.handle = ?1";
    let found = db.prepare_cached(sql)?.query_row([handle], |row| Ok((row.get(0)?, row.get(1)?)));
    found.optional()?.map(|(heard, time)| read_heard(heard, time)).transpose()
}

/// Calls `take` with each no and when it was said.
fn each_no(
    db: &Connection,
    mut take: impl FnMut(&str, Hearings) -> Result<(), Error>,
) -> Result<(), Error> {
    let sql = "SELECT r.handle, r.heard, coalesce(e.body ->> '$.record.time', e.time)
        FROM record r JOIN event e USING (seq) WHERE e.body ->> '$.record.answer' != 'given'";
    let mut statement = db.prepare(sql)?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        take(&row.get::<_, String>(0)?, read_heard(row.get(1)?, row.get(2)?)?)?;
    }
    Ok(())
}

fn line(row: &rusqlite::Row<'_>) -> rusqlite::Result<Line> {
    Ok(Line { number: row.get(0)?, act: row.get(1)?, hash: row.get(2)?, mac: row.get(3)? })
}

/// Leaves out what counts for nothing: a signed number whose token came in two calls,
/// and one of an emulation if the server runs without it.
fn keep_good(db: &Connection, proofs: &mut Vec<Proof>, is_test: bool) -> Result<(), Error> {
    let mut failure = None;
    proofs.retain(|proof| {
        let Proof::SignedNumber { token, test, .. } = proof else { return true };
        let sql = "SELECT replayed FROM token WHERE value = ?1";
        let replayed = db
            .prepare_cached(sql)
            .and_then(|mut statement| statement.query_row([token], |row| row.get::<_, bool>(0)))
            .optional();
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
    let sql =
        "SELECT began, ended, deleted, aged, removed, doubt, old * (SELECT old_until FROM head)
        FROM session WHERE id = ?1";
    let found = db.prepare_cached(sql)?.query_row([id], |row| {
        let flags = (row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?);
        Ok((row.get(0)?, row.get(1)?, flags, row.get(6)?))
    });
    let Some((began, ended, (deleted, aged, removed, doubt), old_until)) = found.optional()? else {
        return Err(unknown_session());
    };
    let sql = "SELECT place, kind, joined, child, person, number, link, test,
            EXISTS (SELECT 1 FROM dispute x INDEXED BY dispute_open WHERE x.closed IS NULL
                AND ((x.session = party.session AND x.party = party.place)
                    OR (x.person = party.person
                        AND (x.session IS NULL OR x.session = party.session)))), left_at,
            left_said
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
            left: row.get::<_, Option<u64>>(9)?.filter(|_| place < MAX_PARTIES),
            left_said: row.get::<_, Option<u64>>(10)?.filter(|_| place < MAX_PARTIES),
            child: row.get(3)?,
            disputed: row.get(8)?,
            person: row.get(4)?,
            number: row.get(5)?,
            link,
        });
    }
    Ok(Session {
        id: id.to_owned(),
        began,
        ended,
        deleted,
        doubt,
        aged,
        removed,
        old_until,
        parties,
    })
}

/// The records about a conversation and the persons in it, for these purposes or all. Each
/// signature is checked: one that was changed in the database is an error, and so no
/// answer is a yes. `in_doubt` it is a no instead.
fn records(
    db: &Connection,
    key: &Signer,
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
                WHERE x.closed IS NULL AND {IS_ABOUT})
                OR {CAN_STAND_FOR_LOST}, r.since, r.line, r.void, r.purpose, e.time,
            r.said, r.ends_for, r.heard, r.old, r.origin, {CAN_LACK_LESS}
        FROM record r JOIN event e USING (seq)
        WHERE (?2 IS NULL OR r.purpose IN (SELECT value FROM json_each(?2)))
            AND ((r.session = ?1 AND r.person IS NULL)
                OR r.person IN (SELECT value FROM json_each(?3))
                OR (r.origin = ?1 AND r.void))
        ORDER BY r.seq"
    );
    let persons = json!(persons).to_string();
    let words = purposes.map(|purposes| json!(purposes).to_string());
    let mut statement = db.prepare_cached(&sql)?;
    let mut rows = statement.query(params![session.id, words, persons])?;
    let mut found: Vec<Filed> = Vec::new();
    // What does not count is not found, but the one whose place it took does not count again when
    // a later one took its own.
    let mut left_out: Vec<(String, Option<u64>)> = Vec::new();
    while let Some(row) = rows.next()? {
        let handle: String = row.get(6)?;
        let about = about_of(row.get(1)?, row.get(2)?, row.get(3)?)?;
        let (salt, signed): (Vec<u8>, Option<String>) = (row.get(4)?, row.get(5)?);
        let (since, line) = (row.get(8)?, row.get(9)?);
        let body = signed
            .and_then(|signed| key.open(RECORD, &signed))
            .and_then(|text| serde_json::from_str::<Body>(&text).ok())
            .filter(|body| {
                body.handle == handle && body.subject == subject(&salt, &about, since, line)
            });
        let mut body = match body {
            Some(body) => body,
            None if in_doubt => {
                let what = Refused { handle, purpose: row.get(11)?, recipient: None };
                Body::no(what, AnswerWord::Withdrawn, row.get(12)?, "unknown".to_owned())
            }
            None => {
                return Err(Error::new(format!("record {handle} was changed in the database")));
            }
        };
        let replaces = body.replaces.as_ref().and_then(|name| replaced(name, &found, &left_out));
        // An emulation says nothing about anybody. Its no does no harm.
        let is_cut_down = row.get::<_, Option<u64>>(14)?.is_some_and(|from| session.began >= from);
        let is_void: bool = row.get(10)?;
        let can_lack_less = is_yes(body.answer) && row.get(18)?;
        let has_ended = is_void || is_cut_down || can_lack_less;
        let is_emulated = body.test && is_yes(body.answer) && !is_test;
        if has_ended || is_emulated {
            left_out.push((body.handle.clone(), replaces));
        }
        // It was somebody else, who said it on this line all the same. So the line keeps for how much.
        let origin: Option<String> = row.get(17)?;
        let of_line = line.filter(|_| origin.as_ref() == Some(&session.id));
        let about = match of_line.filter(|_| is_void) {
            Some(party) => About::Participant { session: session.id.clone(), party },
            None => about,
        };
        if is_emulated || (is_void && of_line.is_none()) {
            continue;
        }
        keep_good(db, &mut body.evidence, is_test)?;
        let since = since.or(body.since);
        // For all calls it does not matter where it was asked.
        let line = line.filter(|_| about.session().is_some());
        let (seq, disputed) = (row.get(0)?, row.get(7)?);
        // A no counts from when it was last said.
        let seq = if is_yes(body.answer) {
            seq
        } else {
            body.stands_at.unwrap_or(seq).max(row.get::<_, Option<u64>>(13)?.unwrap_or_default())
        };
        let old = row.get(16)?;
        if let Some(replaced) = replaces.filter(|_| old && is_yes(body.answer) && !has_ended) {
            // It counted nowhere any more before the update, and an update allows nothing.
            found.retain(|one| one.seq != replaced);
        }
        let hearings = match row.get(15)? {
            None if is_yes(body.answer) => Hearings::default(),
            heard => read_heard(heard, body.time)?,
        };
        let heard = hearings.told();
        found.push(Filed {
            seq,
            about,
            body,
            since,
            line,
            replaces,
            limits_until: None,
            has_ended,
            disputed,
            heard,
            hearings,
            origin,
            old,
        });
    }
    // A yes to what is asked for would also end a no to a source of that.
    lift(&mut found, session, purposes.and_then(<[_]>::first).copied());
    limit(db, &mut found, session)?;
    Ok(found)
}

/// The number of the yes with this name. One that counts no more gives its own place to the next one.
fn replaced(name: &str, found: &[Filed], left_out: &[(String, Option<u64>)]) -> Option<u64> {
    let is_it = |one: &&Filed| one.body.handle == name && !one.has_ended;
    let there = found.iter().find(is_it).map(|one| one.seq);
    there.or_else(|| left_out.iter().find(|one| one.0 == name)?.1)
}

/// Whether what is said for one recipient is about the other one: without a name it is for all.
fn meets(one: &Body, other: &Body) -> bool {
    one.recipient.is_none() || other.recipient.is_none() || one.recipient == other.recipient
}

/// A yes for less limits each one that was not surely said after it, also if that came later.
/// One for all calls that a member of staff said without a login says nothing of other calls, as their
/// no from there.
fn limit(db: &Connection, found: &mut [Filed], session: &Session) -> Result<(), Error> {
    let is_limited = |less: &Filed, yes: &&Filed| {
        yes.seq > less.seq
            && is_yes(yes.body.answer)
            && !yes.has_ended
            && yes.body.purpose == less.body.purpose
            && meets(&less.body, &yes.body)
            && less.is_near(yes, session)
            && !yes.is_said_after(less)
    };
    let last = |less: &Filed| {
        let seqs = found.iter().filter(|yes| is_limited(less, yes)).map(|yes| yes.seq);
        seqs.max().filter(|_| is_yes(less.body.answer))
    };
    let limits: Vec<_> = found.iter().map(last).collect();
    for (one, limits_until) in found.iter_mut().zip(limits) {
        let is_from_elsewhere = is_yes(one.body.answer)
            && one.about.session().is_none()
            && one.origin.as_ref() != Some(&session.id)
            && !one.body.evidence.contains(&Proof::StaffLogin);
        one.limits_until = match one.about.person().filter(|_| is_from_elsewhere) {
            Some(person) if is_staff(db, person)? => Some(0),
            _ => limits_until.max(one.limits_until),
        };
    }
    Ok(())
}

/// Whether this is a member of staff.
pub(crate) fn is_staff(db: &Connection, person: &str) -> Result<bool, Error> {
    let sql = "SELECT staff FROM person WHERE id = ?1";
    let is_staff = db.prepare_cached(sql)?.query_row([person], |row| row.get(0)).optional()?;
    Ok(is_staff.unwrap_or(false))
}

/// What was said before a no does not end it, also if it came later. Who is on a line can be known
/// after both.
///
/// The no gets the number of the last yes of which that is not sure. Each yes to the same purpose that
/// has a lower number, and was not surely said before the no, says for how much up to there.
fn lift(found: &mut [Filed], session: &Session, asked: Option<&str>) {
    let is_about = |no: &Filed, yes: &Filed| {
        is_yes(yes.body.answer)
            && !yes.has_ended
            && meets(&no.body, &yes.body)
            && no.is_near(yes, session)
    };
    let mut lifted = Vec::new();
    for (at, no) in found.iter().enumerate().filter(|(_, no)| !is_yes(no.body.answer)) {
        let is_same = |yes: &Filed| yes.body.purpose == no.body.purpose;
        let ends = |yes: &Filed| is_same(yes) || asked.is_some_and(|it| yes.body.purpose == it);
        let yeses = || found.iter().enumerate().filter(|(_, yes)| is_about(no, yes));
        let unsure = yeses().filter(|(_, yes)| ends(yes) && !yes.is_said_after(no));
        let last = unsure.map(|(_, yes)| yes.seq).fold(no.seq, u64::max);
        let is_limit = |yes: &Filed| is_same(yes) && yes.seq < last && !yes.is_said_before(no);
        let limits = yeses().filter(|(_, yes)| is_limit(yes)).map(|(at, _)| at);
        lifted.push((at, last, limits.collect::<Vec<_>>()));
    }
    for (at, last, limits) in lifted {
        found[at].seq = last;
        for yes in limits {
            found[yes].limits_until = found[yes].limits_until.max(Some(last));
        }
    }
}

/// Without a text it is a no from before the update, which was said at the `time` of its record.
fn read_heard(text: Option<String>, time: u64) -> Result<Hearings, Error> {
    text.map_or_else(
        || Ok(Hearings::old(time)),
        |text| serde_json::from_str(&text).map_err(|error| Error::new(json_error::problem(&error))),
    )
}

impl Change<'_> {
    pub(crate) fn records(
        &self,
        session: &Session,
        purposes: Option<&[&str]>,
    ) -> Result<Vec<Filed>, Error> {
        let mut found = records(&self.db, self.signer, session, purposes, self.is_test, false)?;
        found.retain(|one| !one.has_ended);
        Ok(found)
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
        let sql = "INSERT INTO epoch (id, since, restored) VALUES (?1, ?2, ?3)";
        let restored = if replayed.is_some() { None } else { Some(0) };
        self.db.execute(sql, params![self.head.epoch, self.head.seq + 1, restored])?;
        let text = json!({"epoch": self.head.epoch, "why": why, "replayed": replayed});
        self.event("epoch", &text)?;
        // Whoever records is to ask at once.
        self.touch_all()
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
        let Filing { about, since, origin, line, mut body } = filing;
        let salt: [u8; 32] = random()?;
        body.subject = subject(&salt, &about, since, line);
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
                since, line)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)";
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
                since,
                line
            ],
        )?;
        if is_yes(body.answer) {
            self.last_yes = seq;
        }
        // Whoever looks at an open dispute sees it too.
        let sql = format!(
            "INSERT INTO disputed (dispute, record) SELECT x.id, r.seq FROM record r, dispute x
                WHERE r.seq = ?1 AND x.closed IS NULL AND {IS_ABOUT}"
        );
        self.db.prepare_cached(&sql)?.execute([seq])?;
        self.touch(about.session(), about.person())
    }

    /// The same for each conversation.
    fn touch_all(&self) -> Result<(), Refusal> {
        self.db.execute("UPDATE session SET changed = ?1", [self.head.seq])?;
        let sql = format!("UPDATE recording SET number = ?1 WHERE {WAITS}");
        self.db.execute(&sql, [self.head.seq])?;
        Ok(())
    }

    /// Marks the conversations that a change can concern, so that whoever records them
    /// asks at once.
    pub(crate) fn touch(&self, session: Option<&str>, person: Option<&str>) -> Result<(), Refusal> {
        if self.head.seq == self.first {
            let early = (session.map(ToOwned::to_owned), person.map(ToOwned::to_owned));
            self.early.borrow_mut().push(early);
        }
        let sql = "UPDATE session SET changed = ?1 WHERE id = ?2
            OR id IN (SELECT session FROM party WHERE person = ?3)";
        self.db.prepare_cached(sql)?.execute(params![self.head.seq, session, person])?;
        // What waits for a recorder has the same number.
        let sql = format!(
            "UPDATE recording SET number = ?1 WHERE {WAITS}
                AND (session = ?2 OR session IN (SELECT session FROM party WHERE person = ?3))"
        );
        self.db.prepare_cached(&sql)?.execute(params![self.head.seq, session, person])?;
        Ok(())
    }

    /// Gives each call a number that no reader of the list has seen.
    fn touch_late(&mut self) -> Result<(), Refusal> {
        let early = self.early.take();
        if early.is_empty() {
            return Ok(());
        }
        if self.head.seq == self.first {
            self.event("changed", &json!({}))?;
        }
        early.iter().try_for_each(|(call, person)| self.touch(call.as_deref(), person.as_deref()))
    }

    fn cut_all_down(&mut self, acts: &[Act]) -> Result<(), Refusal> {
        acts.iter().try_for_each(|act| self.end_for_more(act))
    }

    /// A no is as late now as this place. If that is none of this journal, it was said after the
    /// copy that this database is, or in another journal, and is later than all that is here: that
    /// can end a later yes of the copy, because nobody can tell which came first. It changes no
    /// answer until it is said who is on a line, and that is a change of its own.
    fn say_again(&self, handle: &str, place: &Place, heard: &Hearings) -> Result<(), Refusal> {
        let number = place.find(&self.db)?.unwrap_or(self.head.seq);
        self.add_heard(handle, heard)?;
        let sql = "UPDATE record SET said = max(coalesce(said, 0), ?2), said_copied = 1
            WHERE handle = ?1";
        if self.db.prepare_cached(sql)?.execute(params![handle, number])? == 0 {
            self.say_elsewhere(handle, place, heard)?;
        }
        Ok(())
    }

    fn say_elsewhere(&self, handle: &str, place: &Place, heard: &Hearings) -> Result<(), Refusal> {
        let mut all = self.elsewhere(handle)?.map(|(_, heard)| heard).unwrap_or_default();
        all.add(heard);
        let sql = "INSERT INTO said_elsewhere (handle, place, heard) VALUES (?1, ?2, ?3)
            ON CONFLICT (handle) DO UPDATE SET place = excluded.place, heard = excluded.heard";
        self.db.execute(sql, params![handle, place.to_text(), json!(all.to_log()).to_string()])?;
        Ok(())
    }

    /// Where a no was said again that was not here then, and when.
    fn elsewhere(&self, handle: &str) -> Result<Option<(Place, Hearings)>, Error> {
        let sql = "SELECT place, heard FROM said_elsewhere WHERE handle = ?1";
        let mut statement = self.db.prepare_cached(sql)?;
        let found = statement.query_row([handle], |row| Ok((row.get(0)?, row.get(1)?)));
        let found = found.optional()?;
        found.map(|(place, heard)| Ok((place, read_heard(Some(heard), 0)?))).transpose()
    }

    /// A no is said again now.
    pub(crate) fn hear(&self, handle: &str, now: &Hearings) -> Result<(), Refusal> {
        let Some(mut all) = heard_of(&self.db, handle)? else { return Ok(()) };
        all.hear(now);
        self.write_no(handle, all)
    }

    /// Another copy knows these times of a no, which can be here.
    fn add_heard(&self, handle: &str, heard: &Hearings) -> Result<(), Refusal> {
        let Some(mut all) = heard_of(&self.db, handle)? else { return Ok(()) };
        all.add(heard);
        self.write_no(handle, all)
    }

    /// The times of a no, with what is known of each clock by now.
    fn write_no(&self, handle: &str, mut heard: Hearings) -> Result<(), Refusal> {
        let sql = "SELECT id, before FROM clock WHERE id IN (SELECT value FROM json_each(?1))";
        let mut statement = self.db.prepare_cached(sql)?;
        let clocks = json!(heard.clocks().collect::<Vec<_>>()).to_string();
        let mut rows = statement.query([clocks])?;
        while let Some(row) = rows.next()? {
            heard.settle(&row.get::<_, String>(0)?, row.get(1)?);
        }
        self.write_heard(handle, &heard)
    }

    /// When a yes or a no was said.
    pub(crate) fn write_heard(&self, handle: &str, heard: &Hearings) -> Result<(), Refusal> {
        let sql = "UPDATE record SET heard = ?2 WHERE handle = ?1";
        self.db.prepare_cached(sql)?.execute(params![handle, json!(heard).to_string()])?;
        Ok(())
    }

    /// What was heard by these clocks was said before this time.
    fn settle(&self, time: u64, clocks: &[String]) -> Result<(), Refusal> {
        let sql = "INSERT INTO clock (id, before) VALUES (?1, ?2)
            ON CONFLICT (id) DO UPDATE SET before = min(before, excluded.before)";
        for clock in clocks {
            self.db.prepare_cached(sql)?.execute(params![clock, time])?;
        }
        let mut noes = Vec::new();
        each_no(&self.db, |handle, heard| {
            if heard.clocks().any(|clock| clocks.iter().any(|one| one == clock)) {
                noes.push((handle.to_owned(), heard));
            }
            Ok(())
        })?;
        noes.into_iter().try_for_each(|(handle, heard)| self.write_no(&handle, heard))
    }

    /// Staff say that it is `now`, and the last entry has a later time.
    fn set_right(&mut self, now: u64) -> Result<(), Refusal> {
        self.now = now;
        for sql in [
            // Every restore was before this, whatever the clock said then.
            "UPDATE epoch SET restored = ?1 WHERE restored > ?1",
            // Whoever was asked is asked again.
            "UPDATE asked SET time = ?1, state = iif(state = 'waiting', 'failed', state)
                WHERE time > ?1",
            // Another call with the same Call-ID, and a yes for all calls that is said in this one.
            "UPDATE session SET began = ?1 WHERE began > ?1",
            "UPDATE contact SET confirmed = ?1 WHERE confirmed > ?1",
        ] {
            self.db.execute(sql, [now])?;
        }
        Ok(())
    }

    /// Whatever this database allowed ends, because nobody knows what was taken back since.
    fn end_all(&mut self) -> Result<(), Refusal> {
        for sql in [
            "UPDATE record SET ends_for = 0 WHERE seq IN (SELECT seq FROM event
                WHERE body ->> '$.record.answer' = 'given')",
            "UPDATE session SET unsure = 1",
            "UPDATE person SET unsure = 1",
            "UPDATE contact SET unsure = 1",
            "UPDATE asked SET state = 'failed' WHERE state = 'waiting'",
            // What a contact showed of a line. The name on it stays, and with it each no.
            "UPDATE party SET link = '[]', signed = NULL",
        ] {
            self.db.execute(sql, [])?;
        }
        // Whoever has no file here gets one that is as unsure.
        let without_file: Vec<String> = {
            let sql =
                "SELECT person FROM (SELECT person FROM contact UNION SELECT person FROM party
                    UNION SELECT person FROM record UNION SELECT person FROM objection
                    UNION SELECT person FROM dispute)
                WHERE person IS NOT NULL AND person NOT IN (SELECT id FROM person)";
            let mut statement = self.db.prepare(sql)?;
            statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?
        };
        for person in without_file {
            self.mark(&person_code(self.keys, &person), &Mark::unsure())?;
        }
        self.event("restored", &json!({}))?;
        self.touch_all()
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

    /// Whether the data of this call is here. Of one that was removed only the name is.
    fn has_data_of(&self, id: &str) -> Result<bool, Refusal> {
        self.exists("SELECT 1 FROM session WHERE id = ?1 AND NOT removed", id)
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
                place,
                all,
                heard,
                said,
            } => {
                let (handle, purpose) = (handle.clone(), purpose.clone());
                let what = Refused { handle, purpose, recipient: recipient.clone() };
                let mut body = Body::no(what, *answer, said.unwrap_or(*time), by.clone());
                (body.prompt, body.answer_id) = (prompt.clone(), answer_id.clone());
                body.all = *all == Some(true);
                // Without a place in this journal it is later than all that is here.
                if let Some(place) = place {
                    body.stands_at = place.find(&self.db)?;
                }
                let name = body.handle.clone();
                let heard = heard.clone().unwrap_or_else(|| Hearings::old(body.time));
                self.file_no(about.clone(), body, &heard)?;
                if all.is_none() {
                    let sql = "UPDATE record SET old = 1 WHERE handle = ?1";
                    self.db.execute(sql, [&name])?;
                }
                Ok(())
            }
            Act::Objection { id, time, about } => self.object(id, *time, about),
            Act::Dispute { id, time, person, session, party, refused, lines, heard, through } => {
                // After an erasure it is there without its person, and a release says it again.
                let sql = "SELECT person IS NOT NULL OR ?2 IS NULL FROM dispute WHERE id = ?1";
                let stands = self.db.query_row(sql, params![id, person], |row| row.get(0));
                if stands.optional()? == Some(true) {
                    // An earlier time comes with a clock that was set right.
                    let sql = "UPDATE dispute SET time = min(time, ?2) WHERE id = ?1";
                    self.db.execute(sql, params![id, time])?;
                    return Ok(());
                }
                let is_deleted = "SELECT 1 FROM session WHERE id = ?1 AND deleted";
                if let (Some(person), Some(session)) = (person, session)
                    && !self.exists(is_deleted, session)?
                {
                    let heard = heard.clone().unwrap_or_else(|| Hearings::old(*time));
                    for one in refused {
                        let (person, session) = (person.clone(), Some(session.clone()));
                        let about = About::Person { person, session };
                        let by = "contact".to_owned();
                        let mut body = Body::no(one.clone(), AnswerWord::Refused, *time, by);
                        body.answer_id = Some(id.clone());
                        self.file_no(about, body, &heard)?;
                    }
                }
                self.dispute(id, *time, person.as_deref(), session.as_deref(), *party, lines)?;
                if let Some((session, party)) = through {
                    let sql = "UPDATE dispute SET through = ?2, through_party = ?3 WHERE id = ?1";
                    self.db.execute(sql, params![id, session, party])?;
                }
                Ok(())
            }
            Act::DisputeClosed { id, time, outcome, calls, person, lines, ends_mark } => {
                let calls = (&calls[..], lines.as_deref());
                self.close_dispute(id, *time, *outcome, calls, person.as_deref())?;
                ends_mark.as_deref().map_or(Ok(()), |code| self.end_marked_dispute(code))
            }
            Act::Delete { session, blanks, gone, recorder } => {
                self.blank_stops(blanks)?;
                let gone = *gone || !blanks.is_empty();
                let recorder = recorder
                    .clone()
                    .map_or_else(|| self.recorder_of(session), |it| Ok(Some(it)))?;
                if self.has_session(session)? {
                    self.delete(session, gone)?;
                } else if gone {
                    self.remove_closed_disputes(session)?;
                }
                self.await_deletion(session, recorder.as_deref())
            }
            Act::RecordingRemoved { session, time, what, place } => {
                self.recording_removed((session, *time), *what, place)
            }
            Act::Hold { session, reason: HoldWord::CanBeLost, since } => {
                self.can_be_lost(session, Some(since.unwrap_or(self.now)))
            }
            Act::Hold { session, reason, since } => {
                self.hold(session, Some((*reason, since.unwrap_or(self.now))))
            }
            Act::HoldEnded { session, reason: Some(HoldWord::CanBeLost) } => {
                self.can_be_lost(session, None)
            }
            Act::HoldEnded { session, .. } => self.hold(session, None),
            Act::InDoubt { session, held } => {
                // Of one whose data is gone there is nothing to hold.
                if held.is_some() {
                    self.hold_recording(session, TWO_STORIES, true)?;
                }
                let sql = "UPDATE session SET doubt = 1,
                    stories = iif(removed, NULL, coalesce(stories, ?2)) WHERE id = ?1";
                self.db.execute(sql, params![session, held])?;
                self.event("in-doubt", &json!({}))?;
                self.touch(Some(session), None)
            }
            Act::StoriesEnded { session } => {
                self.db.execute("UPDATE session SET stories = NULL WHERE id = ?1", [session])?;
                self.event("hold-ended", &json!({"reason": "two-stories"}))?;
                self.hold_recording(session, TWO_STORIES, false)?;
                self.touch(Some(session), None)
            }
            Act::Mark { person, mark } => self.mark(person, mark),
            Act::Aged { blanks } => self.blank_stops(blanks),
            Act::Erase { person, keep, blanks, lines, noes, calls, objects, less, unsure } => {
                self.blank_stops(blanks)?;
                self.forget_lines(person, None)?;
                let sql = "UPDATE mark SET words = json_remove(words, '$.less') WHERE person = ?1";
                self.db.execute(sql, [person])?;
                // If only an act that is blank now would have named the person here, the code can
                // stand for the name as long as this takes.
                let id = self.find_person(person)?;
                let sql = "SELECT 1 FROM person WHERE id = ?1 AND unsure";
                if *unsure || self.exists(sql, id.as_ref().unwrap_or(person))? {
                    self.mark(person, &Mark::unsure())?;
                }
                if id.is_none() && lines.is_empty() && calls.is_empty() {
                    return Ok(());
                }
                let id = id.unwrap_or_else(|| person.clone());
                // A copy from before one of the lines got the name does here what was done there.
                self.name_lines(&id, lines.iter().map(|(call, line)| (call.as_str(), *line)))?;
                for TheirCall { session, lines, .. } in calls {
                    self.name_lines(&id, lines.iter().map(|line| (session.as_str(), *line)))?;
                }
                less.iter().try_for_each(|act| self.end_by_erased(act, &id))?;
                self.keep_noes(&id, noes, *objects)?;
                self.keep_unsure(&id, person)?;
                self.erase(&id, *keep)?;
                for (session, place) in lines {
                    self.await_erasure(session, &[*place], None)?;
                }
                for TheirCall { session, lines, recorder } in calls {
                    self.await_erasure(session, lines, recorder.as_deref())?;
                }
                Ok(())
            }
            Act::ContactAdded { id, person, kind, search, time } => {
                // The one who adds it stores its value too. After a restore that is
                // lost, and what is left is that somebody has this number.
                let sql = "INSERT OR IGNORE INTO contact
                    (id, person, kind, search, since, confirmed, stopped)
                    VALUES (?1, ?2, ?3, ?4, ?5, 0,
                        EXISTS (SELECT 1 FROM contact WHERE search = ?4 AND stopped))";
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
            Act::ContactStopped { id, .. } => {
                // It holds for the number, whoever has it.
                let sql = "UPDATE contact SET stopped = 1
                    WHERE search = (SELECT search FROM contact WHERE id = ?1)";
                self.db.execute(sql, [id])?;
                let sql = "UPDATE asked SET state = 'stopped' WHERE state = 'waiting'
                    AND contact IN (SELECT id FROM contact
                        WHERE search = (SELECT search FROM contact WHERE id = ?1))";
                self.db.execute(sql, [id])?;
                self.event("contact-stopped", &json!({}))?;
                Ok(())
            }
            Act::ContactStarted { id, .. } => {
                // So does this: an older copy can have one that this one's database had removed.
                let sql = "UPDATE contact SET stopped = 0
                    WHERE search = (SELECT search FROM contact WHERE id = ?1)";
                self.db.execute(sql, [id])?;
                self.event("contact-started", &json!({}))?;
                Ok(())
            }
            Act::NoStaff { person } => {
                self.db.execute("UPDATE person SET staff = 0 WHERE id = ?1", [person])?;
                self.event("no-staff", &json!({}))?;
                self.touch(None, Some(person))
            }
            Act::Joined { session, party, kind, time } => {
                if !self.has_data_of(session)? {
                    return Ok(());
                }
                let sql = "INSERT OR IGNORE INTO party (session, place, kind, joined)
                    VALUES (?1, ?2, ?3, ?4)";
                self.db.execute(sql, params![session, party, word(kind), time])?;
                self.event("joined", &json!({"kind": kind}))?;
                self.touch(Some(session), None)
            }
            // Nothing is filed beside this one, and the calls of now have noes of their own.
            Act::CutDown {
                about: About::Person { session: None, .. },
                why: LessWord::Refused,
                ..
            } => self.end_for_more(act),
            // The yes itself is filed beside it. Only a restore can lose that one. What came from a
            // number is done by the release.
            Act::CutDown { .. } | Act::FromNumber { .. } => Ok(()),
            Act::Left { session, party, time, said } => {
                let sql = "UPDATE party SET left_at = ?3, left_said = ?4
                    WHERE session = ?1 AND place = ?2 AND left_at IS NULL";
                if self.db.execute(sql, params![session, party, time, said])? == 0 {
                    return Ok(());
                }
                self.event("left", &json!({}))?;
                self.touch(Some(session), None)
            }
            Act::Child { session, party } => {
                let sql = "UPDATE party SET child = 1 WHERE session = ?1 AND place = ?2";
                self.db.execute(sql, params![session, party])?;
                self.event("child", &json!({}))?;
                self.touch(Some(session), None)
            }
            Act::Replayed { token } => self.replayed(token),
            Act::Format { version } | Act::NewFormat { version } => {
                self.db.execute("UPDATE head SET format = ?1", [version])?;
                Ok(())
            }
            Act::Restored { .. } => self.end_all(),
            Act::Settled { time, clocks } => self.settle(*time, clocks),
            Act::TakenFor { session, party, person, .. } => {
                // After a restore the file of this person can be missing. What they said no to is
                // in later acts, and has to find the line.
                // What showed that it was somebody else's line shows nothing about this one.
                let sql = "UPDATE party SET person = ?3, link = '[]'
                    WHERE session = ?1 AND place = ?2 AND person IS NULL";
                self.db.execute(sql, params![session, party, person])?;
                let code = person_code(self.keys, person);
                self.forget_lines(&code, Some((session, *party)))?;
                self.end_for_name((session, *party), person, &code)?;
                self.touch(Some(session), None)
            }
        }
    }

    /// The lines that wait for whoever has this code: one that has the name now, or all of somebody who
    /// is erased.
    fn forget_lines(&self, code: &str, line: Option<(&str, usize)>) -> Result<(), Refusal> {
        let sql = "SELECT words FROM mark WHERE person = ?1";
        let words: Option<String> = self.db.query_row(sql, [code], |row| row.get(0)).optional()?;
        let Some(words) = words else { return Ok(()) };
        let mut mark: Mark = serde_json::from_str(&words)
            .map_err(|error| Error::new(json_error::problem(&error)))?;
        let count = mark.lines.len();
        mark.lines.retain(|(session, place)| {
            line.is_some_and(|(call, party)| session != call || *place != party)
        });
        if mark.lines.len() < count {
            let sql = "UPDATE mark SET words = ?2 WHERE person = ?1";
            self.db.execute(sql, params![code, json!(mark).to_string()])?;
        }
        Ok(())
    }

    /// Staff closed the last dispute about all that whoever has this code said, so none opens when they
    /// are on file again. One that is open here alone is a row of its own, and stays.
    fn end_marked_dispute(&self, code: &str) -> Result<(), Refusal> {
        let sql = "UPDATE mark SET words = json_remove(words, '$.dispute') WHERE person = ?1";
        self.db.execute(sql, [code])?;
        Ok(())
    }

    /// Adds what waits for whoever has this code. One that is there keeps its words.
    pub(super) fn mark(&mut self, code: &str, new: &Mark) -> Result<(), Refusal> {
        let sql = "SELECT words FROM mark WHERE person = ?1";
        let words: Option<String> = self.db.query_row(sql, [code], |row| row.get(0)).optional()?;
        let known: Option<Mark> = words
            .map(|words| serde_json::from_str(&words))
            .transpose()
            .map_err(|error| Error::new(json_error::problem(&error)))?;
        let mut mark = known.unwrap_or_else(|| new.clone());
        mark.add(new);
        // In a stop log it comes from a release that has ended, with all that it said. What has nothing
        // to say leaves that as it is.
        let is_silent = new.name_only && new.lines.is_empty();
        let sql = "INSERT INTO mark (person, words, said) VALUES (?1, ?2, ?3 OR ?4)
            ON CONFLICT (person) DO UPDATE SET words = excluded.words, said = iif(?4, said, ?3)";
        let words = json!(mark).to_string();
        self.db.execute(sql, params![code, words, !self.is_closed, is_silent])?;
        self.event("mark", &json!({}))?;
        Ok(())
    }

    /// The token of a signed number came in a second call, and counts in none.
    fn replayed(&mut self, token: &str) -> Result<(), Refusal> {
        let sql = "INSERT INTO token (value, session, time, replayed)
            VALUES (?1, '', ?2, 1) ON CONFLICT (value) DO UPDATE SET replayed = 1";
        self.db.execute(sql, params![token, self.now])?;
        self.event("replayed", &json!({}))?;
        let calls: Vec<String> = {
            let sql = "SELECT DISTINCT session FROM party WHERE token = ?1";
            let mut statement = self.db.prepare_cached(sql)?;
            let calls = statement.query_map([token], |row| row.get(0))?;
            calls.collect::<Result<_, _>>()?
        };
        calls.iter().try_for_each(|call| self.touch(Some(call), None))
    }

    /// Files a no, if it is not there and its conversation is.
    fn file_no(&mut self, about: About, body: Body, heard: &Hearings) -> Result<(), Refusal> {
        let lost = match about.session() {
            Some(session) => !self.has_data_of(session)?,
            None => false,
        };
        if lost {
            return Ok(());
        }
        if self.exists("SELECT 1 FROM record WHERE handle = ?1", &body.handle)? {
            return self.add_heard(&body.handle, heard);
        }
        let handle = body.handle.clone();
        // Without a session it reaches every conversation of the person.
        let since = about.session().is_none().then_some(0);
        self.file(Filing { about, since, origin: None, line: None, body })?;
        self.write_no(&handle, heard.clone())?;
        self.elsewhere(&handle)?
            .map_or(Ok(()), |(place, heard)| self.say_again(&handle, &place, &heard))
    }

    /// Files an objection. It ends no yes, only what is kept without one.
    fn object(&mut self, id: &str, time: u64, about: &About) -> Result<(), Refusal> {
        if let Some(session) = about.session()
            && !self.has_data_of(session)?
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
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT (id) DO UPDATE SET person = excluded.person, session = excluded.session,
                party = excluded.party, closed = NULL";
        self.db.execute(sql, params![id, time, person, session, party])?;
        let sql = format!(
            "INSERT OR IGNORE INTO disputed (dispute, record)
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
        session.map_or_else(|| self.keep_all_disputed(), |session| self.keep_disputed(session))?;
        self.touch(session, person)
    }

    /// Closes a dispute that is open. `code` is that of the person whom it was about. In an older
    /// copy the dispute can be missing, or its line, and what somebody else agreed to in this
    /// name must not count there either. Of the calls only those of the `lines` lose the name, if the
    /// act says which.
    fn close_dispute(
        &mut self,
        id: &str,
        time: u64,
        outcome: Found,
        (calls, lines): (&[String], Option<&Places>),
        code: Option<&str>,
    ) -> Result<(), Refusal> {
        // Without a person whom it reached, it is about whomever its line is taken for.
        let sql = "SELECT person, session, party, coalesce(person, (SELECT p.person FROM party p
                WHERE p.session = x.session AND p.place = x.party))
            FROM dispute x WHERE id = ?1 AND closed IS NULL";
        let found = self
            .db
            .query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)));
        let found: Option<(Option<String>, Option<String>, _, Option<String>)> =
            found.optional()?;
        let is_open = found.is_some();
        let (person, session, party, whom) = found.unwrap_or_default();
        let whom = match (whom, code) {
            (None, Some(code)) => self.find_person(code)?,
            (whom, _) => whom,
        };
        if !is_open && whom.is_none() {
            return Ok(());
        }
        self.db.execute("UPDATE dispute SET closed = ?2 WHERE id = ?1", params![id, time])?;
        if outcome == Found::OtherPerson {
            let sql = format!("UPDATE record SET ends_for = 0 WHERE seq IN ({LOST_CALL})");
            self.db.execute(&sql, [id])?;
        }
        for call in calls {
            if person.is_none() && session.as_ref() == Some(call) {
                self.is_somebody_else(call, party)?;
                self.touch(Some(call), None)?;
                continue;
            }
            let of_call = |(one, place): &(String, usize)| (one == call).then_some(*place);
            let places: Vec<_> = lines.into_iter().flatten().filter_map(of_call).collect();
            // `null` for each line.
            let places = (!places.is_empty()).then(|| json!(places).to_string());
            // What somebody else agreed to in this name never counts again, and the line is no
            // longer one of this person.
            let sql = "UPDATE record SET void = 1 WHERE person = ?1
                AND (session = ?2 OR origin = ?2)
                AND (?3 IS NULL OR line IS NULL OR line IN (SELECT value FROM json_each(?3)))
                AND handle IN
                (SELECT handle FROM record JOIN event USING (seq)
                    WHERE body ->> '$.record.answer' = 'given')";
            self.db.execute(sql, params![whom, call, places])?;
            let sql = "UPDATE party SET person = NULL, link = '[]', lost = 1
                WHERE session = ?2 AND person = ?1
                    AND (?3 IS NULL OR place IN (SELECT value FROM json_each(?3)))";
            self.db.execute(sql, params![whom, call, places])?;
            self.touch(Some(call), None)?;
        }
        self.event("dispute-closed", &json!({"dispute": id, "outcome": outcome}))?;
        self.end_disputed()?;
        self.touch(session.as_deref(), person.as_deref())
    }

    /// The person whom a line is taken for was not on it. What was asked on it as this person never
    /// counts again. What the line agreed to for itself does.
    fn is_somebody_else(&self, session: &str, place: usize) -> Result<(), Refusal> {
        let sql = "UPDATE record SET void = 1 WHERE person IS NOT NULL
            AND (session = ?1 OR origin = ?1)
            AND (line = ?2 OR (line IS NULL AND person =
                (SELECT person FROM party WHERE session = ?1 AND place = ?2)))
            AND handle IN (SELECT handle FROM record JOIN event USING (seq)
                WHERE body ->> '$.record.answer' = 'given')";
        self.db.execute(sql, params![session, place])?;
        let sql = "UPDATE party SET person = NULL, link = '[]', lost = 1
            WHERE session = ?1 AND place = ?2";
        self.db.execute(sql, params![session, place])?;
        Ok(())
    }

    /// An objection of this person can be lost since a release. Each line of theirs says so itself from
    /// now on, because nothing leads from it to the person any more. `code` is that of their name.
    fn keep_unsure(&self, person: &str, code: &str) -> Result<(), Refusal> {
        let sql = "UPDATE party SET unsure = 1 WHERE person = ?1
            AND (EXISTS (SELECT 1 FROM person WHERE id = ?1 AND unsure)
                OR EXISTS (SELECT 1 FROM mark WHERE person = ?2 AND words ->> '$.unsure')
                OR EXISTS (SELECT 1 FROM party p JOIN session s ON s.id = p.session
                    WHERE p.person = ?1 AND s.unsure))";
        self.db.execute(sql, [person, code])?;
        Ok(())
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
        let sql = "SELECT session, place FROM party WHERE person = ?1";
        let theirs: Vec<(String, usize)> = {
            let mut statement = self.db.prepare(sql)?;
            let rows = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        self.erase_calls(person)?;
        self.erase_texts(person)?;
        for sql in [
            "DELETE FROM basis WHERE record IN (SELECT seq FROM record WHERE person = ?1)",
            "DELETE FROM disputed WHERE record IN (SELECT seq FROM record WHERE person = ?1)",
            "DELETE FROM record WHERE person = ?1",
            "UPDATE dispute SET person = NULL WHERE person = ?1",
            "DELETE FROM asked WHERE person = ?1",
            "DELETE FROM objection WHERE person = ?1",
            "UPDATE staff_act SET person = NULL WHERE person = ?1",
            "UPDATE party SET person = NULL, number = NULL, link = '[]', signed = NULL, token = NULL,
                lost = 1 WHERE person = ?1",
            "DELETE FROM contact WHERE person = ?1",
            "DELETE FROM person WHERE id = ?1",
        ] {
            self.db.execute(sql, [person])?;
        }
        self.event("erased", &json!({}))?;
        // After the entry: whoever has read the list up to it has to hear of this.
        for (session, place) in &theirs {
            self.await_erasure(session, &[*place], None)?;
        }
        Ok(())
    }

    /// Removes the free text of staff about a person and their conversations. Who did it stays. A release
    /// can take somebody off file while a call of theirs is on hold, and then staff still need to know why.
    fn erase_texts(&self, person: &str) -> Result<(), Refusal> {
        let sql = "SELECT seq, act FROM staff_act WHERE person = ?1
            OR session IN (SELECT p.session FROM party p JOIN session s ON s.id = p.session
                WHERE p.person = ?1 AND s.hold IS NULL)";
        let found: Vec<(u64, Vec<u8>)> = {
            let mut statement = self.db.prepare(sql)?;
            let rows = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        for (seq, act) in found {
            // What cannot be read goes all the same.
            let text = unseal(&self.keys.fields, "staff", &act).unwrap_or_default();
            let mut act: Value = serde_json::from_slice(&text).unwrap_or_else(|_| json!({}));
            if let Some(members) = act.as_object_mut() {
                members.retain(|name, _| name != "reason" && name != "note");
            }
            let sealed = seal(&self.keys.fields, "staff", act.to_string().as_bytes())?;
            self.db
                .execute("UPDATE staff_act SET act = ?2 WHERE seq = ?1", params![seq, sealed])?;
        }
        Ok(())
    }

    /// Removes the Call-IDs of the conversations of a person. For a day after the end there are
    /// codes over them, so that no recorder takes one of these calls for another one. The name of
    /// the recorder stays: it is that of a program.
    fn erase_calls(&self, person: &str) -> Result<(), Refusal> {
        // It is made from their name and number too.
        let sql = "UPDATE session SET report = NULL WHERE report IS NOT NULL
            AND id IN (SELECT session FROM party WHERE person = ?1)";
        self.db.execute(sql, [person])?;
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
            let sql = "UPDATE session SET calls = ?2, codes_only = ?3 WHERE id = ?1";
            self.db.execute(sql, params![id, codes, codes.is_some()])?;
        }
        self.end_day()
    }

    /// Removes what is needed for a day only: the codes over Call-IDs, and the messages that are
    /// about no call, or about one that was deleted.
    fn end_day(&self) -> Result<(), Refusal> {
        let sql = "DELETE FROM asked WHERE session IS NULL AND time < ?1";
        self.db.execute(sql, [self.now.saturating_sub(DAY_MS)])?;
        let sql = "UPDATE session SET calls = NULL, codes_only = 0
            WHERE codes_only AND coalesce(ended, began) < ?1";
        self.db.execute(sql, [self.now.saturating_sub(DAY_MS)])?;
        // Until then a report that comes late once more is no new call.
        let sql =
            "UPDATE session SET key = NULL, report = NULL WHERE key IS NOT NULL AND began < ?1";
        self.db.execute(sql, [self.now.saturating_sub(DAY_MS)])?;
        Ok(())
    }

    /// The id of the person with this [code](person_code), if anything here has it.
    fn find_person(&self, code: &str) -> Result<Option<String>, Refusal> {
        let sql = "SELECT id FROM person UNION SELECT person FROM contact
            UNION SELECT person FROM party UNION SELECT person FROM record
            UNION SELECT person FROM objection UNION SELECT person FROM dispute";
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

/// A code of a call, by which two answers are known to be of the same one. It names none.
pub(crate) fn call_code(keys: &StoreKeys, session: &str) -> String {
    base64url(&keys.search("heard-in", &[session])[..16])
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

fn unknown_session() -> Refusal {
    Refusal::new(404, "unknown-session", "there is no such session")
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
    use crate::model::{DoneWord, HoldWord};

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
        // Whether it is disputed is asked for each answer, and reads no dispute of another call.
        let disputed = keep::IS_DISPUTED;
        let plan =
            format!("EXPLAIN QUERY PLAN SELECT {disputed} FROM session s WHERE s.id = 'ses_x'");
        let mut statement = store.db().prepare(&plan).expect("a plan");
        let found = statement.query_map([], |row| row.get::<_, String>(3)).expect("a plan");
        let found: Vec<_> = found.collect::<Result<_, _>>().expect("a plan");
        assert!(found.iter().any(|step| step.contains("record_session")), "{found:?}");
        assert!(!found.iter().any(|step| step.starts_with("SCAN")), "{found:?}");
        drop(statement);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// The stop log has all acts, and the database lacks where one of them was said again.
    /// So it is found also if such an act is done after the update, in a copy from before it.
    #[test]
    fn an_act_that_does_not_say_for_which_calls_it_was_leaves_an_old_record() {
        let place = std::env::temp_dir().join(format!("consent-old-no-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let acts = [None, Some(false)].map(|all| Act::No {
            handle: format!("rec_{}", all.is_none()),
            time: 1000,
            about: About::Person { person: "per_jane".to_owned(), session: None },
            purpose: "record".to_owned(),
            recipient: None,
            answer: AnswerWord::Refused,
            prompt: None,
            by: "line".to_owned(),
            answer_id: None,
            place: None,
            all,
            heard: None,
            said: None,
        });
        store.stop(1000, &acts, |_| Ok(())).expect("done");
        let sql = "SELECT handle FROM record WHERE old";
        let mut statement = store.db.prepare(sql).expect("the records");
        let old = statement.query_map([], |row| row.get::<_, String>(0)).expect("the records");
        assert_eq!(old.collect::<Result<Vec<_>, _>>().expect("the records"), ["rec_true"]);
        drop(statement);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// A no by a clock that was ahead, the same once more by it, the time that is right, and the same
    /// no after that: a restore and a release can do them again in every order.
    #[test]
    fn the_times_of_a_no_are_the_same_in_every_order_of_the_acts() {
        const HOUR: u64 = 3_600_000;
        let place = std::env::temp_dir().join(format!("consent-orders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let ahead = |time| Hearings::one("ahead", Heard::at(time));
        let mut twice = ahead(20 * HOUR);
        twice.hear(&ahead(21 * HOUR));
        let mut orders = vec![vec![]];
        for step in 0..4 {
            let longer = |order: &Vec<usize>| {
                let order = order.clone();
                (0..=order.len()).map(move |at| {
                    let mut order = order.clone();
                    order.insert(at, step);
                    order
                })
            };
            orders = orders.iter().flat_map(longer).collect();
        }
        assert_eq!(orders.len(), 24);
        for (number, order) in orders.iter().enumerate() {
            // Each has its own clock.
            let name = |clock: &str| format!("{clock}-{number}");
            let own = |heard: Hearings| {
                let text = json!(heard).to_string().replace("ahead", &name("ahead"));
                serde_json::from_str::<Hearings>(&text).expect("the times")
            };
            let handle = format!("rec_{number}");
            let no = Act::No {
                handle: handle.clone(),
                time: 20 * HOUR,
                about: About::Person { person: "per_jane".to_owned(), session: None },
                purpose: "record".to_owned(),
                recipient: None,
                answer: AnswerWord::Withdrawn,
                prompt: None,
                by: "line".to_owned(),
                answer_id: None,
                place: None,
                all: Some(false),
                heard: Some(own(ahead(20 * HOUR))),
                said: None,
            };
            let again = |store: &mut Store, heard: Hearings| {
                let place = store.head.place();
                let done =
                    store.change_at(HOUR, |change| change.say_again(&handle, &place, &heard));
                done.expect("said again");
            };
            for step in order {
                match step {
                    0 => _ = store.stop(HOUR, std::slice::from_ref(&no), |_| Ok(())).expect("done"),
                    1 => again(&mut store, own(twice.clone())),
                    2 => {
                        let right = Act::Settled { time: HOUR, clocks: vec![name("ahead")] };
                        store.stop(HOUR, &[right], |_| Ok(())).expect("done");
                    }
                    _ => again(&mut store, Hearings::one("later", Heard::at(3 * HOUR))),
                }
            }
            let told = heard_of(&store.db, &handle).expect("a record").expect("a no").told();
            let is_before = [2, 4].map(|yes| told.is_before(yes * HOUR, ""));
            assert_eq!((is_before, told.earliest()), ([false, true], Some(HOUR)), "{order:?}");
        }
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// A change that touches a call before it files anything gives it a number that nobody who read the
    /// list has seen, and one that files something anyway needs no entry more for that.
    #[test]
    fn a_call_that_is_touched_first_has_a_new_number() {
        let place = std::env::temp_dir().join(format!("consent-touched-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let sql = "INSERT INTO session (id, began, changed) VALUES ('call', 1000, 0)";
        store.db.execute(sql, []).expect("a call");
        let changed = |store: &Store| {
            let sql = "SELECT changed FROM session WHERE id = 'call'";
            store.db.query_row(sql, [], |row| row.get::<_, u64>(0)).expect("a number")
        };
        for has_event in [false, true] {
            let before = store.head.seq;
            let touched = store.change_at(1000, |change| {
                change.touch(Some("call"), None)?;
                if has_event { change.event("mark", &json!({})).map(drop) } else { Ok(()) }
            });
            touched.expect("touched");
            assert_eq!((changed(&store), store.head.seq), (before + 1, before + 1), "{has_event}");
        }
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// A line waits for a name until it has it, and the other ones go on. An erasure ends that, and keeps
    /// that an objection can be lost.
    #[test]
    fn a_line_waits_for_a_name_until_it_has_it() {
        let place = std::env::temp_dir().join(format!("consent-line-waits-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let sql = "INSERT INTO session (id, began, changed) VALUES ('call', 1000, 0);
            INSERT INTO party (session, place, kind, joined)
                VALUES ('call', 0, 'human', 1000), ('call', 1, 'human', 1000)";
        store.db.execute_batch(sql).expect("a call");
        let code = person_code(&store.keys, "john");
        let mark = |store: &Store| -> Option<Mark> {
            let sql = "SELECT words FROM mark WHERE person = ?1";
            let words = store.db.query_row(sql, [&code], |row| row.get::<_, String>(0)).optional();
            words.expect("a row").map(|words| serde_json::from_str(&words).expect("a mark"))
        };
        let line = |party| ("call".to_owned(), party);
        let waits = Mark { lines: vec![line(0), line(1)], name_only: true, ..Mark::default() };
        let taken_for = Act::TakenFor {
            session: "call".to_owned(),
            party: 0,
            person: "john".to_owned(),
            again: false,
        };
        let acts = [Act::Mark { person: code.clone(), mark: waits }, taken_for];
        store.stop(1000, &acts, |_| Ok(())).expect("filed");
        assert_eq!(mark(&store).expect("one waits").lines, [line(1)]);
        let erase = Act::Erase {
            person: code.clone(),
            keep: false,
            blanks: Vec::new(),
            lines: Vec::new(),
            noes: Vec::new(),
            calls: Vec::new(),
            objects: false,
            less: Vec::new(),
            unsure: true,
        };
        store.stop(1000, &[erase], |_| Ok(())).expect("erased");
        assert!(store.can_have_objected("", &code).expect("an answer"));
        assert!(!store.can_have_objected("", "another").expect("an answer"));
        let left = mark(&store).expect("what can be lost");
        assert!(left.lines.is_empty() && left.unsure, "{left:?}");
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    #[test]
    fn a_token_that_came_twice_is_kept_as_one() {
        let place =
            std::env::temp_dir().join(format!("consent-token-twice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        store
            .stop(1000, &[Act::Replayed { token: "token".to_owned() }], |_| Ok(()))
            .expect("filed");
        let sql = "SELECT replayed FROM token WHERE value = 'token'";
        assert!(store.db.query_row(sql, [], |row| row.get::<_, bool>(0)).expect("a token"));
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// The list of recordings forgets one that was confirmed long ago, also when no record is that old.
    #[test]
    fn an_old_recording_that_is_confirmed_goes_alone() {
        let place =
            std::env::temp_dir().join(format!("consent-old-recording-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let sql = "INSERT INTO recording (session, number, day, deleted, confirmed)
            VALUES ('call', 1, 0, 1, 1000)";
        store.db.execute(sql, []).expect("a recording");
        let keep = Keep { call_days: None, record_days: Some(30) };
        let now = 3650 * DAY_MS;
        for has_removed in [true, false] {
            let before = store.head.seq;
            let (done, _) = store.stop(now, &[], |change| change.age(keep)).expect("done");
            assert_eq!(done, (true, has_removed));
            assert_eq!(store.head.seq - before, u64::from(has_removed));
        }
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// Without the acts that the file had nobody knows whether a hold came before a deletion.
    #[test]
    fn a_deletion_that_no_act_has_can_have_been_on_hold() {
        let place = std::env::temp_dir().join(format!("consent-no-act-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let sql = "INSERT INTO recording (session, number, day, deleted) VALUES ('call', 1, 0, 1)";
        store.db.execute(sql, []).expect("a recording");
        let act = Act::ContactStopped { id: "con".to_owned(), person: None };
        store.stop(1000, &[act], |_| Ok(())).expect("stopped");
        drop(store);
        std::fs::write(stops.join("stops.log"), "").expect("an empty file");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        assert!(store.closed.is_some());
        let order =
            Order { database: Some(DatabaseWord::Restored), reason: "looked", ..Order::default() };
        assert!(store.release(3000, &order).is_ok());
        let sql = "SELECT can_be_lost FROM recording WHERE session = 'call'";
        let since = store.db.query_row(sql, [], |row| row.get::<_, Option<u64>>(0));
        assert_eq!(since.expect("a recording"), Some(3000));
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// Where two stories come together, the other one can have more about a call whose data is gone here.
    #[test]
    fn what_comes_about_a_call_whose_data_is_gone_is_not_filed() {
        let place = std::env::temp_dir().join(format!("consent-gone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        for call in ["gone", "there"] {
            let sql = "INSERT INTO session (id, began, ended, changed) VALUES (?1, 1000, 2000, 0)";
            store.db.execute(sql, [call]).expect("a call");
        }
        let delete = Act::Delete {
            session: "gone".to_owned(),
            blanks: Vec::new(),
            gone: true,
            recorder: None,
        };
        store.stop(3000, &[delete], |_| Ok(())).expect("deleted");
        for (call, rows) in [("gone", 0), ("there", 2)] {
            let of_line = About::Participant { session: call.to_owned(), party: 0 };
            let john = Some(call.to_owned());
            let of_john = About::Person { person: "john".to_owned(), session: john };
            let no = Act::No {
                handle: format!("rec_{call}"),
                time: 2000,
                about: of_john,
                purpose: "record".to_owned(),
                recipient: None,
                answer: AnswerWord::Withdrawn,
                prompt: None,
                by: "line".to_owned(),
                answer_id: None,
                place: None,
                all: Some(false),
                heard: None,
                said: None,
            };
            let objection =
                Act::Objection { id: format!("obj_{call}"), time: 2000, about: of_line };
            store.stop(4000, &[no, objection], |_| Ok(())).expect("done");
            let sql = "SELECT (SELECT count(*) FROM record WHERE session = ?1)
                + (SELECT count(*) FROM objection WHERE session = ?1)";
            let found: u64 = store.db.query_row(sql, [call], |row| row.get(0)).expect("a number");
            assert_eq!(found, rows, "{call}");
        }
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// An act that says no time is no older than the journal says, also beside a no from long ago that was
    /// filed after it.
    #[test]
    fn a_deletion_is_no_older_than_when_it_was_filed() {
        let place = std::env::temp_dir().join(format!("consent-no-older-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let delete = |id: &str| Act::Delete {
            session: id.to_owned(),
            blanks: Vec::new(),
            gone: true,
            recorder: None,
        };
        let no = Act::No {
            handle: "rec_old".to_owned(),
            time: 1000,
            about: About::Participant { session: "call".to_owned(), party: 0 },
            purpose: "record".to_owned(),
            recipient: None,
            answer: AnswerWord::Withdrawn,
            prompt: None,
            by: "line".to_owned(),
            answer_id: None,
            place: None,
            all: Some(false),
            heard: None,
            said: None,
        };
        // The second one comes from another journal, and the third one is from before format 5. So they wait
        // for one that was filed here after them.
        let entry = |change: &mut Change<'_>| change.event("mark", &json!({})).map(drop);
        let first = |filed| Some(merge::First { name: "name".to_owned(), filed });
        let another = Some(Place::new("another".to_owned(), 1));
        let taken_over = [
            ToFile { act: delete("b"), sealed: None, first: first(another) },
            ToFile { act: no.clone(), sealed: None, first: first(None) },
        ];
        store.stop(5000, &[delete("a")], entry).expect("deleted");
        store.file(5000, &taken_over, &[], entry).expect("taken over");
        assert_eq!(store.old_acts(9000).expect("the old ones"), [1]);
        store.stop(6000, &[no], entry).expect("filed");
        store.stop(8000, &[delete("c")], entry).expect("deleted");
        for (cut, old) in
            [(4000, [].as_slice()), (5500, &[1]), (7000, &[1, 2, 3, 4]), (8000, &[1, 2, 3, 4, 5])]
        {
            let mut found = store.old_acts(cut).expect("the old ones");
            found.sort_unstable();
            assert_eq!(found, old, "{cut}");
        }
        // One that says a later time than the journal has is as old as it says.
        let later = Act::Left { session: "call".to_owned(), party: 0, time: 9500, said: None };
        store.stop(9000, &[later], entry).expect("filed");
        assert_eq!(store.old_acts(9400).expect("the old ones").len(), 5);
        assert_eq!(store.old_acts(9500).expect("the old ones").len(), 6);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// The copy is from before the name of the line and the deletion, and the closed server heard another
    /// name. Of an older act only the numbers say that the data is gone. What the stop log has comes from
    /// another journal, which has other entries at the same numbers.
    #[test]
    fn a_deletion_with_numbers_leaves_no_call_to_look_at() {
        let gone = json!({"act": "delete", "session": "call", "blanks": [1]});
        let without = json!({"act": "delete", "session": "call", "blanks": [], "gone": true});
        let waits = json!({"act": "delete", "session": "call", "blanks": [], "gone": false});
        for (number, act, is_held) in [(1, gone, false), (2, without, false), (3, waits, true)] {
            let name = format!("consent-with-numbers-{number}-{}", std::process::id());
            let place = std::env::temp_dir().join(name);
            let _ = std::fs::remove_dir_all(&place);
            std::fs::create_dir_all(&place).expect("a directory");
            let (data, stops) = (place.join("data"), place.join("stops"));
            init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
            let mut store = Store::open(&data, &stops, false).expect("a store");
            let sql = "INSERT INTO session (id, began, changed) VALUES ('call', 1000, 0);
                INSERT INTO party (session, place, kind, joined) VALUES ('call', 0, 'human', 1000)";
            store.db.execute_batch(sql).expect("a call");
            let known = Act::ContactStopped { id: "con".to_owned(), person: None };
            store.stop(1000, &[known], |_| Ok(())).expect("filed");
            drop(store);
            let (database, copy) = (data.join(DATABASE), place.join("copy"));
            std::fs::copy(&database, &copy).expect("a copy");

            let taken_for = |person: &str| Act::TakenFor {
                session: "call".to_owned(),
                party: 0,
                person: person.to_owned(),
                again: false,
            };
            let mut store = Store::open(&data, &stops, false).expect("a store");
            let act: Act = serde_json::from_value(act).expect("an act");
            let acts = [taken_for("jane"), act];
            store.stop(2000, &acts, |_| Ok(())).expect("filed");
            drop(store);
            let log = stops.join("stops.log");
            let good = std::fs::read(&log).expect("the stop log");
            std::fs::write(&log, "1 - x y\n").expect("damaged");
            std::fs::copy(&copy, &database).expect("put back");

            let mut store = Store::open(&data, &stops, false).expect("a store");
            assert!(store.closed.is_some());
            store.stop(3000, &[taken_for("john")], |_| Ok(())).expect("filed");
            std::fs::write(&log, &good).expect("the good one");
            let mut order = Order { reason: "looked", ..Order::default() };
            let told = store.release(4000, &order).err().expect("staff have to hear of it");
            assert_eq!(told.code, "two-stories", "{told:?}");
            order.database = Some(DatabaseWord::Restored);
            let stories = json!({"calls": 1, "off_file": 0, "held": 0, "asked_again": 2});
            let stories = serde_json::from_value(stories).expect("the numbers");
            order.two_stories = Some(&stories);
            store.release(4000, &order).map_err(|told| format!("{told:?}")).expect("released");
            let sql = "SELECT stories IS NOT NULL FROM session WHERE id = 'call'";
            let held = store.db.query_row(sql, [], |row| row.get::<_, bool>(0)).expect("a call");
            assert_eq!(held, is_held, "{number}");
            let mut of_there = Vec::new();
            let see = |number, act| {
                let is_of_there = match act {
                    Act::Delete { .. } => true,
                    Act::TakenFor { person, .. } => person == "jane",
                    _ => false,
                };
                of_there.extend(is_of_there.then_some(number));
                true
            };
            store.see_acts(see).expect("the acts");
            assert_ne!(of_there, [] as [u64; 0]);
            for number in of_there {
                assert_eq!(store.filed_at(number).expect("an answer"), None, "{number}");
            }
            drop(store);
            std::fs::remove_dir_all(&place).expect("removed");
        }
    }

    #[test]
    fn a_number_of_a_journal_that_was_lost_is_none_of_a_later_one() {
        let place = std::env::temp_dir().join(format!("consent-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let said = |store: &Store| {
            let sql = "SELECT said FROM record WHERE handle = 'rec_a'";
            store.db.query_row(sql, [], |row| row.get::<_, Option<u64>>(0)).expect("a record")
        };
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let no = Act::No {
            handle: "rec_a".to_owned(),
            time: 1000,
            about: About::Person { person: "john".to_owned(), session: None },
            purpose: "record".to_owned(),
            recipient: None,
            answer: AnswerWord::Withdrawn,
            prompt: None,
            by: "line".to_owned(),
            answer_id: None,
            place: None,
            all: Some(false),
            heard: None,
            said: None,
        };
        store.stop(1000, &[no], |_| Ok(())).expect("done");
        assert_eq!(said(&store), None);
        let newest = store.head.seq;
        let place_of_it = Place::new(store.head.epoch.clone(), newest + 2);
        let lost =
            Again { handle: "rec_a".to_owned(), place: place_of_it, heard: Hearings::default() };
        store.stop_log.add_again(&store.keys.stops, &[lost]).expect("written");
        drop(store);
        let mut store = Store::open(&data, &stops, false).expect("a store");
        // A new epoch began, and it is as late as its first entry.
        assert_eq!((said(&store), store.head.seq), (Some(newest + 1), newest + 1));
        let first = store.head.epoch.clone();
        for id in ["a", "b", "c"] {
            let act = Act::ContactStopped { id: id.to_owned(), person: None };
            store.stop(2000, &[act], |_| Ok(())).expect("done");
        }
        assert!(store.head.seq > newest + 2);
        drop(store);
        let store = Store::open(&data, &stops, false).expect("a store");
        assert_eq!((said(&store), &store.closed), (Some(newest + 1), &None));
        assert_eq!(store.head.epoch, first);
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
        let act = |id: &str| [Act::ContactStopped { id: id.to_owned(), person: None }];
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

    /// The stop log can be ahead of the database then, so nothing goes on until the next start.
    #[test]
    fn a_change_that_fails_after_the_stop_log_closes_the_store() {
        let place = std::env::temp_dir().join(format!("consent-failed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let sql = "CREATE TEMP TRIGGER fails BEFORE UPDATE OF copied ON stop
            BEGIN SELECT RAISE(ABORT, 'planted'); END";
        store.db.execute_batch(sql).expect("a trigger");
        store.break_stop_log();
        let act = |id: &str| [Act::ContactStopped { id: id.to_owned(), person: None }];
        assert!(store.stop(1000, &act("a"), |_| Ok(())).is_err());
        store.db.execute_batch("DROP TRIGGER fails").expect("no trigger");
        let next = store.stop(2000, &act("b"), |_| Ok(())).expect_err("closed");
        assert_eq!(next.code, "not-ready");
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// An older act has the numbers of others if the data was removed with it.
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

    /// What a recorder did ends what the list asks for, but only what it had seen.
    #[test]
    fn what_a_recorder_did_counts_for_the_entry_that_it_saw() {
        let place = std::env::temp_dir().join(format!("consent-done-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let delete = |id: &str, recorder: Option<&str>| Act::Delete {
            session: id.to_owned(),
            blanks: Vec::new(),
            gone: true,
            recorder: recorder.map(ToOwned::to_owned),
        };
        let removed = |id: &str, place: Place| Act::RecordingRemoved {
            session: id.to_owned(),
            time: 2000,
            what: DoneWord::Removed,
            place,
        };
        let waits = |store: &Store, id: &str| {
            let sql = "SELECT number, confirmed FROM recording WHERE session = ?1";
            let found = store.db.query_row(sql, [id], |row| {
                Ok((row.get::<_, u64>(0)?, row.get::<_, Option<u64>>(1)?))
            });
            found.optional().expect("a row")
        };
        let sql =
            "INSERT INTO session (id, began, changed, recorder) VALUES ('here', 1, 0, 'gate')";
        store.db.execute(sql, []).expect("a call");
        // Of the second one only the act is here.
        for (id, recorder) in [("here", None), ("lost", Some("gate"))] {
            store.stop(1000, &[delete(id, recorder)], |_| Ok(())).expect("deleted");
        }
        let epoch = store.head.epoch.clone();
        for id in ["here", "lost"] {
            let (number, _) = waits(&store, id).expect("a recorder has to hear of it");
            let early = removed(id, Place::new(epoch.clone(), number - 1));
            store.stop(2000, &[early], |_| Ok(())).expect("filed");
            assert_eq!(waits(&store, id), Some((number, None)), "{id}: it is not what it saw");
            let seen = removed(id, Place::new(epoch.clone(), number));
            store.stop(2000, &[seen], |_| Ok(())).expect("filed");
            store.stop(3000, &[delete(id, Some("gate"))], |_| Ok(())).expect("deleted again");
            assert_eq!(waits(&store, id).map(|(_, at)| at), Some(Some(2000)), "{id}");
        }
        // A hold of a call that is not here is kept with its recording, and its end moves the number.
        let kept = |store: &Store| {
            let sql = "SELECT held, number FROM recording WHERE session = 'held'";
            let row = |row: &rusqlite::Row<'_>| Ok((row.get::<_, u8>(0)?, row.get::<_, u64>(1)?));
            store.db.query_row(sql, [], row).optional().expect("a row")
        };
        let session = "held".to_owned();
        let hold = Act::Hold { session: session.clone(), reason: HoldWord::Billing, since: None };
        let stories = Act::InDoubt { session: session.clone(), held: Some(1000) };
        let dispute = Act::Dispute {
            id: "dis".to_owned(),
            time: 1000,
            person: None,
            session: Some(session.clone()),
            party: 0,
            refused: Vec::new(),
            lines: Vec::new(),
            heard: None,
            through: None,
        };
        let closed = Act::DisputeClosed {
            id: "dis".to_owned(),
            time: 1000,
            outcome: Found::SamePerson,
            calls: Vec::new(),
            person: None,
            lines: None,
            ends_mark: None,
        };
        let over = Act::HoldEnded { session: session.clone(), reason: None };
        for (bit, begins, ends) in [
            (1, hold, over),
            (2, stories, Act::StoriesEnded { session: session.clone() }),
            (4, dispute, closed),
        ] {
            store.stop(1000, &[begins], |_| Ok(())).expect("held");
            store.stop(1000, &[delete("held", None)], |_| Ok(())).expect("deleted");
            let (bits, before) = kept(&store).expect("the recording");
            assert_eq!(bits, bit);
            store.stop(1000, &[ends], |_| Ok(())).expect("over");
            let (bits, after) = kept(&store).expect("it still has to go");
            assert!(bits == 0 && after > before, "{bits} {before} {after}");
        }
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// What a release and an erasure say about calls that this copy does not have, and one number for
    /// all that a recorder has to hear.
    #[test]
    fn a_copy_without_the_call_hears_of_a_hold_and_an_erasure() {
        let place = std::env::temp_dir().join(format!("consent-recording-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let kept = |store: &Store, id: &str| {
            let sql = "SELECT recorder, lines, erased, erased_confirmed, can_be_lost, number
                FROM recording WHERE session = ?1";
            let found = store.db.query_row(sql, [id], |row| {
                let text: (Option<String>, String) = (row.get(0)?, row.get(1)?);
                let times: (bool, Option<u64>, Option<u64>) =
                    (row.get(2)?, row.get(3)?, row.get(4)?);
                Ok((text, times, row.get::<_, u64>(5)?))
            });
            found.optional().expect("a row")
        };
        let calls = vec![TheirCall {
            session: "call".to_owned(),
            lines: vec![0, 2],
            recorder: Some("gate".to_owned()),
        }];
        let erase = Act::Erase {
            person: person_code(&store.keys, "per_john"),
            keep: false,
            blanks: Vec::new(),
            lines: Vec::new(),
            noes: Vec::new(),
            calls,
            objects: false,
            less: Vec::new(),
            unsure: false,
        };
        store.stop(1000, &[erase], |_| Ok(())).expect("erased");
        let (text, times, number) = kept(&store, "call").expect("its recorder has to hear of it");
        assert_eq!(text, (Some("gate".to_owned()), "[0,2]".to_owned()));
        assert_eq!(times, (true, None, None));
        store.change_at(1000, |change| change.new_epoch("release", None)).expect("a new epoch");
        let (_, _, later) = kept(&store, "call").expect("still there");
        assert!(later > number && later == store.head.seq, "{number} {later}");
        let done = Act::RecordingRemoved {
            session: "call".to_owned(),
            time: 2000,
            what: DoneWord::Erased,
            place: Place::new(store.head.epoch.clone(), later),
        };
        store.stop(2000, &[done], |_| Ok(())).expect("filed");
        assert_eq!(kept(&store, "call").expect("still there").1, (false, Some(2000), None));
        // A hold that can be lost is one of its own, and ends only by its name.
        let delete = Act::Delete {
            session: "gone".to_owned(),
            blanks: Vec::new(),
            gone: true,
            recorder: Some("gate".to_owned()),
        };
        let marked = Act::Delete {
            session: "marked".to_owned(),
            blanks: Vec::new(),
            gone: false,
            recorder: Some("gate".to_owned()),
        };
        store.stop(1000, &[marked], |_| Ok(())).expect("asked for");
        store.stop(1000, &[delete], |_| Ok(())).expect("deleted");
        let held_from = |store: &Store, first, is_here| {
            store.can_be_held(&LostPart { first, is_here, since: 3000 }).expect("a list")
        };
        let last = store.head.stops;
        // While its data was here staff could put it on hold, whenever somebody asked for the deletion.
        let whose = |holds: &[Act]| -> Vec<String> {
            holds.iter().filter_map(|act| act.session().map(ToOwned::to_owned)).collect()
        };
        assert_eq!(whose(&held_from(&store, last + 1, false)), ["marked"]);
        let holds = held_from(&store, last, true);
        assert_eq!(whose(&holds), ["gone", "marked"]);
        store.stop(3000, &holds, |_| Ok(())).expect("held");
        assert_eq!(held_from(&store, last, true), Vec::<Act>::new());
        for (reason, since) in [(None, Some(3000)), (Some(HoldWord::CanBeLost), None)] {
            let end = Act::HoldEnded { session: "gone".to_owned(), reason };
            store.stop(4000, &[end], |_| Ok(())).expect("filed");
            assert_eq!(kept(&store, "gone").expect("it has to go").1.2, since, "{reason:?}");
        }
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// Only a yes for all calls that still counts, without one to the recording.
    #[test]
    fn whoever_agreed_to_a_transcript_alone_is_counted_before_the_update() {
        let db = Connection::open_in_memory().expect("a database");
        let tables = "CREATE TABLE event (seq INTEGER PRIMARY KEY, body TEXT);
            CREATE TABLE record (seq INTEGER PRIMARY KEY, person TEXT, session TEXT, purpose TEXT,
                void INTEGER NOT NULL DEFAULT 0)";
        db.execute_batch(tables).expect("tables");
        let says = |person: &str, session: Option<&str>, purpose: &str, answer: &str| {
            let body = json!({"record": {"answer": answer}}).to_string();
            db.execute("INSERT INTO event (body) VALUES (?1)", [body]).expect("written");
            let sql = "INSERT INTO record (seq, person, session, purpose)
                VALUES (last_insert_rowid(), ?1, ?2, ?3)";
            db.execute(sql, params![person, session, purpose]).expect("written");
            transcripts_alone(&db).expect("a number")
        };
        assert_eq!(says("john", Some("call"), "transcribe", "given"), 0, "for one call");
        assert_eq!(says("john", None, "transcribe", "given"), 1);
        assert_eq!(says("jane", None, "transcribe", "given"), 2);
        assert_eq!(says("john", None, "record", "given"), 1, "both");
        assert_eq!(says("jane", Some("call"), "record", "given"), 1, "in one call only");
        assert_eq!(says("jane", None, "transcribe", "withdrawn"), 0, "it is over");
        assert_eq!(says("jane", None, "transcribe", "given"), 1, "and again");
    }

    /// The end of a hold that can be lost does not end the usual one of the same call.
    #[test]
    fn each_hold_of_a_deleted_call_has_its_own_end() {
        let named =
            |act: Act| merge::Named { name: String::new(), filed: None, act, sealed: Vec::new() };
        let session = "call".to_owned();
        let delete = Act::Delete {
            session: session.clone(),
            blanks: Vec::new(),
            gone: true,
            recorder: None,
        };
        let hold = Act::Hold { session: session.clone(), reason: HoldWord::Dispute, since: None };
        for (reason, left) in [(Some(HoldWord::CanBeLost), 1), (None, 0)] {
            let end = Act::HoldEnded { session: session.clone(), reason };
            let there = [named(hold.clone()), named(end)];
            assert_eq!(merge::left_out(&[(1, delete.clone())], &there).len(), left, "{reason:?}");
        }
    }

    /// Somebody goes off file. Their open dispute is written anew without the name, also about a call that
    /// is deleted here, and one that staff have closed is not kept.
    #[test]
    fn an_open_dispute_is_filed_again_without_the_name() {
        let place = std::env::temp_dir().join(format!("consent-nameless-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let store = Store::open(&data, &stops, false).expect("a store");
        let erase = Act::Erase {
            person: person_code(&store.keys, "per_john"),
            keep: false,
            blanks: Vec::new(),
            lines: Vec::new(),
            noes: Vec::new(),
            calls: Vec::new(),
            objects: false,
            less: Vec::new(),
            unsure: false,
        };
        let delete = Act::Delete {
            session: "call".to_owned(),
            blanks: Vec::new(),
            gone: true,
            recorder: None,
        };
        let dispute = |id: &str| Act::Dispute {
            id: id.to_owned(),
            time: 1000,
            person: Some("per_john".to_owned()),
            session: Some("call".to_owned()),
            party: 0,
            refused: Vec::new(),
            lines: Vec::new(),
            heard: None,
            through: None,
        };
        let closed = Act::DisputeClosed {
            id: "closed".to_owned(),
            time: 2000,
            outcome: Found::SamePerson,
            calls: Vec::new(),
            person: None,
            lines: None,
            ends_mark: None,
        };
        let named =
            |act: Act| merge::Named { name: String::new(), filed: None, act, sealed: vec![1] };
        let there = vec![named(dispute("open")), named(dispute("closed")), named(closed)];
        let merged = store.merge(&[], &[(1, erase), (2, delete)], there, &HashMap::new());
        let acts = merged.expect("one story").acts;
        let left: Vec<_> = acts
            .iter()
            .filter_map(|one| match &one.act {
                Act::Dispute { id, person, .. } => Some((id.as_str(), person, &one.sealed)),
                _ => None,
            })
            .collect();
        assert_eq!(left, [("open", &None, &None)]);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// An act says where it was filed first, and keeps that wherever it is filed again.
    #[test]
    fn an_act_that_is_filed_again_keeps_its_first_place() {
        let place = std::env::temp_dir().join(format!("consent-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let filed = |store: &Store| {
            let sql = "SELECT act FROM stop ORDER BY number DESC LIMIT 1";
            let act: Vec<u8> = store.db.query_row(sql, [], |row| row.get(0)).expect("an act");
            merge::filed_of(&store.keys, &act)
        };
        let delete = |id: &str| Act::Delete {
            session: id.to_owned(),
            blanks: Vec::new(),
            gone: true,
            recorder: None,
        };
        let first = Place::new(store.head.epoch.clone(), store.head.seq + 1);
        store.stop(1000, &[delete("one")], |_| Ok(())).expect("deleted");
        assert_eq!(filed(&store), Some(first.clone()));
        // A release writes this one anew, because the numbers in it are other ones here.
        store.change_at(1000, |change| change.new_epoch("release", None)).expect("a new epoch");
        let first_name = merge::First { name: "name".to_owned(), filed: Some(first.clone()) };
        let again = merge::ToFile { act: delete("one"), sealed: None, first: Some(first_name) };
        store.file(2000, &[again], &[], |_| Ok(())).expect("filed again");
        assert_eq!(filed(&store), Some(first));
        // One of 0.4 has no place, and gets none.
        let first_name = merge::First { name: "name".to_owned(), filed: None };
        let old = merge::ToFile { act: delete("two"), sealed: None, first: Some(first_name) };
        store.file(2000, &[old], &[], |_| Ok(())).expect("filed again");
        assert_eq!(filed(&store), None);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// 0.4 reads the act of its own format with any number, so a later one has another name.
    #[test]
    fn no_version_goes_on_with_a_stop_log_of_a_later_one() {
        let read = |version: i32| {
            serde_json::from_value::<Act>(json!({"act": "new-format", "version": version}))
        };
        assert!(read(FORMAT).is_ok() && read(FORMAT + 1).is_err());
    }

    /// The tables that 0.1 made. Those of 0.2.1 and 0.3.1 are in tests/update.rs.
    #[test]
    fn an_older_database_gets_the_new_format() {
        let mut db = Connection::open_in_memory().expect("a database");
        let keys = StoreKeys::new(&[7; 32]);
        db.execute_batch(TABLES).expect("the tables of 0.1");
        assert!(upgrade(&mut db, &keys).is_err(), "it is not marked as one of this program");
        db.pragma_update(None, "application_id", APPLICATION_ID).expect("marked");
        db.pragma_update(None, "user_version", 1).expect("marked");
        let sql = "INSERT INTO party (session, place, kind, joined) VALUES ('s', 0, 'human', 1)";
        db.execute(sql, []).expect("a party");
        for _ in 0..2 {
            upgrade(&mut db, &keys).expect("the new format");
            let sql = "SELECT count(*) FROM party WHERE signed IS NULL AND token IS NULL";
            let count: u64 = db.query_row(sql, [], |row| row.get(0)).expect("the party");
            assert_eq!(count, 1);
        }
        for format in [FORMAT + 1, 0, -1] {
            db.pragma_update(None, "user_version", format).expect("marked");
            assert!(
                upgrade(&mut db, &keys).is_err(),
                "{format}: it comes from a later version, or none"
            );
        }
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
            "subject": subject(&salt, &about, None, None), "since": 900, "purpose": "train",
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

    /// The server remembers which signatures were good, and not where they stood.
    #[test]
    fn a_record_that_is_changed_while_the_server_runs_is_an_error() {
        let place = std::env::temp_dir().join(format!("consent-changed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        store
            .db
            .execute("INSERT INTO session (id, began, changed) VALUES ('s', 1, 0)", [])
            .expect("a call");
        for party in 0..2 {
            let what = Refused {
                handle: format!("rec_{party}"),
                purpose: "record".to_owned(),
                recipient: None,
            };
            let body = Body::no(what, AnswerWord::Refused, 1000, "line".to_owned());
            let about = About::Participant { session: "s".to_owned(), party };
            let filing = Filing { about, since: None, origin: None, line: None, body };
            store.change(1000, |change| change.file(filing)).expect("filed");
        }
        let session = store.session("s").expect("the call");
        for _ in 0..2 {
            assert_eq!(store.records(&session, None).expect("the records").len(), 2);
        }
        let signed = |seq: u64| -> String {
            let sql = "SELECT signed FROM event WHERE seq = ?1";
            store.db.query_row(sql, [seq], |row| row.get(0)).expect("a signature")
        };
        let set = |seq: u64, signed: &str| {
            let sql = "UPDATE event SET signed = ?2 WHERE seq = ?1";
            store.db.execute(sql, params![seq, signed]).expect("changed");
        };
        let (first, second) = (signed(1), signed(2));
        let cut = &first[..first.len() - 1];
        // That of the other record is good too, and was seen.
        for wrong in [second.as_str(), cut, "x"] {
            set(1, wrong);
            assert!(store.records(&session, None).is_err());
            let doubtful = records(&store.db, &store.signer, &session, None, false, true);
            let doubtful = doubtful.expect("the records");
            assert_eq!(doubtful[0].body.by, "unknown");
        }
        set(1, &first);
        assert_eq!(store.records(&session, None).expect("the records").len(), 2);
        drop(store);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// A release does the acts of a copy in which the call was still on hold.
    #[test]
    fn nobody_joins_a_call_that_was_removed() {
        let place = std::env::temp_dir().join(format!("consent-removed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa65).expect("the directories");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        let about = |session: &str| About::Participant { session: session.to_owned(), party: 1 };
        for (session, removed) in [("here", 0), ("gone", 1)] {
            let sql = "INSERT INTO session (id, began, changed, deleted, removed)
                VALUES (?1, 1, 0, ?2, ?2)";
            store.db.execute(sql, params![session, removed]).expect("a call");
            let joined = Act::Joined {
                session: session.to_owned(),
                party: 1,
                kind: KindWord::Human,
                time: 9,
            };
            let john = "per_john".to_owned();
            let whole = |about| Filing {
                about,
                since: Some(0),
                origin: None,
                line: None,
                body: Body {
                    answer: AnswerWord::Given,
                    detail: Some(DetailWord::Full),
                    until: Some(9 * DAY_MS),
                    ..Body::no(
                        Refused {
                            handle: format!("rec_{session}"),
                            purpose: "record".to_owned(),
                            recipient: None,
                        },
                        AnswerWord::Given,
                        1,
                        "x".to_owned(),
                    )
                },
            };
            let less = |about| Act::CutDown {
                about,
                purpose: "record".to_owned(),
                recipient: None,
                detail: DetailWord::Summary,
                until: DAY_MS,
                since: 1,
                why: LessWord::Filed,
                heard: None,
                began: None,
            };
            let done = store.change(1000, |change| {
                change.file(whole(About::Person { person: john.clone(), session: None }))?;
                change.apply(&joined)?;
                change.cut_down(&less(about(session)))?;
                let session = Some(session.to_owned());
                change.cut_down(&less(About::Person { person: john.clone(), session })).map(drop)
            });
            done.expect("done");
            let count = |sql: &str| -> u64 {
                store.db.query_row(sql, [session], |row| row.get(0)).expect("a number")
            };
            let is_here = u64::from(removed == 0);
            assert_eq!(count("SELECT count(*) FROM party WHERE session = ?1"), is_here);
            assert_eq!(count("SELECT count(*) FROM record WHERE session = ?1"), 2 * is_here);
        }
        drop(store);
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
        let sql = "SELECT handle FROM record WHERE person = ?1";
        let no: String = store.db.query_row(sql, [&john], |row| row.get(0)).expect("a record");
        store.stop_again(1000, &[], vec![no.clone()], |_| Ok(())).expect("done");
        let repeated = || std::fs::read_to_string(stops.join("repeated.log")).expect("the file");
        assert!(repeated().contains(&no));
        // As a release leaves them.
        for name in ["stops.log", "repeated.log"] {
            let before = stops.join(format!("{name}-before-7"));
            std::fs::copy(stops.join(name), before).expect("copied");
        }
        std::fs::create_dir(place.join("backup")).expect("a directory");
        store.truncate().expect("written");
        let copy = |from: &Path, to: &Path| {
            for name in [DATABASE, STORE_KEY, SIGNING_KEY] {
                std::fs::copy(from.join(name), to.join(name)).expect("copied");
            }
        };
        copy(&data, &place.join("backup"));

        let act = store.erasure(&john, person_code(&store.keys, &john), false).expect("the acts");
        assert_eq!(act.blanks().len(), johns.len());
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
            assert!(!repeated().contains(&no) && !stops.join("repeated.log-before-7").exists());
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
                place: None,
                all: Some(false),
                heard: None,
                said: None,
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
                heard: None,
                through: None,
            },
            Act::TakenFor { session: "ses".to_owned(), party: 0, person: id.clone(), again: false },
            Act::NoStaff { person: id },
        ]
    }

    #[test]
    fn the_journal_says_what_is_to_be_done_after_the_release_of_a_backup() {
        let place = std::env::temp_dir().join(format!("consent-released-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let (data, stops) = (place.join("data"), place.join("stops"));
        init(&data, &stops, SigningAlgorithm::MlDsa87).expect("the directories");
        std::fs::write(stops.join("stops.log"), "1 - x y\n").expect("written");
        let mut store = Store::open(&data, &stops, false).expect("a store");
        assert!(store.closed.is_some());
        let done = store.release(
            1000,
            &Order {
                by: "A. Clerk",
                reason: "asked",
                database: Some(DatabaseWord::Restored),
                ..Order::default()
            },
        );
        assert!(done.is_ok());
        let sql = "SELECT act FROM staff_act ORDER BY seq DESC LIMIT 1";
        let act: Vec<u8> = store.db.query_row(sql, [], |row| row.get(0)).expect("an act");
        let act = unseal(&store.keys.fields, "staff", &act).expect("the act");
        let act: Value = serde_json::from_slice(&act).expect("JSON");
        assert_eq!((&act["database"], &act["detail"]), (&json!("restored"), &json!(LOST_SINCE)));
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
            place: None,
            all: Some(false),
            heard: None,
            said: None,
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

    /// An act that nobody can read says of no blank line that it blanked it, and hides none.
    #[test]
    fn a_blank_act_is_told_also_beside_one_that_cannot_be_read() {
        let keys = StoreKeys::new(&[7; 32]);
        let line = |number, act| Line { number, act, hash: [0; 48], mac: [0; 48] };
        let sealed = |text: &[u8]| Some(seal(&keys.fields, "stop", text).expect("sealed"));
        let aged = serde_json::to_vec(&Act::Aged { blanks: vec![3] }).expect("a text");
        // One that is no act, and one that this key did not seal.
        for unread in [sealed(b"no act"), Some(vec![0; 60])] {
            let mut lines = vec![line(1, None), line(2, unread), line(3, None)];
            assert_eq!(unlisted(&keys, &lines), [1, 3]);
            assert!(!blanks_are_listed(&keys, &lines));
            lines.push(line(4, sealed(&aged)));
            assert_eq!(unlisted(&keys, &lines), [1]);
            assert!(!blanks_are_listed(&keys, &lines));
        }
    }
}
