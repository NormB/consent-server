// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The power goes while the acts of a request are written. Then the stop log has the first of them,
//! and the database none. The server starts with that, and gets the same request again. It must not
//! allow more then, and must not have lost a no, than after the request alone.
//!
//! [`Cuts`] tries that with each request of a server that writes two acts or more. Every server of
//! the tests does so if `CONSENT_CUT` is set. Its value is from how many databases of before all of it is
//! looked at once more: what the acts say is clearest in one that did not hear the request.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

use super::{Files, SeqCst, Server, Time, copy_files, directory};

/// A test, and a no that an older copy may lack in it after a cut. The second report of the yes gets
/// `said-before` there, because its first act is a no for that copy. So no yes is filed, and nothing is
/// for less. A later yes counts.
const KNOWN: [(&str, &str); 1] =
    [("what_0_2_1_wrote_means_the_same_after_the_update", "no: transcribe ")];

/// What a server has. Of the first kind a cut may leave less, and of the second kind more.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Found {
    allows: BTreeSet<String>,
    stops: BTreeSet<String>,
    /// The calls that are still there.
    calls: BTreeSet<String>,
}

/// What was written down about one request.
#[derive(Debug, Default, Clone, Copy)]
pub struct Count {
    pub requests: usize,
    pub most_acts: usize,
}

#[derive(Debug, Default)]
pub struct Cuts {
    /// The data and the stop log before each of the last requests.
    before: VecDeque<Before>,
    /// From how many of them it looks again.
    pub depth: usize,
    /// How often each kind of request was cut off.
    pub counts: BTreeMap<String, Count>,
}

#[derive(Debug)]
pub struct Before {
    place: PathBuf,
    stops: String,
}

impl Drop for Before {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.place);
    }
}

/// A request as it is sent.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub role: &'a str,
    pub method: &'a str,
    pub path: &'a str,
    pub body: &'a Value,
}

impl Request<'_> {
    /// What kind of request it is, without the names in it.
    fn kind(&self) -> String {
        let is_name = |part: &str| part.contains('_') || part.parse::<u64>().is_ok();
        let parts = self.path.split('/').map(|part| if is_name(part) { "ID" } else { part });
        format!("{} {}", self.method, parts.collect::<Vec<_>>().join("/"))
    }
}

fn stops_of(place: &Path) -> String {
    std::fs::read_to_string(place.join("stop-log").join("stops.log")).unwrap_or_default()
}

/// Whether this stop log goes on with that one. A later deletion can have made acts of it blank.
fn goes_on(now: &str, before: &str) -> bool {
    let code = |line: &str| line.rsplit(' ').next().map(ToOwned::to_owned);
    let count = before.lines().count();
    count == 0 || now.lines().nth(count - 1).and_then(code) == before.lines().last().and_then(code)
}

fn read(place: &Path) -> Connection {
    let path = place.join("data").join("consent.sqlite");
    Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("the database")
}

fn texts(database: &Connection, sql: &str) -> Vec<String> {
    let mut statement = database.prepare(sql).expect(sql);
    let found = statement.query_map([], |row| row.get(0)).expect("an answer");
    found.collect::<Result<_, _>>().expect("texts")
}

/// The purposes of the rules.
fn purposes(place: &Path) -> Vec<String> {
    let rules = std::fs::read_to_string(place.join("rules.toml")).expect("the rules");
    let names = rules.lines().filter_map(|line| line.trim().strip_prefix("[purpose."));
    names.filter_map(|name| name.split(']').next()).map(ToOwned::to_owned).collect()
}

impl Cuts {
    pub fn from_so_many(depth: usize) -> Mutex<Self> {
        Mutex::new(Self { depth, ..Self::default() })
    }
    /// Keeps what there is before a request.
    pub fn before(&mut self, files: &Files) {
        let place = directory("cut-before");
        for name in ["data", "stop-log"] {
            copy_files(&files.place.join(name), &place.join(name));
        }
        for name in ["rules.toml", "tokens.toml", "server-name"] {
            if files.place.join(name).exists() {
                std::fs::copy(files.place.join(name), place.join(name)).expect("copied");
            }
        }
        let stops = stops_of(&place);
        self.before.push_back(Before { place, stops });
        while self.before.len() > self.depth + 1 {
            self.before.pop_front();
        }
    }

    /// Does the request again, once whole and once for each number of acts that a cut can leave.
    pub fn after(&mut self, server: &Server, request: Request<'_>) {
        let before = self.before.back().expect("what there was");
        let now = stops_of(&server.files.place);
        if !goes_on(&now, &before.stops) {
            return;
        }
        let count = before.stops.lines().count();
        let acts: Vec<&str> = now.split_inclusive('\n').skip(count).collect();
        if acts.len() < 2 {
            return;
        }
        // All of them at once, and the first one is whole.
        let this = &*self;
        let mut all: Vec<_> = std::thread::scope(|scope| {
            let runs: Vec<_> = (0..=acts.len())
                .map(|number| {
                    let acts = &acts[..number];
                    scope.spawn(move || this.run(server, request, acts))
                })
                .collect();
            runs.into_iter().map(|run| run.join().expect("no panic")).collect()
        });
        let Some(whole) = all.remove(0) else { return };
        let one = self.counts.entry(request.kind()).or_default();
        one.requests += 1;
        one.most_acts = one.most_acts.max(acts.len());
        for (number, cut) in (1..).zip(all) {
            let what = format!("{number} of {} acts of {request:?}", acts.len());
            let cut = cut.unwrap_or_else(|| panic!("closed after {what}"));
            for (at, (cut, whole)) in cut.iter().zip(&whole).enumerate() {
                let (Some(cut), Some(whole)) = (cut, whole) else {
                    assert!(whole.is_none(), "closed after {what}, in database {at}");
                    continue;
                };
                let more: Vec<_> = cut.allows.difference(&whole.allows).collect();
                // A call that is too old goes at the next start, and with it all that was said in it.
                let is_gone = |stop: &&String| {
                    whole.calls.difference(&cut.calls).any(|call| stop.contains(call.as_str()))
                };
                let lost = whole.stops.difference(&cut.stops).filter(|stop| !is_gone(stop));
                let name = std::thread::current().name().unwrap_or_default().to_owned();
                let is_known = |stop: &&String| {
                    at > 0 && KNOWN.iter().any(|(test, no)| name == *test && stop.starts_with(no))
                };
                let lost: Vec<_> = lost.filter(|stop| !is_known(stop)).collect();
                if more.is_empty() && lost.is_empty() {
                    continue;
                }
                let what = format!("{what}, in database {at}: more {more:?}, lost {lost:?}");
                let Ok(file) = std::env::var("CONSENT_CUT_LIST") else { panic!("{what}") };
                let file = std::fs::OpenOptions::new().create(true).append(true).open(file);
                let line = format!("{name}: {what}\n");
                std::io::Write::write_all(&mut file.expect("the list"), line.as_bytes())
                    .expect("written");
            }
        }
    }

    /// Starts a server on what there was with these acts, and sends the request. Returns what it has
    /// then, and what each database of before has with its stop log. `None` is one that is closed.
    fn run(
        &self,
        server: &Server,
        request: Request<'_>,
        acts: &[&str],
    ) -> Option<Vec<Option<Found>>> {
        let before = self.before.back().expect("what there was");
        let known: BTreeSet<String> =
            texts(&read(&before.place), "SELECT id FROM session").into_iter().collect();
        let place = directory("cut");
        copy_files(&before.place, &place);
        let stops = place.join("stop-log").join("stops.log");
        std::fs::write(stops, before.stops.clone() + &acts.concat()).expect("written");
        let files = Files { place, tokens: server.files.tokens.clone() };
        let offset = server.time.offset.load(SeqCst).into();
        let time = Time { offset, is_own: server.time.is_own };
        let mut side = Server::beside(files, time, server.stir.clone(), server.is_plain);
        if !side.is_ready() {
            return None;
        }
        let _ = side.client(request.role).request(request.method, request.path, request.body);
        let mut found = vec![Some(look(&side, &known))];
        for older in self.before.iter().rev().skip(1) {
            let now = stops_of(&side.files.place);
            if !goes_on(&now, &older.stops) {
                break;
            }
            side.restart(|files| {
                std::fs::remove_dir_all(files.place.join("data")).expect("removed");
                copy_files(&older.place.join("data"), &files.place.join("data"));
            });
            found.push(side.is_ready().then(|| look(&side, &known)));
        }
        Some(found)
    }
}

/// What this server allows, and what it keeps of each no.
fn look(server: &Server, known: &BTreeSet<String>) -> Found {
    let place = &server.files.place;
    let mut found = Found::default();
    let calls = texts(&read(place), "SELECT id FROM session WHERE NOT removed ORDER BY began DESC");
    found.calls.extend(calls.iter().cloned());
    for call in calls.iter().filter(|call| known.contains(*call)).take(4) {
        for purpose in purposes(place) {
            for detail in ["full", "summary"] {
                let body = json!({
                    "purpose": purpose, "session": call, "detail": detail, "used_by": "a test",
                });
                let answer = server.client("recorder").request("POST", "/v1/decisions", &body);
                let Ok(answer) = answer else { continue };
                if answer["allow"] == true {
                    found.allows.insert(format!("{call} {purpose} {detail}"));
                }
                for basis in answer["other_basis"].as_array().into_iter().flatten() {
                    found.allows.insert(format!("{call} {purpose} {}", basis["name"]));
                }
            }
        }
    }
    let database = read(place);
    let mut all = |is_stop: bool, what: &str, sql: &str| {
        let texts = texts(&database, sql).into_iter().map(|text| {
            // A call that begins with the request has another name each time.
            let words = text.split(' ').map(|word| {
                if word.starts_with("ses_") && !known.contains(word) { "new" } else { word }
            });
            format!("{what}: {}", words.collect::<Vec<_>>().join(" "))
        });
        if is_stop { found.stops.extend(texts) } else { found.allows.extend(texts) }
    };
    let record = "r.purpose || ' ' || coalesce(r.session, '-') || ' ' || coalesce(r.party, '-')
        || ' ' || coalesce(r.person, '-') || ' ' || coalesce(e.body ->> '$.record.detail', '-')
        FROM record r JOIN event e USING (seq) WHERE e.body ->> '$.record.answer'";
    let whose =
        "coalesce(session, '-') || ' ' || coalesce(party, '-') || ' ' || coalesce(person, '-')";
    for (is_stop, what, sql) in [
        (true, "no", format!("SELECT {record} <> 'given'")),
        (false, "yes", format!("SELECT {record} = 'given' AND NOT void AND ends_for IS NULL")),
        (true, "dispute", format!("SELECT {whose} FROM dispute WHERE closed IS NULL")),
        (true, "objection", format!("SELECT {whose} FROM objection WHERE overruled IS NULL")),
        (true, "deleted", "SELECT id FROM session WHERE deleted OR removed".into()),
        (true, "on hold", "SELECT id || ' ' || hold FROM session WHERE hold IS NOT NULL".into()),
        (true, "in doubt", "SELECT id FROM session WHERE doubt".into()),
        (
            true,
            "to delete",
            "SELECT session || ' ' || deleted || ' ' || erased FROM recording".into(),
        ),
        (true, "stopped", "SELECT person || ' ' || hex(search) FROM contact WHERE stopped".into()),
        (true, "unsure", "SELECT id FROM person WHERE unsure".into()),
        (
            false,
            "contact",
            "SELECT person || ' ' || hex(search) FROM contact
                WHERE NOT stopped AND NOT unsure AND ended IS NULL"
                .into(),
        ),
        (false, "person", "SELECT id FROM person".into()),
        (false, "asked", "SELECT DISTINCT person FROM asked WHERE state = 'waiting'".into()),
    ] {
        all(is_stop, what, &sql);
    }
    // What waits for somebody. Who joins twice has one line more, so the place on it says nothing.
    for text in texts(&database, "SELECT person || ' ' || words FROM mark") {
        let (person, words) = text.split_once(' ').expect("two words");
        let words: Value = serde_json::from_str(words).expect("a mark");
        for (name, value) in words.as_object().expect("an object") {
            match (name.as_str(), value) {
                ("lines", lines) => {
                    for line in lines.as_array().expect("lines") {
                        found.stops.insert(format!("waits: {person} {}", line[0]));
                    }
                }
                ("purposes", purposes) => {
                    for purpose in purposes.as_array().expect("purposes") {
                        found.stops.insert(format!("waits: {person} {purpose}"));
                    }
                }
                (name, Value::Bool(true)) => {
                    found.stops.insert(format!("waits: {person} {name}"));
                }
                _ => {}
            }
        }
    }
    found
}
