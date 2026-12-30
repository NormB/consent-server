// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! One check of the rule above all others, for tests: no yes goes out if a no is later than the yes
//! that it rests on (SRV-234). A yes is as late as it was said, not as it came.
//!
//! It keeps its own list of all that was said to the server, with the answers. The journal and the
//! stop log cannot be that list. They forget on purpose, they begin anew after a restore, and what
//! was refused or left out by mistake is not in them. So before a yes goes out, the whole list is
//! read from its first line, without an index, and nothing of it is taken from the database.
//!
//! It also knows by itself what a restore takes away and what a closed server was told beside it. For
//! that it keeps what each copy, the database and the stop log have to have, by the requests alone: see
//! [`Files`]. So it finds the calls of which there are two stories without asking the server.
//!
//! What it takes from the server, as nobody else can know it: that a no is not in the stop log yet
//! (`second_copy`), that the data of a call is gone (`own_data`, or an objection without a name), that a
//! line was there `already`, whose a dispute is that came from a message, that a number is kept, that a
//! release ended each yes (`database`), and at a start that the server is closed. The tests count these.
//!
//! It is slow, and its file has the names and numbers of people. No released program has it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use consent::{About, Level, Parties, Purpose, Rules};
use serde_json::{Value, json};

use crate::error::Refusal;
use crate::members::Tree;
use crate::model::DAY_MS;
use crate::service::Outcome;

/// How late a yes can come, in milliseconds.
const LATE_MS: u64 = 10_000;

/// The clock of a request is read before that of its entry. Less than this between two times is
/// nothing that somebody was recorded in.
const APART_MS: u64 = 2_000;

/// A call that is not older has all of its data, whatever its records say. The rules of the tests keep
/// call data for 5 days and records for 10.
const YOUNG_MS: u64 = 4 * DAY_MS;

/// What is about one call goes out of the stop log when that is older than the longest yes and the days
/// for records. No copy has a yes from then that still counts, so nobody needs it. The days between
/// here and there are nobody's: a deed of them is not looked at.
const AGED_MS: u64 = 370 * DAY_MS;

/// The places in the list of whatever names each line, for those with a link.
type Links = BTreeSet<(String, usize, usize)>;

/// The list of what was said.
pub(crate) struct Witness {
    path: PathBuf,
    /// The lock is held for a whole request, so their order is clear.
    list: Mutex<List>,
}

impl std::fmt::Debug for Witness {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Witness").field("path", &self.path).finish_non_exhaustive()
    }
}

/// What was read of the list until now, and what follows from it.
#[derive(Default)]
struct List {
    entries: Vec<Entry>,
    /// Where the next line begins.
    end: u64,
    told: Option<Told>,
}

/// What the server said: its answer, or the status, the code and the text of a refusal, and the
/// answer about a stop that was filed beside it.
type Said = Result<Value, (u16, String, String, Value)>;

/// A request and what became of it.
struct Entry {
    number: usize,
    /// The clock of the server when it came.
    now: u64,
    method: String,
    path: String,
    body: Tree,
    /// `None` if the process ended before there was an answer. Then nobody was told anything.
    answer: Option<Said>,
}

/// A person with the number of the request that filed them. After an erasure the same id is
/// somebody new.
type Person = (String, usize);

/// Why a line has a name no more.
#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// The name could not be stored. What was said for all calls until then counts.
    NotStored,
    Erased,
    /// Staff found that it was somebody else.
    Closed,
}

/// A name that a line had.
#[derive(Clone)]
struct Name {
    person: Person,
    /// Whether the switchboard had this member of staff logged in.
    has_login: bool,
    /// Whether anything shows that it is this person: the login, a confirmation or a signed number.
    is_linked: bool,
    /// Whether they were off file since a release. Then the call goes on without the name.
    is_away: bool,
    /// The number of the request that said it.
    number: usize,
    end: Option<(usize, End)>,
}

#[derive(Clone, Default)]
struct Line {
    names: Vec<Name>,
    has_left: bool,
    is_human: bool,
    joined: u64,
    /// When it was reported that they had left. Until then nobody else could know.
    left: Option<u64>,
    /// When they left, by that report. Nobody was recorded with them after it.
    left_said: Option<u64>,
}

/// Whom a no is about, besides the line on which it was said.
#[derive(Clone)]
enum Reach {
    Line,
    Call(Person),
    All(Person),
}

impl Reach {
    const fn person(&self) -> Option<&Person> {
        match self {
            Self::Line => None,
            Self::Call(person) | Self::All(person) => Some(person),
        }
    }
}

#[derive(Clone)]
struct No {
    number: usize,
    time: u64,
    /// When it was said, as far as an interval is asked for: the earlier of the time in the request
    /// and that of the request.
    said: u64,
    /// The call of which it is an answer. Then its time is that of the switchboard.
    here: Option<String>,
    line: (String, usize),
    /// `None` is each purpose, and each recipient.
    purpose: Option<String>,
    recipient: Option<String>,
    reach: Reach,
    /// The stop log has it. The answer said so if not, and then a restore can lose it.
    is_kept: bool,
    /// The clock was ahead when it was said. With this request staff said that it is right again, at
    /// this time, so it was said before that.
    settled: Option<(usize, u64)>,
}

#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone)]
struct Yes {
    number: usize,
    /// When it was said, by the clock of the switchboard. For one by a code: when it was asked for,
    /// by the clock of the server.
    said: u64,
    /// When the server filed it.
    filed: u64,
    /// A confirmation does not say how its records are called.
    handle: Option<String>,
    line: (String, usize),
    purpose: String,
    recipient: Option<String>,
    person: Option<Person>,
    is_for_all: bool,
    /// Until when, if the request said for how many days, and for how much.
    until: Option<u64>,
    detail: Option<String>,
    /// It was somebody else.
    is_void: bool,
    /// The database of now has it: a restore takes yeses away.
    is_there: bool,
    /// It came with the files that an earlier version made. Of these only the order counts.
    is_old: bool,
}

impl Yes {
    /// It was said after this no, and came after it. Each clock of a switchboard can differ from ours
    /// by ten seconds.
    fn is_after(&self, no: &No) -> bool {
        let apart = match &no.here {
            // One without a handle is by a code, and has the time of the server.
            Some(_) if self.handle.is_none() => LATE_MS,
            Some(call) if *call == self.line.0 => 0,
            Some(_) => 2 * LATE_MS,
            None => LATE_MS,
        };
        let apart = if self.is_old { 0 } else { apart };
        let settled = no.settled.filter(|(number, _)| self.number > *number);
        let time = settled.map_or(no.time, |(_, time)| time);
        self.number > no.number && self.said > time + apart
    }

    /// Whether this later one was for less. Then the other one ended with it, also if this one is
    /// over or lost.
    fn has_cut_down(&self, yes: &Self) -> bool {
        // The times are those of the requests, which are not quite those of the server.
        let is_shorter = self.until.zip(yes.until).is_some_and(|(a, b)| a + 60_000 < b);
        self.number > yes.number
            && !self.is_void
            && (is_shorter || (self.is_summary() && !yes.is_summary()))
            && (&self.purpose, &self.recipient) == (&yes.purpose, &yes.recipient)
            && (self.is_for_all, &self.person) == (yes.is_for_all, &yes.person)
            && (self.is_for_all || self.line == yes.line)
    }

    fn is_summary(&self) -> bool {
        self.detail.as_deref() == Some("summary")
    }

    /// Of two answers of one line with the same time nobody can say which was the last one, so it holds
    /// only for what the other one allows too.
    fn narrow(&mut self, other: &Self) {
        let has_its_time = (self.said, &self.line) == (other.said, &other.line)
            && (&self.purpose, &self.recipient) == (&other.purpose, &other.recipient)
            && (self.is_for_all, &self.person) == (other.is_for_all, &other.person)
            && (self.handle.is_some() && other.handle.is_some())
            && (other.is_there && !other.is_void && !other.is_old);
        if has_its_time {
            self.until = self.until.into_iter().chain(other.until).min();
            if other.is_summary() {
                self.detail.clone_from(&other.detail);
            }
        }
    }

    /// The same record for the same: this one changes nothing.
    fn is_again(&self, earlier: &Self) -> bool {
        self.handle.is_some()
            && self.handle == earlier.handle
            && (earlier.is_there && !earlier.is_void)
            && (self.until, self.is_summary()) == (earlier.until, earlier.is_summary())
    }
}

#[derive(Clone)]
struct Dispute {
    /// The request that opened it.
    number: usize,
    line: (String, usize),
    /// Without one it is about the line alone.
    person: Option<Person>,
    /// The one call that it is about.
    call: Option<String>,
    opened: u64,
    is_open: bool,
}

/// Somebody does not want that call data is kept without a yes.
#[derive(Clone)]
struct Objection {
    number: usize,
    /// Its name, if the server said it.
    id: Option<String>,
    line: (String, usize),
    /// Then it is for all of their calls.
    person: Option<Person>,
}

type Spot = (String, usize);

/// What a deed says about a line.
#[derive(Clone, PartialEq, Eq)]
enum Says {
    /// Something, and not who is there.
    Nothing,
    /// The name that it has, once more.
    Again(String),
    /// This name.
    Name(String),
    /// That somebody is there, or that it was not this one.
    Who(Option<String>),
}

impl Says {
    /// Who is there, if it says that.
    const fn name(&self) -> Option<&String> {
        match self {
            Self::Again(name) | Self::Name(name) => Some(name),
            Self::Nothing | Self::Who(_) => None,
        }
    }
}

/// What a deed does to a database that does not have it.
#[derive(Clone, PartialEq, Eq)]
enum Does {
    Nothing,
    Disputes,
    Objects,
    Joins,
    Names,
    Leaves,
    /// Staff found that it was somebody else.
    Unnames,
    Erases,
    /// A contact is on file, is there no more, or gets no more messages.
    Adds(String),
    Ends(String),
    Stops(String),
}

/// One thing that a request has the server write into both files. A request can do more than one, and
/// of those that change nothing any more, or of which that is not sure, there is none here: then less
/// is found, and nothing wrong.
#[derive(Clone)]
struct Deed {
    number: usize,
    /// Whom it is about.
    person: Option<String>,
    /// It has their name, so it goes when they are erased.
    is_named: bool,
    /// It goes when this call is deleted.
    call: Option<String>,
    lines: Vec<(Spot, Says)>,
    does: Does,
    /// The server was closed when it was told this.
    is_to_closed: bool,
    /// The no or the objection that it is, as in [`Files::has_said`].
    said: Option<(&'static str, String)>,
}

impl Deed {
    /// Whether this contact is not the same one after it.
    fn makes_new(&self, id: &str, number: &str) -> bool {
        self.person.as_deref() == Some(id)
            && match &self.does {
                Does::Adds(one) | Does::Ends(one) => one == number,
                Does::Erases => true,
                _ => false,
            }
    }
}

/// What the database has, by the deeds that were done in it. A stop log is a list of deeds alone.
#[derive(Clone, Default)]
struct Files {
    /// The places of the deeds in the list of all, and whether their text is gone.
    deeds: BTreeMap<usize, bool>,
    /// The name that each line of each call has.
    lines: BTreeMap<String, Vec<Option<String>>>,
    left: BTreeSet<Spot>,
    children: BTreeSet<Spot>,
    /// Lines of which the answer does not say whether the name was taken.
    vague: BTreeSet<Spot>,
    /// Each contact with its person, and whether it gets no more messages.
    contacts: BTreeMap<(String, String), bool>,
    /// Who said no, or objected: the same again may be no new deed.
    has_said: BTreeSet<(&'static str, String)>,
}

/// What is known of somebody whom a release took off file.
#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone)]
struct Waits {
    /// They wanted no more messages.
    has_stopped: bool,
    has_dispute: bool,
    objects: bool,
    /// Nobody has put them on file since.
    is_away: bool,
}

/// What a contact was asked in a call.
#[derive(Clone)]
struct Asked {
    code: String,
    time: u64,
    line: (String, usize),
    person: Person,
    items: Vec<(String, Option<String>, bool)>,
    /// They are to say that it is their line.
    is_for_link: bool,
}

impl Asked {
    /// After a release with a backup no code is good.
    fn is_answer(&self, text: &str) -> bool {
        !self.code.is_empty() && text.contains(&self.code)
    }
}

/// All that the list says, in its order.
#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone)]
struct Told {
    rules: Rules,
    /// All of this as it was when a copy was made.
    then: BTreeMap<String, Box<Self>>,
    /// How many entries it has seen.
    count: usize,
    /// The rules have an end for what is stored. Only then a clock can be too late to be believed.
    has_end: bool,
    /// The time of the request that is read.
    raw: u64,
    /// The time of the request that is read, as the server takes it: a clock that is a week later
    /// than the last request is not believed until somebody says so.
    now: u64,
    /// The Call-IDs of each call.
    call_ids: BTreeMap<String, BTreeSet<String>>,
    /// When the switchboard said of a call that it is over.
    ended: BTreeMap<String, u64>,
    /// The calls that a release has to put in doubt, because the clock was ahead.
    odd: BTreeSet<String>,
    /// Each with the number of the request that filed them, and whether they are staff.
    people: BTreeMap<String, (usize, bool)>,
    /// The addresses of each.
    contacts: BTreeMap<String, Vec<String>>,
    calls: BTreeMap<String, Vec<Line>>,
    noes: Vec<No>,
    yeses: Vec<Yes>,
    disputes: BTreeMap<String, Dispute>,
    /// The names of the disputes that came from one NO, as long as one of them is open.
    among: BTreeMap<usize, BTreeSet<String>>,
    /// The lines whose name each closed dispute took.
    closed: BTreeMap<usize, Vec<(String, usize)>>,
    references: BTreeMap<String, (String, usize)>,
    asked: Vec<Asked>,
    deleted: BTreeSet<String>,
    /// The calls that staff keep.
    held: BTreeSet<String>,
    /// The calls that the server knew while something kept them, and what that was.
    kept: BTreeMap<String, String>,
    /// Those of which the server said that the data is gone.
    removed: BTreeMap<String, usize>,
    /// What each copy of the database has: the places of the yeses in the list above, and the
    /// lines with a link.
    copies: BTreeMap<String, (BTreeSet<usize>, Links)>,
    /// How many stops a restore took away after an answer that said so.
    lost: usize,
    /// Calls that somebody joined whom the server did not add.
    lacks_somebody: BTreeSet<String>,
    objections: Vec<Objection>,
    /// When each call began.
    began: BTreeMap<String, u64>,
    /// All deeds, in their order.
    deeds: Vec<Deed>,
    /// What the database of now has to have, that of each copy, and the stop log.
    files: Files,
    files_of: BTreeMap<String, Files>,
    log: BTreeMap<usize, bool>,
    /// Since the last start the server takes noes only, and writes no stop log.
    is_closed: bool,
    /// How much of the stop log a server that closed at its start has done before that is not known.
    is_part_done: bool,
    /// The test says that this was nothing which the copy lacks.
    is_whole: bool,
    /// A release got no answer. What it has done the next one does not name again.
    is_half_done: bool,
    /// The list has all that this server was ever asked.
    is_all: bool,
    /// Why nobody can say yes in these calls any more.
    doubt: BTreeMap<String, String>,
    waits: BTreeMap<String, Waits>,
    /// The last request that put somebody on file again after a release. Each no of before is said
    /// again in it, and for the lines that get the name later it counts from then.
    back: BTreeMap<String, usize>,
    /// The last request that opened a closed server.
    released: usize,
    /// The numbers that sent STOP while they were nobody's, or while the server was closed: when that
    /// was, and whether the answer was that it is kept.
    stopped: BTreeMap<String, (u64, bool)>,
    /// Whom the last request could have a message sent to, and which numbers of theirs had stopped.
    last_asked: Option<(String, BTreeSet<String>)>,
    /// What the server said that cannot be, by itself.
    wrong: Vec<String>,
    /// What the last release found, with its request, for the counts of the test.
    found: Option<(usize, Value)>,
}

/// The one value with this name. `Err` if it is there in more than one form.
fn one<'a>(body: &'a Tree, name: &str) -> Result<Option<&'a Value>, ()> {
    let mut found = body.all(name).filter_map(Tree::value).filter(|value| !value.is_null());
    let first = found.next();
    if found.any(|other| Some(other) != first) { Err(()) } else { Ok(first) }
}

fn text(body: &Tree, name: &str) -> Option<String> {
    one(body, name).ok().flatten().and_then(Value::as_str).map(ToOwned::to_owned)
}

/// A purpose or a recipient of a stop. One that cannot be read is each of them.
fn word(body: &Tree, name: &str) -> Option<String> {
    text(body, name).filter(|word| word.parse::<Purpose>().is_ok())
}

fn place(body: &Tree) -> Option<usize> {
    let place = one(body, "party").ok().flatten()?.as_u64()?;
    usize::try_from(place).ok()
}

impl Line {
    fn name(&self) -> Option<&Name> {
        self.names.last().filter(|name| name.end.is_none())
    }

    /// Whether it is this person's line now, as far as anybody can show.
    fn is_surely(&self, person: &Person) -> bool {
        self.name().is_some_and(|name| name.person == *person && name.is_linked)
    }
}

impl Told {
    fn new((rules, has_end): (Rules, bool)) -> Self {
        Self {
            rules,
            then: BTreeMap::new(),
            count: 0,
            has_end,
            raw: 0,
            now: 0,
            call_ids: BTreeMap::new(),
            ended: BTreeMap::new(),
            odd: BTreeSet::new(),
            people: BTreeMap::new(),
            contacts: BTreeMap::new(),
            copies: BTreeMap::new(),
            lost: 0,
            calls: BTreeMap::new(),
            noes: Vec::new(),
            yeses: Vec::new(),
            disputes: BTreeMap::new(),
            among: BTreeMap::new(),
            closed: BTreeMap::new(),
            references: BTreeMap::new(),
            asked: Vec::new(),
            deleted: BTreeSet::new(),
            held: BTreeSet::new(),
            kept: BTreeMap::new(),
            removed: BTreeMap::new(),
            lacks_somebody: BTreeSet::new(),
            objections: Vec::new(),
            began: BTreeMap::new(),
            deeds: Vec::new(),
            files: Files::default(),
            files_of: BTreeMap::new(),
            log: BTreeMap::new(),
            is_closed: false,
            is_part_done: false,
            is_whole: false,
            is_half_done: false,
            is_all: false,
            doubt: BTreeMap::new(),
            waits: BTreeMap::new(),
            back: BTreeMap::new(),
            released: 0,
            stopped: BTreeMap::new(),
            last_asked: None,
            wrong: Vec::new(),
            found: None,
        }
    }

    /// Goes on with what is new.
    fn go_on(&mut self, entries: &[Entry]) {
        for entry in &entries[self.count..] {
            self.see(entry);
            self.store(entry);
        }
        self.count = entries.len();
    }

    fn line(&self, call: &str, place: usize) -> Option<&Line> {
        self.calls.get(call)?.get(place)
    }

    fn person(&self, id: Option<&str>) -> Option<Person> {
        let id = id?;
        self.people.get(id).map(|(born, _)| (id.to_owned(), *born))
    }

    /// The person whom a stop from this line reaches in all calls: staff only with a login. A closed
    /// server takes no login, so there the name is enough.
    fn reached(&self, call: &str, place: usize) -> Option<Person> {
        let name = self.line(call, place)?.name()?;
        let is_staff = self.people.get(&name.person.0).is_some_and(|(_, is_staff)| *is_staff);
        let is_theirs = !is_staff || name.has_login || self.is_closed;
        (is_theirs && !name.is_away).then(|| name.person.clone())
    }

    /// Whom a stop from this line reaches. In its own call it is one of each line with this name.
    fn reach(&self, call: &str, place: usize, is_for_all: bool) -> Reach {
        if is_for_all && let Some(person) = self.reached(call, place) {
            return Reach::All(person);
        }
        let name = self.line(call, place).and_then(Line::name);
        name.map_or(Reach::Line, |name| Reach::Call(name.person.clone()))
    }

    #[expect(clippy::too_many_lines, reason = "one arm for each request")]
    fn see(&mut self, entry: &Entry) {
        match entry.method.as_str() {
            "copy" => return self.copy(&entry.path),
            "restore" => return self.restore(&entry.path),
            _ => {}
        }
        let Some(answer) = &entry.answer else {
            // The process ended in the middle of a release.
            self.is_half_done |= self.is_closed && entry.path == "/v1/release";
            return;
        };
        let (number, body) = (entry.number, &entry.body);
        let is_release = entry.path == "/v1/release" && answer.is_ok();
        if is_release && answer.as_ref().is_ok_and(|answer| answer["database"] == "restored") {
            self.end_all();
        }
        self.raw = entry.now;
        if is_release && entry.now < self.now {
            self.set_back(number, entry.now);
        }
        // An entry of the server can be some milliseconds later than its request.
        let is_near = entry.now <= self.now + 7 * DAY_MS + 1000;
        if is_release || self.now == 0 || !self.has_end || is_near {
            self.now = self.now.max(entry.now);
        }
        if answer.as_ref().is_ok_and(|answer| answer["second_copy"] == true) {
            // What the log could not take before has gone there first.
            self.noes.iter_mut().for_each(|no| no.is_kept = true);
        }
        let good = answer.as_ref().ok();
        // Whoever has no right to say it said nothing, and an error of the server is no promise.
        let is_said = match answer {
            Ok(_) => true,
            Err((status, code, ..)) => {
                matches!(status, 400 | 409) && code != "removed"
                    || (*status == 404 && code == "unknown-person")
            }
        };
        let path: Vec<&str> = entry.path.trim_start_matches('/').split('/').collect();
        let asked = match path[..] {
            ["v1", "decisions"] => text(body, "session"),
            ["v1", "sessions", call, "agreed"] => Some(call.to_owned()),
            _ => None,
        };
        if let Some(call) = asked {
            let is_unknown = answer.as_ref().is_err_and(|(_, code, ..)| code == "unknown-session");
            let is_held = good.is_some_and(|answer| answer["held"] == true);
            self.keeps(number, &call, is_unknown, is_held);
        }
        match (entry.method.as_str(), &path[..]) {
            ("PUT", ["v1", "people", id]) if good.is_some() => {
                let is_staff = one(body, "staff") == Ok(Some(&Value::Bool(true)));
                let born = self.people.get(*id).map_or(number, |(born, _)| *born);
                let is_asked_again = good.is_some_and(|answer| answer["ask_again"] == true);
                if is_asked_again {
                    // A release took them off file, so no NO since then was about them.
                    let released = self.released;
                    self.disputes.retain(|name, _| {
                        let of_message =
                            name.strip_prefix('#').and_then(|name| name.split_once('-'));
                        let since = of_message.and_then(|(at, _)| at.parse::<usize>().ok());
                        !(name.ends_with(&format!("-{id}"))
                            && since.is_some_and(|at| at > released))
                    });
                    self.merge_disputes(number, Some(&((*id).to_owned(), born)));
                }
                self.is_back(number, &((*id).to_owned(), born), is_asked_again);
                self.people.insert((*id).to_owned(), (born, is_staff));
                let contacts = body.all("contacts").flat_map(Tree::items);
                let contacts = contacts.filter_map(|one| text(one, "value")).collect();
                self.contacts.insert((*id).to_owned(), contacts);
            }
            ("POST", ["v1", "release"])
                if good.is_some() && body.all("two_stories").next().is_some() =>
            {
                self.merge_disputes(number, None);
            }
            ("DELETE", ["v1", "people", id]) if good.is_some() => self.erase(number, id),
            ("POST", ["v1", "sessions", call, "hold"]) if good.is_some() => {
                self.held.insert((*call).to_owned());
            }
            ("POST", ["v1", "sessions", call, "hold", "end"]) if good.is_some() => {
                self.held.remove(*call);
            }
            ("POST", ["v1", "sessions", call, "end"]) if good.is_some() => {
                self.ended.entry((*call).to_owned()).or_insert(self.now);
            }
            ("POST", ["v1", "sessions"]) => {
                let Some(call) = good.and_then(|answer| answer["session"].as_str()) else { return };
                self.calls.insert(call.to_owned(), Vec::new());
                self.began.insert(call.to_owned(), self.now);
                let ids = body.all("call_ids").flat_map(Tree::items);
                let ids = ids.filter_map(|id| id.value()?.as_str());
                self.call_ids.insert(call.to_owned(), ids.map(ToOwned::to_owned).collect());
                if good.is_some_and(|answer| answer["ask_again"] == true) {
                    self.doubt(call, "it began with somebody whom a release took off file".into());
                }
                let parties = body.all("parties").flat_map(Tree::items);
                for party in parties.collect::<Vec<_>>() {
                    self.join(number, (call, true), party, true);
                }
            }
            ("POST", ["v1", "sessions", call, "parties"]) if is_said && body.is_object() => {
                let is_there = answer.as_ref().err().is_none_or(|(_, _, detail, _)| {
                    detail.contains("The party is in the call as number")
                });
                if good.is_some_and(|answer| answer["already"] == true) {
                    // The switchboard named a line that is there.
                } else if is_there {
                    let is_stored = !matches!(answer, Err((404, ..)));
                    self.join(number, (call, is_stored), body, good.is_some());
                } else if self.calls.contains_key(*call) {
                    self.lacks_somebody.insert((*call).to_owned());
                }
            }
            // Whoever joined is in the call, whatever the server did then.
            ("POST", ["v1", "sessions", call, "parties"])
                if matches!(answer, Err((500, ..))) && self.calls.contains_key(*call) =>
            {
                self.lacks_somebody.insert((*call).to_owned());
            }
            ("POST", ["v1", "sessions", call, "parties", place]) if is_said => {
                let Ok(place) = place.parse() else { return };
                // The name counts also if the rest was known already, unless the line has another one.
                let is_known = |(_, code, _, filed): &(_, String, _, Value)| {
                    code == "known" && filed["party"].is_null()
                };
                if answer.as_ref().is_err_and(is_known) {
                    return;
                }
                let is_stored = !matches!(answer, Err((404, ..)));
                self.name(number, (call, place), body, is_stored, good.is_some());
            }
            ("POST", ["v1", "sessions", call, "parties", place, "left"]) if good.is_some() => {
                let line = place.parse::<usize>().ok();
                let line = line.and_then(|place| self.calls.get_mut(*call)?.get_mut(place));
                if let Some(line) = line {
                    line.has_left = true;
                    // With the time in the report nobody knew it earlier.
                    line.left.get_or_insert(self.now);
                    let at = text(body, "at").and_then(|at| crate::clock::from_text(&at));
                    let said = at.map_or(self.now, |at| at.min(self.now)).max(line.joined);
                    line.left_said.get_or_insert(said);
                }
            }
            ("POST", ["v1", "sessions", call, "evidence"]) if is_said => {
                self.answers(number, call, body, good);
            }
            ("POST", ["v1", "sessions", call, "signed-number"]) if good.is_some() => {
                let place = place(body).unwrap_or_default();
                self.link((call, place), None);
            }
            ("POST", ["v1", "sessions", call, "confirmations"]) => self.ask(call, body, good),
            ("POST", ["v1", "replies"]) if good.is_some_and(|a| a["result"] == "confirmed") => {
                self.confirm(number, body);
            }
            ("POST", ["v1", "replies"]) if good.is_some_and(|a| a["result"] == "disputed") => {
                // It is about each question of the last day to whoever has this number, and if that
                // call is gone about all in this name.
                let from = text(body, "from").unwrap_or_default();
                let names = good.and_then(|answer| answer["disputes"].as_array());
                let names: Vec<_> = names.into_iter().flatten().filter_map(Value::as_str).collect();
                self.among.insert(number, names.iter().copied().map(str::to_owned).collect());
                let is_of_person = good.is_some_and(|answer| answer["reached"] == "person");
                // After a restore it is about all in the name of whoever has this number.
                if is_of_person {
                    let theirs = self.contacts.iter().filter(|(_, all)| all.contains(&from));
                    let theirs: Vec<_> = theirs.map(|(person, _)| person.clone()).collect();
                    for id in theirs {
                        let person = self.person(Some(&id));
                        let line = (String::new(), 0);
                        let (opened, is_open) = (self.now, true);
                        let dispute = Dispute { number, line, person, call: None, opened, is_open };
                        self.disputes.insert(format!("#{number}-{id}"), dispute);
                    }
                }
                let is_theirs = |asked: &&Asked| {
                    let contacts = self.contacts.get(&asked.person.0);
                    contacts.is_some_and(|contacts| contacts.contains(&from))
                        && asked.time + DAY_MS > self.now + 60_000
                };
                let theirs: Vec<_> = self.asked.iter().filter(is_theirs).collect();
                // Of more than one nobody knows here which is about this question.
                let only = match names[..] {
                    [one] if theirs.len() == 1 && !is_of_person => Some(one),
                    _ => None,
                };
                for (at, asked) in theirs.into_iter().enumerate() {
                    let name = only.map_or_else(|| format!("#{number}-{at}"), str::to_owned);
                    let (line, person) = (asked.line.clone(), Some(asked.person.clone()));
                    let call = Some(line.0.clone()).filter(|call| !self.removed.contains_key(call));
                    let (opened, is_open) = (self.now, true);
                    let dispute = Dispute { number, line, person, call, opened, is_open };
                    self.disputes.insert(name, dispute);
                }
            }
            ("POST", ["v1", "withdrawals"]) if is_said => self.withdraw(number, body, answer),
            ("POST", ["v1", "disputes"]) if is_said => self.dispute(number, body, answer),
            ("POST", ["v1", "objections"]) if is_said => self.object(number, body, answer),
            ("POST", ["v1", "objections", id, "overrule"]) if good.is_some() => self.overrule(id),
            ("GET", ["v1", "disputes", id]) => {
                // One that came from a message is known by its name only.
                let person = good.and_then(|answer| self.person(answer["person"].as_str()));
                if let Some(person) = person
                    && !self.disputes.contains_key(*id)
                {
                    let line = (String::new(), 0);
                    let (person, opened) = (Some(person), self.now);
                    let dispute =
                        Dispute { number, line, person, call: None, opened, is_open: false };
                    self.disputes.insert((*id).to_owned(), dispute);
                }
            }
            ("POST", ["v1", "disputes", id, "close"]) if good.is_some() => {
                self.close(number, id, body);
            }
            _ => {}
        }
    }

    /// Nobody knows what the backup lacks, so it allows nothing. The stop log has that now, also for
    /// each other copy from before.
    fn end_all(&mut self) {
        self.yeses.iter_mut().for_each(|yes| yes.is_void = true);
        // A login of staff shows nothing any more, until somebody reports it again.
        self.links().for_each(|(_, name)| (name.is_linked, name.has_login) = (false, false));
        self.copies.values_mut().for_each(|(_, links)| links.clear());
        self.asked.iter_mut().for_each(|asked| asked.code.clear());
    }

    /// Somebody is put on file. If a release took them off, each no of theirs is said again.
    fn is_back(&mut self, number: usize, person: &Person, is_asked_again: bool) {
        let waits = self.waits.get_mut(&person.0).filter(|waits| waits.is_away);
        let known = waits.map(|waits| {
            waits.is_away = false;
            (waits.has_dispute, waits.objects)
        });
        if known.is_some() && !is_asked_again {
            self.wrong.push(format!(
                "request {number}: {} went off file at a release, and is not asked again",
                person.0
            ));
        }
        if known.is_none() && !is_asked_again {
            return;
        }
        self.back.insert(person.0.clone(), number);
        let (has_dispute, objects) = known.unwrap_or_default();
        self.says_no_to_all(number, person);
        let line = (String::new(), 0);
        if objects {
            let (line, person) = (line.clone(), Some(person.clone()));
            self.objections.push(Objection { number, id: None, line, person });
        }
        if has_dispute {
            let name = format!("#{number}-{}", person.0);
            let (person, opened) = (Some(person.clone()), self.now);
            let dispute = Dispute { number, line, person, call: None, opened, is_open: true };
            self.disputes.insert(name, dispute);
        }
    }

    /// What is on file of this person is from before, so nothing of it is a yes any more.
    fn says_no_to_all(&mut self, number: usize, person: &Person) {
        self.noes.push(No {
            number,
            time: self.now,
            said: self.now,
            here: None,
            line: (String::new(), 0),
            purpose: None,
            recipient: None,
            reach: Reach::All(person.clone()),
            is_kept: true,
            settled: None,
        });
    }

    fn doubt(&mut self, call: &str, why: String) {
        self.doubt.entry(call.to_owned()).or_insert(why);
    }

    fn copy(&mut self, name: &str) {
        let mut then = self.clone();
        then.then.clear();
        self.then.insert(name.to_owned(), Box::new(then));
        self.files_of.insert(name.to_owned(), self.files.clone());
        let there = |(at, yes): (usize, &Yes)| yes.is_there.then_some(at);
        let yeses = self.yeses.iter().enumerate().filter_map(there).collect();
        let links = self.links().filter(|(_, name)| name.is_linked).map(|(at, _)| at).collect();
        self.copies.insert(name.to_owned(), (yeses, links));
    }

    /// A restore takes yeses and links away, and no stop that the stop log has. A newer copy can
    /// have again what an older one did not have.
    fn restore(&mut self, name: &str) {
        let count = self.noes.len();
        self.noes.retain(|no| no.is_kept);
        self.lost += count - self.noes.len();
        if let Some(files) = self.files_of.get(name) {
            self.files = files.clone();
        }
        // It can have calls that began after the copy with which a new stop log began.
        if let Some(then) = self.then.get(name) {
            for (call, lines) in &then.calls {
                self.calls.entry(call.clone()).or_insert_with(|| lines.clone());
            }
            for (call, began) in &then.began {
                self.began.entry(call.clone()).or_insert(*began);
            }
        }
        self.kept.clear();
        // Nobody can see here which of these calls the copy has.
        self.call_ids.clear();
        // Whoever was put on file since is so by the stop log too, but nobody can see that here.
        self.waits.values_mut().for_each(|waits| waits.is_away = false);
        let Some((yeses, links)) = self.copies.get(name).cloned() else { return };
        for (at, yes) in self.yeses.iter_mut().enumerate() {
            yes.is_there = yeses.contains(&at);
        }
        for (at, name) in self.links() {
            name.is_linked = links.contains(&at);
            // What the copy does not know of a login is lost, and the switchboard says it again.
            name.has_login &= name.is_linked;
        }
    }

    /// The stop log is lost, and nobody has another one. So the server knows no more than this copy,
    /// and nobody can tell what was said since: staff say so when they release it, and then no yes of
    /// before counts any more, also none that somebody took back.
    fn lose_log(&mut self, name: &str) {
        let Some(then) = self.then.get(name).cloned() else { return };
        let (count, raw, now) = (self.count, self.raw, self.now);
        // What was agreed to since is lost, and never counts again.
        let mut lost = self.yeses.split_off(then.yeses.len());
        for yes in &mut lost {
            (yes.is_void, yes.is_there) = (true, false);
        }
        // Another copy can be newer than this one, and has what was done until then.
        let (deeds, copies) = (std::mem::take(&mut self.deeds), std::mem::take(&mut self.copies));
        let files_of = std::mem::take(&mut self.files_of);
        let thens = std::mem::take(&mut self.then);
        *self = Self { count, raw, now, deeds, copies, files_of, then: thens, ..*then };
        self.yeses.append(&mut lost);
        self.kept.clear();
        self.call_ids.clear();
        self.log.clone_from(&self.files.deeds);
        self.copy(name);
    }

    /// The clock was ahead, and now it is right. What was said while it was wrong was said before this,
    /// and nobody can tell when. So a call that began then, or in which somebody joined, left or agreed
    /// then, has no yes any more, and neither has one with a Call-ID of it. A yes of then for all calls
    /// ends in each of them, with each earlier one that it took the place of. No code of then is good.
    /// A no stays, and whatever else is filed errs to a no by itself. This is for a clock that staff set
    /// right before the true time was past its own: the server cannot see the other ones, and nothing
    /// here makes them.
    fn set_back(&mut self, number: usize, now: u64) {
        let late: Vec<_> = self.yeses.iter().filter(|yes| yes.filed > now).cloned().collect();
        let is_late = |line: &Line| line.joined > now || line.left.is_some_and(|left| left > now);
        let of_lines = self.calls.iter().filter(|(_, lines)| lines.iter().any(is_late));
        let of_lines = of_lines.map(|(call, _)| call);
        let of_begins = self.began.iter().filter(|(_, began)| **began > now).map(|(call, _)| call);
        let calls = of_lines.chain(of_begins).chain(late.iter().map(|yes| &yes.line.0));
        let mut calls: BTreeSet<String> = calls.cloned().collect();
        // Of one that was in doubt before only the begin counts here.
        let began = |call: &String| self.began.get(call).is_some_and(|began| *began > now);
        let new = calls.iter().filter(|call| began(call) || !self.doubt.contains_key(*call));
        let ids = new.filter_map(|call| self.call_ids.get(call));
        let ids: BTreeSet<_> = ids.flatten().cloned().collect();
        // One that was over by the right clock was so before the other one had the same one.
        let is_open = |call: &String| self.ended.get(call).is_none_or(|ended| *ended > now);
        let of_ids = self.call_ids.iter();
        let of_ids = of_ids.filter(|(call, own)| !own.is_disjoint(&ids) && is_open(call));
        calls.extend(of_ids.map(|(call, _)| call.clone()));
        // What was in doubt before stays so, and nobody says it again.
        calls.retain(|call| !self.doubt.contains_key(call));
        for call in &calls {
            self.doubt(call, "it has something of a clock that was ahead".to_owned());
        }
        self.odd = calls;
        for began in self.began.values_mut() {
            *began = now.min(*began);
        }
        for no in self.noes.iter_mut().filter(|no| no.time > now) {
            no.settled.get_or_insert((number, now));
        }
        for yes in &mut self.yeses {
            let is_replaced = |later: &Yes| {
                (later.is_for_all && yes.is_for_all && later.person == yes.person)
                    && (&later.purpose, &later.recipient) == (&yes.purpose, &yes.recipient)
            };
            // This is in the stop log, so it holds in each copy.
            yes.is_void |= yes.filed > now || late.iter().any(is_replaced);
            // What is said from here on comes after it, whenever the clock is set right again.
            yes.filed = yes.filed.min(now);
        }
        self.asked.retain(|asked| asked.time <= now);
        self.now = now;
    }

    /// Each name of each line, with its place.
    fn links(&mut self) -> impl Iterator<Item = ((String, usize, usize), &mut Name)> {
        self.calls.iter_mut().flat_map(|(call, lines)| {
            lines.iter_mut().enumerate().flat_map(move |(place, line)| {
                let names = line.names.iter_mut().enumerate();
                names.map(move |(at, name)| ((call.clone(), place, at), name))
            })
        })
    }

    fn erase(&mut self, number: usize, id: &str) {
        self.contacts.remove(id);
        let Some((born, _)) = self.people.remove(id) else { return };
        let person = (id.to_owned(), born);
        let names = self.calls.values_mut().flatten().flat_map(|line| &mut line.names);
        for name in names.filter(|name| name.person == person && name.end.is_none()) {
            name.end = Some((number, End::Erased));
        }
        self.asked.retain(|asked| asked.person != person);
    }

    fn join(
        &mut self,
        number: usize,
        (call, is_stored): (&str, bool),
        party: &Tree,
        is_good: bool,
    ) {
        let Some(lines) = self.calls.get_mut(call) else { return };
        let is_human = text(party, "kind").as_deref() == Some("human");
        lines.push(Line { is_human, joined: self.now, ..Line::default() });
        let place = lines.len() - 1;
        self.name(number, (call, place), party, is_stored, is_good);
    }

    /// It is said who is on a line. The first name stays.
    fn name(
        &mut self,
        number: usize,
        (call, place): (&str, usize),
        body: &Tree,
        is_stored: bool,
        is_good: bool,
    ) {
        let Some(person) = self.person(text(body, "taken_for").as_deref()) else { return };
        let has_login =
            is_good && !self.is_closed && one(body, "staff_login") == Ok(Some(&Value::Bool(true)));
        let is_away = self.waits.get(&person.0).is_some_and(|waits| waits.is_away);
        let line = self.calls.get_mut(call).and_then(|lines| lines.get_mut(place));
        let Some(line) = line else { return };
        if let Some(name) = line.names.last_mut().filter(|name| name.end.is_none()) {
            name.has_login |= has_login && name.person == person;
            name.is_linked |= name.has_login;
            return;
        }
        let end = (!is_stored).then_some((number, End::NotStored));
        line.names.push(Name { person, has_login, is_linked: has_login, is_away, number, end });
    }

    fn answers(&mut self, number: usize, call: &str, body: &Tree, good: Option<&Value>) {
        let Some(place) = place(body) else { return };
        let line = (call.to_owned(), place);
        let Some(there) = self.line(call, place) else { return };
        let name = there.name().map(|name| name.person.clone());
        // If it is there twice, a no is the wide one and a yes the narrow one.
        let is_for_all = body.all("scope").any(|scope| scope.value() == Some(&json!("all")));
        let is_yes_for_all = is_for_all && one(body, "scope").is_ok();
        let recipient = word(body, "recipient");
        let at = text(body, "at").and_then(|at| crate::clock::from_text(&at));
        let days = one(body, "days").ok().flatten().and_then(Value::as_u64);
        let until = at.zip(days).map(|(at, days)| at + days * DAY_MS);
        let detail = text(body, "detail");
        let began = self.began.get(call).copied().unwrap_or_default();
        let said = at.map_or(self.now, |at| at.min(self.now)).max(began);
        let at = at.filter(|at| at.abs_diff(self.raw) <= LATE_MS);
        let time = at.unwrap_or(self.now);
        // Without a time of the switchboard it is one of the server.
        let here = at.map(|_| call.to_owned());
        let is_kept = good.is_none_or(|answer| answer["second_copy"] != false);
        for (purpose, yes) in body.all("answers").flat_map(Tree::members) {
            let Ok(rule) = purpose.parse().map(|purpose| self.rules.get(&purpose)) else {
                continue;
            };
            // Whether it is said for the person, too.
            let is_of_person =
                is_yes_for_all || rule.is_some_and(|rule| rule.about == About::Person);
            let in_name = name.clone().filter(|_| is_of_person);
            let (line, purpose) = (line.clone(), purpose.clone());
            let recipient = recipient.clone();
            if yes.value() == Some(&Value::Bool(false)) {
                let reach = self.reach(call, place, is_for_all);
                let purpose = Some(purpose);
                let here = here.clone();
                self.noes.push(No {
                    number,
                    time,
                    said,
                    here,
                    line,
                    purpose,
                    recipient,
                    reach,
                    is_kept,
                    settled: None,
                });
            } else if yes.value() == Some(&Value::Bool(true))
                && let Some(answer) = good
            {
                let records = answer["records"].as_array().into_iter().flatten();
                for record in records.filter(|record| record["purpose"] == purpose.as_str()) {
                    let mut new = Yes {
                        number,
                        said: time,
                        filed: self.now,
                        handle: record["handle"].as_str().map(ToOwned::to_owned),
                        line: line.clone(),
                        purpose: purpose.clone(),
                        recipient: recipient.clone(),
                        person: in_name.clone(),
                        is_for_all: is_yes_for_all,
                        until,
                        detail: detail.clone(),
                        is_void: false,
                        is_there: true,
                        is_old: false,
                    };
                    self.yeses.iter().for_each(|other| new.narrow(other));
                    if !self.yeses.iter().any(|earlier| new.is_again(earlier)) {
                        self.yeses.push(new);
                    }
                }
            }
        }
        if let Some(reference) = good.and_then(|answer| answer["reference"].as_str()) {
            self.references.insert(reference.to_owned(), line);
        }
    }

    /// Something shows whose line it is: that of the person who has the name, and of nobody else.
    fn link(&mut self, (call, place): (&str, usize), person: Option<&Person>) {
        let line = self.calls.get_mut(call).and_then(|lines| lines.get_mut(place));
        let name = line.and_then(|line| line.names.last_mut()).filter(|name| name.end.is_none());
        if let Some(name) = name.filter(|name| person.is_none_or(|one| *one == name.person)) {
            name.is_linked = true;
        }
    }

    fn ask(&mut self, call: &str, body: &Tree, good: Option<&Value>) {
        let code = good.and_then(|answer| answer["code"].as_str());
        let (Some(code), Some(place)) = (code, place(body)) else { return };
        let Some(name) = self.line(call, place).and_then(Line::name) else { return };
        let item = |item: &Tree| {
            let is_for_all = text(item, "scope").as_deref() == Some("all");
            Some((text(item, "purpose")?, text(item, "recipient"), is_for_all))
        };
        let asked = Asked {
            code: code.to_owned(),
            time: self.now,
            line: (call.to_owned(), place),
            person: name.person.clone(),
            items: body.all("items").flat_map(Tree::items).filter_map(item).collect(),
            is_for_link: one(body, "link") == Ok(Some(&Value::Bool(true))),
        };
        self.asked.push(asked);
    }

    fn confirm(&mut self, number: usize, body: &Tree) {
        let said = text(body, "text").unwrap_or_default();
        let Some(asked) = self.asked.iter().rfind(|asked| asked.is_answer(&said)) else {
            return;
        };
        if asked.is_for_link {
            let (line, person) = (asked.line.clone(), asked.person.clone());
            self.link((&line.0, line.1), Some(&person));
        }
        let Some(asked) = self.asked.iter().rfind(|asked| asked.is_answer(&said)) else {
            return;
        };
        for (purpose, recipient, is_for_all) in &asked.items {
            self.yeses.push(Yes {
                number,
                said: asked.time,
                filed: self.now,
                handle: None,
                is_old: false,
                line: asked.line.clone(),
                purpose: purpose.clone(),
                recipient: recipient.clone(),
                person: Some(asked.person.clone()),
                is_for_all: *is_for_all,
                until: None,
                detail: None,
                is_void: false,
                is_there: true,
            });
        }
    }

    fn withdraw(&mut self, number: usize, body: &Tree, answer: &Said) {
        let good = answer.as_ref().ok();
        let on_line = text(body, "session").zip(place(body));
        let reference = text(body, "reference");
        let line = match (&on_line, &reference) {
            (Some(line), None) => line.clone(),
            (None, Some(reference)) => {
                let digits: String = reference.chars().filter(char::is_ascii_digit).collect();
                let Some(line) = self.references.get(&digits) else { return };
                line.clone()
            }
            _ => return,
        };
        if self.line(&line.0, line.1).is_none() {
            return;
        }
        // Of a call whose data is gone the server does not know who was on the line, and says so.
        let (Ok(said) | Err((_, _, _, said))) = answer;
        let is_removed = said["own_data"]["state"] == "removed";
        let reach = if on_line.is_some() && is_removed {
            Reach::Line
        } else {
            self.reach(&line.0, line.1, on_line.is_some())
        };
        let is_kept = said["second_copy"] != false;
        if good.is_some_and(|answer| !answer["own_data"].is_null()) {
            self.deleted.insert(line.0.clone());
            if is_removed {
                self.removed.entry(line.0.clone()).or_insert(number);
            }
        }
        let (purpose, recipient) = (word(body, "purpose"), word(body, "recipient"));
        self.noes.push(No {
            number,
            time: self.now,
            said: self.now,
            here: None,
            line,
            purpose,
            recipient,
            reach,
            is_kept,
            settled: None,
        });
    }

    /// The name of one that came with a message or in a bad request is not in the answer.
    fn dispute(&mut self, number: usize, body: &Tree, answer: &Said) {
        let (Ok(said) | Err((_, _, _, said))) = answer;
        let id = said["dispute"].as_str();
        let id = id.map_or_else(|| format!("#{number}"), ToOwned::to_owned);
        let Some(line) = text(body, "session").zip(place(body)) else { return };
        if self.line(&line.0, line.1).is_none() {
            return;
        }
        let (person, call) = (self.reached(&line.0, line.1), text(body, "about"));
        let dispute = Dispute { number, line, person, call, opened: self.now, is_open: true };
        self.disputes.entry(id).or_insert(dispute);
    }

    fn object(&mut self, number: usize, body: &Tree, answer: &Said) {
        let (Ok(said) | Err((_, _, _, said))) = answer;
        // The data of the call is gone, and so is the name on the line. The answer says that it is
        // about this conversation only, so nobody thinks that they objected for all of theirs.
        let on_line = text(body, "session").zip(place(body));
        if said["objection"].is_null() {
            if let Some((call, _)) = &on_line
                && self.began.get(call).is_some_and(|began| began + YOUNG_MS > self.now)
                && !self.deleted.contains(call)
                && !self.is_closed
            {
                self.wrong.push(format!("request {number}: nobody asked that {call} is deleted"));
            }
            return;
        }
        let reference = text(body, "reference");
        let digits = |text: String| text.chars().filter(char::is_ascii_digit).collect::<String>();
        let line = match (&on_line, reference) {
            (Some(line), None) => line.clone(),
            (None, Some(reference)) => {
                let Some(line) = self.references.get(&digits(reference)) else { return };
                line.clone()
            }
            _ => return,
        };
        if self.line(&line.0, line.1).is_none() {
            return;
        }
        let person = on_line.and_then(|_| self.reached(&line.0, line.1));
        let id = said["objection"].as_str().map(ToOwned::to_owned);
        self.objections.push(Objection { number, id, line, person });
    }

    /// Staff keep the data in spite of an objection. With that of a person goes the one that the line
    /// has of its own, as long as the line has the name.
    fn overrule(&mut self, id: &str) {
        let calls = &self.calls;
        self.objections.retain_mut(|one| {
            let known = one.id.as_deref().unwrap_or_default();
            let of_line = id.strip_prefix(known).is_some_and(|rest| rest.starts_with('.'));
            if known.is_empty() || !(known == id || of_line && one.person.is_none()) {
                return true;
            }
            let Some(person) = one.person.take() else { return false };
            let line = calls.get(&one.line.0).and_then(|lines| lines.get(one.line.1));
            line.and_then(Line::name).is_none_or(|name| name.person != person)
        });
    }

    /// After a release with two stories the disputes about somebody are one, and it has a name that
    /// nobody was told. The end of any of theirs ends it.
    fn merge_disputes(&mut self, number: usize, person: Option<&Person>) {
        let is_theirs = |one: &Dispute| match (&one.person, person) {
            (Some(theirs), Some(person)) => theirs == person,
            (theirs, _) => theirs.is_some(),
        };
        let theirs = self.disputes.iter().filter(|(_, one)| one.is_open && is_theirs(one));
        for name in theirs.map(|(name, _)| name.clone()).collect::<Vec<_>>() {
            if let Some(dispute) = self.disputes.remove(&name) {
                self.disputes.insert(format!("#{number}+{name}"), dispute);
            }
        }
    }

    fn close(&mut self, number: usize, id: &str, body: &Tree) {
        // Nobody can tell which of those without a name it is.
        let of_id = |(name, _): &(&String, &Dispute)| name.ends_with(id);
        let closed = self.disputes.iter().rfind(of_id).map(|(_, dispute)| dispute);
        let person = closed.and_then(|dispute| dispute.person.clone());
        let about = closed.and_then(|dispute| dispute.call.clone());
        // If it is not known whose it is, it ends none of them, until all are closed that the answer
        // to this NO had.
        let mut is_last = Vec::new();
        self.among.retain(|number, ids| {
            if ids.remove(id) && ids.is_empty() {
                is_last.push(format!("#{number}-"));
            }
            !ids.is_empty()
        });
        for (name, dispute) in &mut self.disputes {
            // One about another call is another one, unless a release made them one.
            let is_other = about.is_some() && dispute.call.is_some() && dispute.call != about;
            let is_theirs = person.is_some()
                && dispute.person == person
                && (!is_other || name.contains('+') || id.contains('+'));
            if name.starts_with('#')
                && (is_theirs || is_last.iter().any(|number| name.contains(number)))
            {
                dispute.is_open = false;
            }
        }
        let dispute = self.disputes.iter_mut().rfind(|(name, _)| name.ends_with(id));
        let dispute = dispute.map(|(_, dispute)| dispute);
        let known = dispute.map(|dispute| {
            dispute.is_open = false;
            let call = dispute.call.clone();
            let own = if dispute.person.is_none() { Some(dispute.line.0.clone()) } else { call };
            (dispute.line.clone(), dispute.person.clone(), own)
        });
        if text(body, "outcome").as_deref() != Some("other-person") {
            return;
        }
        let calls = body.all("calls").flat_map(Tree::items).filter_map(Tree::value);
        let mut calls: Vec<String> =
            calls.filter_map(Value::as_str).map(ToOwned::to_owned).collect();
        if calls.is_empty() {
            calls.extend(known.as_ref().and_then(|(.., own)| own.clone()));
        }
        // The lines that staff named, where more than one of a call has the name.
        let named = |line: &Tree| Some((text(line, "session")?, place(line)?));
        let named: Vec<_> = body.all("lines").flat_map(Tree::items).filter_map(named).collect();
        let is_known = known.is_some();
        let (from, person, _) = known.unwrap_or_default();
        let of_line = || self.line(&from.0, from.1)?.name().map(|name| name.person.clone());
        let whom = person.clone().or_else(of_line);
        let mut taken = Vec::new();
        for call in &calls {
            // Without a person it is in its own call about its line alone.
            let is_alone = is_known && person.is_none() && *call == from.0;
            let is_named = named.iter().any(|(one, _)| one == call);
            let is_meant = |place: usize| {
                (!is_alone || place == from.1)
                    && (!is_named || named.contains(&(call.clone(), place)))
            };
            for (place, line) in self.calls.get_mut(call).into_iter().flatten().enumerate() {
                let name = line.names.last_mut().filter(|name| {
                    name.end.is_none()
                        && is_meant(place)
                        && (!is_known || Some(&name.person) == whom.as_ref())
                });
                if let Some(name) = name {
                    name.end = Some((number, End::Closed));
                    taken.push((call.clone(), place));
                }
            }
            for yes in self
                .yeses
                .iter_mut()
                .filter(|yes| yes.line.0 == *call && is_meant(yes.line.1) && yes.person.is_some())
            {
                yes.is_void |= yes.person == whom;
            }
        }
        self.closed.insert(number, taken);
    }

    /// The server starts. If it is not closed, it has done all that the stop log has.
    fn start(&mut self, why: &str) {
        // A clock that somebody has to confirm closes nothing.
        self.is_closed = !why.is_empty() && !why.starts_with("the clock is");
        // Without the file of what was said again it has done all acts before it closes.
        if !self.is_closed || why.contains("repeated.log") || why.contains("was said again") {
            self.catch_up();
        } else if why.contains("damaged") {
            // It has done what is before the damage.
            self.is_part_done |= !self.is_whole;
        }
        self.is_whole &= self.is_closed;
    }

    /// Does what only the stop log has, in its order, and then both have the same.
    fn catch_up(&mut self) {
        let missing: Vec<(usize, bool)> = self
            .log
            .iter()
            .filter(|(at, _)| !self.files.deeds.contains_key(at))
            .map(|(at, is_blank)| (*at, *is_blank))
            .collect();
        for (at, is_blank) in missing {
            if is_blank {
                // Nobody can tell what it did, but the contact can be another one since.
                self.files.forget_stop(&self.deeds[at]);
            } else {
                let deed = &self.deeds[at];
                // A closed server has an older copy, in which a contact can be that is over. A STOP for
                // that one says nothing of a later one.
                let is_over = matches!((&deed.person, &deed.does), (Some(id), Does::Stops(contact))
                    if deed.is_to_closed && self.can_be_over(id, contact));
                if !is_over {
                    self.files.apply(deed);
                    self.files.has_said.extend(deed.said.clone());
                }
            }
            self.files.deeds.insert(at, is_blank);
        }
        for (at, is_blank) in &self.log {
            if let Some(ours) = self.files.deeds.get_mut(at) {
                *ours |= is_blank;
            }
        }
        if !self.is_closed {
            self.log = self.files.deeds.clone();
        }
    }

    /// Writes one deed down where the server has to write it: in the stop log only if it is open.
    fn does(&mut self, deed: Deed, is_copied: bool) {
        let at = self.deeds.len();
        self.files.apply(&deed);
        let is_gone = |other: &Deed| match &deed.does {
            Does::Erases => other.is_named && other.person == deed.person,
            _ => false,
        };
        for (other, is_blank) in &mut self.files.deeds {
            *is_blank |= is_gone(&self.deeds[*other]);
        }
        self.deeds.push(deed);
        self.files.deeds.insert(at, false);
        if is_copied && !self.is_closed {
            self.log = self.files.deeds.clone();
        }
    }

    /// What this request leaves in the files. Only what is sure: see [`Deed`].
    #[expect(clippy::too_many_lines, reason = "one arm for each request")]
    fn store(&mut self, entry: &Entry) {
        match entry.method.as_str() {
            "start" => return self.start(&entry.path),
            "whole" => return self.is_whole = true,
            "all" => return self.is_all = true,
            "gone" => return self.lose_log(&entry.path),
            "old" => return self.yeses.iter_mut().for_each(|yes| yes.is_old = true),
            "message" => return self.message(&entry.path),
            _ => {}
        }
        let Some(answer) = &entry.answer else { return };
        let (Ok(said) | Err((_, _, _, said))) = answer;
        let (number, body, is_good) = (entry.number, &entry.body, answer.is_ok());
        let is_copied = said["second_copy"] != false;
        let is_to_closed = self.is_closed;
        let deed = |person: Option<&String>, does: Does| Deed {
            number,
            person: person.cloned(),
            is_named: person.is_some(),
            call: None,
            lines: Vec::new(),
            does,
            is_to_closed,
            said: None,
        };
        let of_line = |spot: &Spot, says: Says, does: Does| {
            let person = if let Says::Name(name) = &says { Some(name.clone()) } else { None };
            let (is_named, call) = (person.is_some(), Some(spot.0.clone()));
            let lines = vec![(spot.clone(), says)];
            Deed { number, person, is_named, call, lines, does, is_to_closed, said: None }
        };
        let name = text(body, "taken_for");
        let is_child = !matches!(one(body, "child"), Ok(None | Some(Value::Bool(false))));
        let mut deeds = Vec::new();
        self.last_asked = None;
        let path: Vec<&str> = entry.path.trim_start_matches('/').split('/').collect();
        match (entry.method.as_str(), &path[..]) {
            ("PUT", ["v1", "people", id]) if is_good => {
                let id = (*id).to_owned();
                self.asks(&id);
                let new = body.all("contacts").flat_map(Tree::items);
                let new: BTreeSet<String> = new.filter_map(|one| text(one, "value")).collect();
                let old: BTreeSet<String> = self.files.numbers_of(&id).map(|(n, _)| n).collect();
                for number in old.difference(&new) {
                    deeds.push(Deed {
                        is_named: false,
                        ..deed(Some(&id), Does::Ends(number.clone()))
                    });
                }
                let is_stopped = self.waits.get(&id).is_some_and(|waits| waits.has_stopped);
                for number in new.intersection(&old) {
                    // This can be a new contact, and then it is the first one with this number.
                    if self.can_be_over(&id, number) {
                        self.stopped.remove(number);
                    }
                }
                for number in new.difference(&old) {
                    deeds.push(deed(Some(&id), Does::Adds(number.clone())));
                    // Whoever sent it had no file then. The first one with this number has it now.
                    let kept =
                        self.stopped.remove(number).filter(|(at, _)| at + AGED_MS > self.now);
                    if kept.is_some() || is_stopped {
                        deeds.push(deed(Some(&id), Does::Stops(number.clone())));
                    }
                }
            }
            ("DELETE", ["v1", "people", id]) if is_good => {
                let id = (*id).to_owned();
                // What they objected to stays with each line that had their name. The same said there
                // again is no other act.
                let (lines, said) = (&self.files.lines, &mut self.files.has_said);
                if said.contains(&("objection", id.clone())) {
                    for (call, names) in lines {
                        let theirs =
                            names.iter().enumerate().filter(|(_, name)| **name == Some(id.clone()));
                        said.extend(
                            theirs.map(|(place, _)| ("objection", format!("{call} {place}"))),
                        );
                    }
                }
                deeds.push(Deed { is_named: false, ..deed(Some(&id), Does::Erases) });
            }
            ("POST", ["v1", "sessions"]) if is_good => {
                let Some(call) = said["session"].as_str() else { return };
                let is_away = |name: &String| self.waits.get(name).is_some_and(|one| one.is_away);
                let mut names: Vec<_> = body
                    .all("parties")
                    .flat_map(Tree::items)
                    .map(|party| text(party, "taken_for"))
                    .collect();
                if let Some(name) = names.iter().flatten().find(|name| is_away(name)) {
                    let why = format!("it began with {name}, whom a release took off file");
                    if said["ask_again"] != true && !self.is_closed {
                        self.wrong.push(format!("request {number}: {why}, and nobody asks again"));
                    }
                    self.doubt(call, why);
                }
                if said["ask_again"] == true {
                    names.fill(None);
                }
                self.files.lines.insert(call.to_owned(), names);
            }
            ("POST", ["v1", "sessions", call, "parties"]) if said["already"] != true => {
                self.is_away_in(call, body);
                let is_away = |name: &String| self.waits.get(name).is_some_and(|one| one.is_away);
                let is_silent = match answer {
                    Ok(_) => true,
                    Err((_, code, ..)) => code == "unknown-person",
                };
                if let Some(name) =
                    name.as_ref().filter(|name| is_silent && !self.is_closed && is_away(name))
                {
                    let why = "whom a release took off file, and nobody asks again";
                    self.wrong.push(format!("request {number}: {name} joined, {why}"));
                }
                let place = said["party"].as_u64().and_then(|place| usize::try_from(place).ok());
                let Some(place) = place else { return };
                let spot = ((*call).to_owned(), place);
                deeds.push(of_line(&spot, Says::Who(None), Does::Joins));
                if is_child {
                    deeds.push(of_line(&spot, Says::Nothing, Does::Nothing));
                    self.files.children.insert(spot.clone());
                }
                match name {
                    Some(name) if is_good => {
                        deeds.push(of_line(&spot, Says::Name(name), Does::Names));
                    }
                    // Nobody says whether the server knew it.
                    Some(_) => _ = self.files.vague.insert(spot),
                    None => {}
                }
            }
            // Beside a refusal it says that what stops a yes was taken all the same.
            ("POST", ["v1", "sessions", call, "parties", place])
                if is_good || said["party"].is_u64() =>
            {
                self.is_away_in(call, body);
                let Ok(place) = place.parse::<usize>() else { return };
                let spot = ((*call).to_owned(), place);
                if !is_good && is_child && name.is_some() {
                    self.files.vague.insert(spot);
                    return;
                }
                // A name that is refused goes onto no line, and puts the call in doubt.
                let is_refused = answer.as_ref().is_err_and(|(_, code, ..)| code == "ask-again");
                if is_refused {
                    self.doubt(call, "a name was refused in it with `ask-again`".to_owned());
                }
                let waits = self.waits.get(name.as_deref().unwrap_or_default());
                if is_refused || waits.is_some_and(|waits| waits.is_away) {
                    return;
                }
                if is_child && (self.files.children.insert(spot.clone()) || self.is_closed) {
                    deeds.push(of_line(&spot, Says::Nothing, Does::Nothing));
                }
                let here = self.files.name_of(&spot).cloned();
                match (name, here) {
                    (Some(name), None) => {
                        deeds.push(of_line(&spot, Says::Name(name), Does::Names));
                    }
                    // It says nothing new of the line. It is about the person all the same.
                    (Some(name), Some(here)) if self.is_closed && name == here => {
                        let mut again = of_line(&spot, Says::Again(here), Does::Nothing);
                        (again.person, again.is_named) = (Some(name), true);
                        deeds.push(again);
                    }
                    _ => {}
                }
            }
            // A line that is taken for one person stays theirs, whoever is named on it later.
            ("POST", ["v1", "sessions", call, "parties", place]) => {
                let is_known = answer.as_ref().is_err_and(|(_, code, ..)| code == "known");
                let line = place.parse::<usize>().ok().and_then(|place| self.line(call, place));
                let last = line.and_then(|line| line.names.last());
                let has_other = last.is_some_and(|last| {
                    name.as_ref() != Some(&last.person.0)
                        && matches!(last.end, None | Some((_, End::NotStored)))
                });
                if !(is_known && has_other) {
                    self.is_away_in(call, body);
                }
            }
            ("POST", ["v1", "sessions", call, "parties", place, "left"])
                if is_good || said["party"].is_u64() =>
            {
                let Ok(place) = place.parse::<usize>() else { return };
                let spot = ((*call).to_owned(), place);
                if self.files.left.insert(spot.clone()) || self.is_closed {
                    deeds.push(of_line(&spot, Says::Nothing, Does::Leaves));
                }
            }
            ("POST", ["v1", "sessions", call, "evidence"]) if !said.is_null() => {
                let answers = body.all("answers").flat_map(Tree::members);
                let has_no = answers.into_iter().any(|(purpose, yes)| {
                    yes.value() == Some(&Value::Bool(false)) && purpose.parse::<Purpose>().is_ok()
                });
                let Some(place) = place(body).filter(|_| has_no) else { return };
                let is_for_all =
                    body.all("scope").any(|scope| scope.value() == Some(&json!("all")));
                deeds = self.noes_of(number, ((*call).to_owned(), place), is_for_all, "no");
            }
            ("POST", ["v1", "withdrawals"]) if !said.is_null() => {
                let named = text(body, "session").zip(place(body));
                let is_for_all = named.is_some();
                let Some(spot) = self.spot(named, body) else { return };
                if said["own_data"].is_null() {
                    deeds = self.noes_of(number, spot, is_for_all, "no");
                } else {
                    // When its data goes is not said, and what is about it goes with it.
                    self.forget_call(&spot.0);
                }
            }
            ("POST", ["v1", "objections"]) if !said.is_null() => {
                let named = text(body, "session").zip(place(body));
                let is_for_all = named.is_some();
                let Some(spot) = self.spot(named, body) else { return };
                deeds = self.noes_of(number, spot, is_for_all, "objection");
            }
            ("POST", ["v1", "disputes"]) if !said.is_null() && said["already"] != true => {
                let Some(spot) = text(body, "session").zip(place(body)) else { return };
                let person = self.reached_here(&spot);
                let about = text(body, "about");
                let mut one = of_line(&spot, Says::Nothing, Does::Disputes);
                if person.is_some() {
                    // About one call it has the line of that call which has the name.
                    let is_there = about.as_ref() == Some(&spot.0);
                    one.lines
                        .retain(|_| is_there && self.lines_of(&spot.0, person.as_ref()).len() == 1);
                    (one.is_named, one.call) = (true, None);
                }
                one.person = person;
                deeds.push(one);
            }
            ("POST", ["v1", "disputes", id, "close"]) if is_good => {
                if text(body, "outcome").as_deref() != Some("other-person") {
                    return;
                }
                let Some((person, lines)) = self.unnamed(number, id) else { return };
                let who = |spot: Spot| (spot, Says::Who(Some(person.clone())));
                deeds.push(Deed {
                    is_named: false,
                    lines: lines.into_iter().map(who).collect(),
                    ..deed(Some(&person), Does::Unnames)
                });
            }
            ("POST", ["v1", "sessions", call, "confirmations"]) if is_good => {
                let name =
                    place(body).and_then(|place| self.files.name_of(&((*call).into(), place)));
                if let Some(name) = name.cloned() {
                    self.asks(&name);
                }
            }
            ("POST", ["v1", "replies"]) if is_good => {
                let from = text(body, "from").unwrap_or_default();
                let word = text(body, "text").unwrap_or_default().to_uppercase();
                let theirs = self.files.contacts.iter().filter(|((_, number), _)| *number == from);
                let theirs: Vec<_> =
                    theirs.map(|((id, _), has_stopped)| (id.clone(), *has_stopped)).collect();
                if word.trim_start().starts_with("STOP") {
                    // The answer says whether anybody has the number, also of a contact that can be over.
                    let is_nobody = theirs.iter().all(|(id, _)| self.can_be_over(id, &from));
                    let is_kept = is_nobody && said["result"] == "kept";
                    // And whose it is, unless a deed that nobody can read gave it to somebody.
                    let is_added = |(at, is_blank): (&usize, &bool)| {
                        *is_blank
                            && matches!(&self.deeds[*at].does, Does::Adds(one) if *one == from)
                    };
                    let is_only = theirs.len() == 1
                        && !self.is_closed
                        && said["result"] == "stopped"
                        && !self.files.deeds.iter().any(is_added);
                    if self.is_closed || is_kept {
                        // The clock of a closed server is right from its release on.
                        let at = if self.is_closed { self.now.max(self.raw) } else { self.now };
                        self.stopped.insert(from.clone(), (at, is_kept));
                    }
                    let hears = |(id, has_stopped): &&(String, bool)| {
                        !has_stopped && (is_only || !self.can_be_over(id, &from))
                    };
                    for (id, _) in theirs.iter().filter(hears) {
                        deeds.push(deed(Some(id), Does::Stops(from.clone())));
                    }
                } else if word.trim_start().starts_with("NO") && self.is_closed {
                    for (id, _) in &theirs {
                        deeds.push(deed(Some(id), Does::Disputes));
                    }
                }
            }
            ("POST", ["v1", "release"]) if is_good => return self.release(entry, said),
            _ => {}
        }
        for deed in deeds {
            self.does(deed, is_copied);
        }
    }

    /// Whom the next message is for, and which of their numbers want none.
    fn asks(&mut self, id: &str) {
        let has_stopped = self.waits.get(id).is_some_and(|waits| waits.has_stopped);
        let numbers = self.files.numbers_of(id);
        let numbers = numbers.filter(|(_, is_stopped)| has_stopped || *is_stopped);
        self.last_asked = Some((id.to_owned(), numbers.map(|(number, _)| number).collect()));
    }

    /// A message went out to this number.
    fn message(&mut self, to: &str) {
        let Some((person, stopped)) = &self.last_asked else { return };
        if stopped.contains(to) {
            self.wrong.push(format!("{person} got a message at {to} after a STOP from there"));
        }
    }

    /// Whoever is named here can be somebody whom a release took off file.
    fn is_away_in(&mut self, call: &str, body: &Tree) {
        let Some(name) = text(body, "taken_for") else { return };
        // One who is on that line already is not named anew.
        if self.calls.contains_key(call) && self.waits.get(&name).is_some_and(|one| one.is_away) {
            self.doubt(call, format!("{name} was named in it, whom a release took off file"));
        }
    }

    fn spot(&self, on_line: Option<Spot>, body: &Tree) -> Option<Spot> {
        let digits = |text: String| text.chars().filter(char::is_ascii_digit).collect::<String>();
        let of_reference = || {
            let reference = text(body, "reference").map(digits)?;
            self.references.get(&reference).cloned()
        };
        on_line.or_else(of_reference)
    }

    fn lines_of(&self, call: &str, person: Option<&String>) -> Vec<usize> {
        let lines = self.files.lines.get(call).into_iter().flatten().enumerate();
        lines.filter(|(_, name)| name.as_ref() == person).map(|(place, _)| place).collect()
    }

    /// The person whom a stop from this line reaches in all calls, by what the database has.
    fn reached_here(&self, spot: &Spot) -> Option<String> {
        let name = self.files.name_of(spot)?;
        let is_staff = self.people.get(name).is_some_and(|(_, is_staff)| *is_staff);
        let has_login =
            || self.line(&spot.0, spot.1).and_then(Line::name).is_some_and(|name| name.has_login);
        (!is_staff || self.is_closed || has_login()).then(|| name.clone())
    }

    /// The deeds of a no or an objection on a line. An open server writes the same one only once, and
    /// a closed one each time.
    fn noes_of(
        &mut self,
        number: usize,
        spot: Spot,
        is_for_all: bool,
        what: &'static str,
    ) -> Vec<Deed> {
        let name = self.files.name_of(&spot).cloned();
        let of_all = self.reached_here(&spot).filter(|_| is_for_all);
        let is_new = |files: &mut Files, who: String| files.has_said.insert((what, who));
        let here = format!("{} {}", spot.0, spot.1);
        let is_first_here = is_new(&mut self.files, here.clone());
        let is_first_of = name.clone().is_none_or(|name| is_new(&mut self.files, name));
        let mut deeds = Vec::new();
        if self.is_closed || (is_first_here && is_first_of) {
            let call = Some(spot.0.clone());
            let lines = vec![(spot.clone(), Says::Nothing)];
            let does = Does::Nothing;
            let (is_to_closed, said) = (self.is_closed, Some((what, here)));
            deeds.push(Deed {
                number,
                person: None,
                is_named: false,
                call,
                lines,
                does,
                is_to_closed,
                said,
            });
        }
        // An objection is for all calls of a person, or for the line alone.
        let is_theirs = what == "no" || of_all.is_some();
        if let Some(name) = name.filter(|_| is_theirs && (self.is_closed || is_first_of)) {
            let call = of_all.is_none().then_some(spot.0);
            let does = if what == "no" { Does::Nothing } else { Does::Objects };
            let (is_to_closed, said) = (self.is_closed, Some((what, name.clone())));
            let (person, lines) = (Some(name), Vec::new());
            deeds.push(Deed {
                number,
                person,
                is_named: true,
                call,
                lines,
                does,
                is_to_closed,
                said,
            });
        }
        deeds
    }

    /// Somebody wanted this call to be deleted. From now on nothing is found by what is about it.
    fn forget_call(&mut self, call: &str) {
        for (at, is_blank) in self.files.deeds.iter_mut().chain(&mut self.log) {
            *is_blank |= self.deeds[*at].call.as_deref() == Some(call);
        }
        self.files.lines.remove(call);
    }

    /// Whose name staff took off, and from which lines, by what the database has.
    fn unnamed(&self, number: usize, id: &str) -> Option<(String, Vec<Spot>)> {
        let taken = self.closed.get(&number)?;
        let dispute =
            self.disputes.iter().rfind(|(name, _)| name.ends_with(id)).map(|(_, one)| one);
        let names = |spot: &Spot| self.files.name_of(spot).cloned();
        let person = dispute.and_then(|one| one.person.as_ref()).map(|(id, _)| id.clone());
        let person = person.or_else(|| taken.iter().find_map(names))?;
        let is_theirs = |spot: &&Spot| names(spot).as_ref() == Some(&person);
        Some((person.clone(), taken.iter().filter(is_theirs).cloned().collect()))
    }

    /// A closed server is released. What it was told is one story, and what only the stop log has is the
    /// other one. The release has to name each call of which both say who was there, and each call of
    /// somebody whom one of them erased while the other one still speaks of them.
    fn release(&mut self, entry: &Entry, said: &Value) {
        let number = entry.number;
        let named = said["in_doubt"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let named: BTreeSet<&str> = named.collect();
        for call in std::mem::take(&mut self.odd) {
            let is_gone = self.deleted.contains(&call) || self.removed.contains_key(&call);
            if !named.contains(call.as_str()) && !is_gone && self.calls.contains_key(&call) {
                let why = "which has something of a clock that was ahead";
                self.wrong.push(format!("request {number}: the release leaves out {call}, {why}"));
            }
        }
        if !std::mem::take(&mut self.is_closed) {
            // This list has it open. Whatever the release names is in doubt all the same.
            for call in named {
                self.doubt(call, format!("the release of request {number} says so"));
                self.held.insert(call.to_owned());
            }
            return;
        }
        self.is_whole = false;
        self.released = number;
        let is_half_done = std::mem::take(&mut self.is_half_done);
        let is_judged = !self.is_part_done && !is_half_done;
        self.forget_stops();
        let stories = if std::mem::take(&mut self.is_part_done) {
            // Nobody knows what is on which side.
            self.log.values_mut().for_each(|is_blank| *is_blank = true);
            Stories::default()
        } else {
            self.stories()
        };
        for (call, why) in &stories.calls {
            if !named.contains(call.as_str()) && is_judged {
                self.wrong.push(format!("request {number}: the release leaves out {call}: {why}"));
            }
            self.doubt(call, why.clone());
        }
        let more = named.iter().filter(|call| !stories.calls.contains_key(**call)).count();
        for call in named {
            self.doubt(call, format!("the release of request {number} says so"));
            self.held.insert(call.to_owned());
        }
        let count = entry.body.all("two_stories").flat_map(Tree::members);
        let count = count.filter(|(name, _)| name == "off_file").find_map(|(_, n)| n.value());
        let off_file = count.and_then(Value::as_u64).unwrap_or_default();
        let is_blank = off_file > stories.torn.len() as u64;
        self.found = Some((
            number,
            json!({
                "found": stories.calls.len(), "more": more, "judged": is_judged, "blank": is_blank,
            }),
        ));
        if off_file < stories.torn.len() as u64 && is_judged {
            self.wrong.push(format!(
                "request {number}: the release leaves {off_file} off file, and there are two stories \
                 of {:?}",
                stories.torn
            ));
        }

        let is_of_torn =
            |deed: &Deed| deed.person.as_ref().is_some_and(|person| stories.torn.contains(person));
        for (at, is_blank) in &mut self.log {
            *is_blank |= is_of_torn(&self.deeds[*at]);
        }
        let new: Vec<_> =
            stories.torn.iter().map(|id| (id.clone(), self.waits(id, &stories))).collect();
        self.waits.extend(new);
        self.catch_up();
        for id in &stories.torn {
            let (person, does) = (Some(id.clone()), Does::Erases);
            let (call, lines) = (None, Vec::new());
            let (is_to_closed, said) = (false, None);
            self.does(
                Deed { number, person, is_named: false, call, lines, does, is_to_closed, said },
                true,
            );
            // What they agreed to is nobody's now.
            for yes in &mut self.yeses {
                yes.is_void |= yes.person.as_ref().is_some_and(|(person, _)| person == id);
            }
        }
        self.stop_numbers(number, &stories);
        for id in stories.named.difference(&stories.torn) {
            if let Some(person) = self.person(Some(id)) {
                self.says_no_to_all(number, &person);
            }
        }
        if is_blank {
            // Somebody else is off file, and nobody says who: nothing of before says a name any more.
            self.files.lines.values_mut().flatten().for_each(|name| *name = None);
            self.files.deeds.values_mut().for_each(|is_blank| *is_blank = true);
            self.log = self.files.deeds.clone();
        }
    }

    /// A STOP counts for its number, whoever has it by now.
    fn stop_numbers(&mut self, number: usize, stories: &Stories) {
        let mut stops: Vec<(usize, String)> = stories
            .deeds
            .iter()
            .filter_map(|at| match &self.deeds[*at].does {
                Does::Stops(number) => Some((*at, number.clone())),
                _ => None,
            })
            .collect();
        stops.extend(self.stopped.keys().map(|number| (self.deeds.len(), number.clone())));
        let theirs: Vec<_> = self
            .files
            .contacts
            .iter()
            .filter(|((id, number), has_stopped)| {
                let is_theirs =
                    |(at, one): &(usize, String)| one == number && !self.is_new(*at, id, number);
                !**has_stopped && stops.iter().any(is_theirs) && !self.can_be_over(id, number)
            })
            .map(|(contact, _)| contact.clone())
            .collect();
        for (id, contact) in theirs {
            let (person, does) = (Some(id), Does::Stops(contact));
            let (call, lines) = (None, Vec::new());
            let (is_to_closed, said) = (false, None);
            self.does(
                Deed { number, person, is_named: true, call, lines, does, is_to_closed, said },
                true,
            );
        }
        let is_awaited = self.waits.values().any(|waits| waits.is_away);
        let has_contact =
            |number: &String| self.files.contacts.keys().any(|(_, one)| one == number);
        self.stopped
            .retain(|number, (_, is_kept)| (is_awaited || *is_kept) && !has_contact(number));
    }

    /// Whether this contact was taken out or put in after this deed: then it is another one, and no
    /// STOP of before is theirs.
    fn is_new(&self, at: usize, id: &str, number: &str) -> bool {
        self.deeds.iter().skip(at).any(|deed| deed.makes_new(id, number))
    }

    /// Whether the last deed about this contact took it out, and nobody can read that. A STOP that
    /// comes then can be for somebody else alone who has the number, and whoever is put on file with it
    /// again can have a new contact.
    fn can_be_over(&self, id: &str, number: &str) -> bool {
        let mut done = self.files.deeds.keys().rev().map(|at| &self.deeds[*at]);
        let last = done.find(|deed| deed.makes_new(id, number));
        last.is_some_and(|deed| !matches!(deed.does, Does::Adds(_)))
    }

    /// Nobody knows whether a contact that was taken out or put in since the copy is the one that got
    /// the STOP. Each other STOP that the copy has goes on.
    fn forget_stops(&mut self) {
        for at in self.log.keys() {
            if !self.files.deeds.contains_key(at) {
                self.files.forget_stop(&self.deeds[*at]);
            }
        }
    }

    /// What has to wait for somebody of whom there are two stories.
    fn waits(&self, id: &str, stories: &Stories) -> Waits {
        let has = |does: &dyn Fn(&Does) -> bool| {
            stories.deeds.iter().any(|at| {
                let deed = &self.deeds[*at];
                deed.person.as_deref() == Some(id) && does(&deed.does)
            })
        };
        // An open server can have closed a dispute since. A closed one closes none.
        let has_here = |does: &Does| {
            stories.here.iter().any(|at| {
                let deed = &self.deeds[*at];
                deed.person.as_deref() == Some(id) && deed.does == *does
            })
        };
        Waits {
            has_stopped: self.files.numbers_of(id).any(|(_, has_stopped)| has_stopped)
                || has(&|does| matches!(does, Does::Stops(_))),
            has_dispute: has_here(&Does::Disputes),
            objects: has_here(&Does::Objects),
            is_away: true,
        }
    }

    /// What both sides say. It is the rule of the release, and nothing of it is asked of the server.
    fn stories(&self) -> Stories {
        let is_aged = |at: &usize| {
            let began = self.deeds[*at].call.as_ref().and_then(|call| self.began.get(call));
            began.is_some_and(|began| began + AGED_MS < self.now)
        };
        let only = |ours: &BTreeMap<usize, bool>, theirs: &BTreeMap<usize, bool>| -> Vec<usize> {
            let own = ours
                .iter()
                .filter(|(at, is_blank)| !**is_blank && !theirs.contains_key(at) && !is_aged(at));
            own.map(|(at, _)| *at).collect()
        };
        let here = only(&self.files.deeds, &self.log);
        let there = only(&self.log, &self.files.deeds);
        if here.is_empty() || there.is_empty() {
            let deeds = here.iter().chain(&there).copied().collect();
            return Stories { here, deeds, ..Stories::default() };
        }
        let deeds = |side: &[usize]| side.iter().map(|at| &self.deeds[*at]).collect::<Vec<_>>();
        let (ours, theirs) = (deeds(&here), deeds(&there));
        let both = self.files.deeds.iter().filter(|(at, is_blank)| {
            let is_known = |is_blank_there: &bool| !**is_blank || !is_blank_there;
            !is_aged(at) && self.log.get(at).is_some_and(is_known)
        });
        let both: Vec<&Deed> = both.map(|(at, _)| &self.deeds[*at]).collect();

        // Whom one side erased, while the other one has something about them.
        let mut torn: BTreeMap<String, String> = BTreeMap::new();
        for (one, other) in [(&ours, &theirs), (&theirs, &ours)] {
            for erased in one.iter().filter(|deed| deed.does == Does::Erases) {
                let about = other.iter().find(|deed| deed.person == erased.person);
                if let (Some(about), Some(person)) = (about, &erased.person) {
                    let why = format!(
                        "request {} erased {person}, and request {} on the other side is about them",
                        erased.number, about.number
                    );
                    torn.entry(person.clone()).or_insert(why);
                }
            }
        }
        // The names that both know.
        let mut common: BTreeMap<&Spot, &String> = BTreeMap::new();
        for deed in &both {
            if deed.does == Does::Erases {
                common.retain(|_, name| Some(*name) != deed.person.as_ref());
            }
            for (spot, says) in &deed.lines {
                match says {
                    Says::Nothing | Says::Again(_) => {}
                    Says::Name(name) => _ = common.insert(spot, name),
                    Says::Who(_) => _ = common.remove(spot),
                }
            }
        }
        // The lines of which both say something, and one of them who is there.
        let mut calls: BTreeMap<String, String> = BTreeMap::new();
        let mut of_line: BTreeSet<&Spot> = BTreeSet::new();
        for (spot, says, one) in ours.iter().flat_map(|deed| said_of(deed)) {
            for (_, other, two) in
                theirs.iter().flat_map(|deed| said_of(deed)).filter(|(other, ..)| *other == spot)
            {
                let is_news = |says: &Says| match says {
                    Says::Nothing | Says::Again(_) => false,
                    Says::Name(name) => common.get(spot) != Some(&name),
                    Says::Who(_) => true,
                };
                let is_same = says.name().is_some() && says.name() == other.name();
                if (is_news(says) || is_news(other)) && !is_same && !self.files.vague.contains(spot)
                {
                    of_line.insert(spot);
                    calls.entry(spot.0.clone()).or_insert_with(|| {
                        format!("requests {one} and {two} both say who is on line {}", spot.1)
                    });
                }
            }
        }
        // Everybody whom such a line had, and each call that somebody torn was in.
        let mut named: BTreeSet<String> = torn.keys().cloned().collect();
        let mut had: Vec<(Spot, &String)> = Vec::new();
        for (spot, says, _) in
            ours.iter().chain(&theirs).chain(&both).flat_map(|deed| said_of(deed))
        {
            if let Says::Name(name) | Says::Who(Some(name)) = says {
                had.push((spot.clone(), name));
            }
        }
        for (call, lines) in &self.files.lines {
            // The data of an older one can be gone.
            let is_young = self.began.get(call).is_some_and(|at| at + YOUNG_MS > self.now);
            for (place, name) in lines.iter().enumerate().filter(|_| is_young) {
                had.extend(name.iter().map(|name| ((call.clone(), place), name)));
            }
        }
        for (spot, name) in had {
            if of_line.contains(&spot) {
                named.insert(name.clone());
            }
            if let Some(why) = torn.get(name) {
                calls.entry(spot.0).or_insert_with(|| format!("{name} was in it, and {why}"));
            }
        }
        // Of one that was to be deleted nobody can tell what is left.
        calls.retain(|call, _| !self.deleted.contains(call));
        let deeds = here.iter().chain(&there).copied().collect();
        Stories { here, deeds, torn: torn.into_keys().collect(), named, calls }
    }

    /// Whether a no is about this line: it was said on it, or it came with a name that the line
    /// has or had.
    fn is_about(&self, no: &No, call: &str, place: usize, line: &Line) -> bool {
        if (no.line.0.as_str(), no.line.1) == (call, place) {
            return true;
        }
        let names = |person: &Person| {
            let person = person.clone();
            let back = self.back.get(&person.0).filter(|back| no.number < **back);
            line.names.iter().filter(move |name| {
                name.person == person && back.is_none_or(|back| name.number < *back)
            })
        };
        match &no.reach {
            Reach::Line => false,
            Reach::Call(_) if no.line.0 != call => false,
            Reach::Call(person) | Reach::All(person) => names(person).any(|name| match name.end {
                Some((end, _)) if no.number > end => false,
                None | Some((_, End::NotStored | End::Erased)) => true,
                // It stays if the same somebody else said it, on this line or on another one that
                // had the name. What the person said is not about this line, if anybody can tell
                // that it was the person: not on a line that lost the name too, or of a call that
                // is gone.
                Some((end, End::Closed)) => {
                    let is_gone = || {
                        self.removed.get(&no.line.0).is_some_and(|gone| *gone < end)
                            || self.closed.range(..end).any(|(_, taken)| taken.contains(&no.line))
                    };
                    self.closed[&end].contains(&no.line)
                        || (matches!(no.reach, Reach::All(_)) && is_gone())
                }
            }),
        }
    }

    /// Whether this yes can be one for the line.
    fn counts(&self, yes: &Yes, call: &str, place: usize, line: &Line) -> bool {
        // Calls from before it stay, but not its own.
        let is_newer = |later: &Yes| self.began.get(call).is_some_and(|at| *at > later.said);
        let ends_here = |later: &&Yes| !later.is_for_all || later.line.0 == call || is_newer(later);
        !self.yeses.iter().filter(ends_here).any(|later| later.has_cut_down(yes))
            && self.counted(yes, call, place, line)
    }

    /// Whether it was one for the line, before a later one for less took its place.
    fn counted(&self, yes: &Yes, call: &str, place: usize, line: &Line) -> bool {
        // A yes for all calls says nothing about one that began before the call in which it was said.
        let began = self.began.get(call).zip(self.began.get(&yes.line.0));
        let is_older = !yes.is_old && began.is_some_and(|(at, since)| at + 1000 < *since);
        if yes.is_void || !yes.is_there || (yes.is_for_all && is_older) {
            return false;
        }
        let is_here = yes.line.0 == call;
        let is_own = is_here && yes.line.1 == place;
        if let Some(person) = &yes.person {
            // Asked on this line, or anywhere if it is surely theirs.
            let has_name = line.name().is_some_and(|name| name.person == *person);
            let rule = yes.purpose.parse().ok().and_then(|purpose| self.rules.get(&purpose));
            let needs_link = rule
                .is_none_or(|rule| rule.about == About::Participant || rule.level > Level::Claimed);
            let is_theirs = if needs_link { line.is_surely(person) } else { has_name };
            return (is_own && has_name) || (is_theirs && (yes.is_for_all || is_here));
        }
        // Whoever left can agree on another line, if both are surely theirs.
        let other = self.line(&yes.line.0, yes.line.1);
        is_own
            || line.has_left
                && is_here
                && line.name().is_some_and(|name| {
                    name.is_linked && other.is_some_and(|other| other.is_surely(&name.person))
                })
    }

    /// The open dispute about somebody in this call.
    fn disputed(&self, call: &str, lines: &[Line]) -> Option<String> {
        lines.iter().enumerate().find_map(|(place, line)| {
            let name = line.name().map(|name| &name.person);
            let is_about = |dispute: &Dispute| match &dispute.person {
                Some(person) => {
                    name == Some(person) && dispute.call.as_ref().is_none_or(|one| one == call)
                }
                None => (dispute.line.0.as_str(), dispute.line.1) == (call, place),
            };
            let mut open = self.disputes.iter().filter(|(_, dispute)| dispute.is_open);
            let (id, _) = open.find(|(_, dispute)| is_about(dispute))?;
            Some(format!("line {place} is disputed: {id}"))
        })
    }

    /// Why nobody may say yes to anything in this call.
    fn is_over(&self, call: &str) -> Option<String> {
        if self.deleted.contains(call) {
            return Some("its deletion was asked for".to_owned());
        }
        self.doubt.get(call).map(|why| format!("it is in doubt: {why}"))
    }

    /// Why one of these bases must not be offered beside a no: somebody objected, or nobody can tell
    /// who did.
    fn basis_objection(&self, call: &str, answer: &Value) -> Option<String> {
        let mut offers = answer["other_basis"].as_array().into_iter().flatten();
        let offer = offers.find(|one| one["lawful_basis"] == "legitimate_interests")?;
        let because = |why: String| Some(format!("it offers {}, and {why}", offer["name"]));
        // The stop log keeps a deletion for a year. A copy that is older than that is for the staff to
        // compare with their own records. Each yes of such a call is over.
        let is_forgotten = self.deleted.contains(call)
            && self.began.get(call).is_some_and(|began| began + AGED_MS < self.now);
        if let Some(why) = self.is_over(call).filter(|_| !is_forgotten) {
            return because(why);
        }
        // What was objected to goes with the data of a call.
        if self.began.get(call).is_none_or(|at| at + YOUNG_MS < self.now) {
            return None;
        }
        let lines = self.calls.get(call)?;
        let is_about = |one: &&Objection| {
            one.line.0 == call
                || one.person.as_ref().is_some_and(|person| {
                    // After an erasure each line that had the name has one of its own.
                    let has = |name: &Name| {
                        name.person == *person
                            && match name.end {
                                None => true,
                                Some((end, End::Erased)) => one.number < end,
                                Some(_) => false,
                            }
                    };
                    lines.iter().any(|line| line.names.iter().any(has))
                })
        };
        let one = self.objections.iter().find(is_about)?;
        because(format!("request {} objects", one.number))
    }

    /// The interval that is there before those have agreed who have to. Where one is enough, one has to
    /// have agreed when it begins.
    fn not_yet_agreed(
        &self,
        asked: &Question,
        lines: &[Line],
        needs_all: bool,
        intervals: &[(u64, u64)],
    ) -> Option<String> {
        let Question { call, purpose, .. } = asked;
        if !self.is_all {
            // Somebody can have agreed before this list began.
            return None;
        }
        // When somebody on this line, or its person, agreed first.
        let first_yes = |(place, line): (usize, &Line)| {
            let is_theirs = |yes: &&Yes| {
                let is_here = yes.line.0 == *call;
                // Not one that staff took away: that was somebody else.
                let has_name = |person: &Person| {
                    let is_it = |one: &Name| !matches!(one.end, Some((_, End::Closed)));
                    line.names.iter().any(|one| one.person == *person && is_it(one))
                };
                yes.purpose == *purpose
                    && asked.is_within(yes)
                    && yes.is_there
                    && !yes.is_void
                    && (is_here && (yes.line.1 == place || self.counted(yes, call, place, line))
                        || (is_here || yes.is_for_all) && yes.person.as_ref().is_some_and(has_name))
            };
            self.yeses.iter().filter(is_theirs).map(|yes| yes.said).min()
        };
        let first = lines.iter().enumerate().filter_map(first_yes).min().unwrap_or(u64::MAX);
        if let Some((from, _)) = intervals.iter().find(|(from, _)| from + LATE_MS < first) {
            return Some(format!("nobody had agreed before {first}, beside {from}"));
        }
        // Nothing is recorded any more when all who agreed have left. What is there can still be used.
        let agreed = lines.iter().enumerate();
        let agreed = agreed.filter(|one| purpose == "record" && first_yes(*one).is_some());
        let last = agreed.map(|(_, line)| line.left_said.unwrap_or(u64::MAX)).max();
        if let Some(last) = last
            && let Some((from, until)) =
                intervals.iter().find(|(_, until)| last.saturating_add(LATE_MS) < *until)
        {
            return Some(format!("all who agreed had left at {last}, beside {from} to {until}"));
        }
        lines.iter().enumerate().filter(|(_, line)| needs_all && line.is_human).find_map(|one| {
            let (place, line) = one;
            let (first, left) = (first_yes(one), line.left.unwrap_or(u64::MAX));
            let is_beside = |(from, until): &&(u64, u64)| {
                let (begin, end) = (line.joined.max(*from), left.min(*until));
                first.map_or(begin + APART_MS < end, |first| begin + LATE_MS < end.min(first))
            };
            let (from, until) = intervals.iter().find(is_beside)?;
            Some(format!(
                "line {place}, which first agreed at {first:?}, was there from {} to {left}, beside \
                 {from} to {until}",
                line.joined
            ))
        })
    }

    /// A call that the server knew while it was on hold, or while somebody disputed it, stays as long
    /// as that is so, unless somebody asked that it is deleted. One that was too old before is gone.
    /// Whether it knew it so it says itself: whoever heard `held` removes nothing of the call.
    fn keeps(&mut self, number: usize, call: &str, is_unknown: bool, is_held: bool) {
        // One about all that a person said keeps the calls in which they said something. A no for all
        // calls is on its line for itself too. If staff found somebody else there before the dispute was
        // opened, that is not theirs.
        let has_said = |person: &Person, opened: usize| {
            let is_taken = |no: &No| {
                matches!(no.reach, Reach::All(_))
                    && self.closed.iter().any(|(at, taken)| {
                        (no.number..opened).contains(at) && taken.contains(&no.line)
                    })
            };
            let yes = |yes: &Yes| {
                yes.is_there && yes.line.0 == call && yes.person.as_ref() == Some(person)
            };
            let no =
                |no: &No| no.line.0 == call && no.reach.person() == Some(person) && !is_taken(no);
            self.yeses.iter().any(yes) || self.noes.iter().any(no)
        };
        let is_about = |dispute: &Dispute| match (&dispute.call, &dispute.person) {
            (Some(one), _) => one == call,
            (None, Some(person)) => has_said(person, dispute.number),
            (None, None) => dispute.line.0 == call,
        };
        let dispute = || {
            // One that is opened later can come when the call is too old already.
            let began = self.began.get(call)?;
            let keeps = |one: &Dispute| one.is_open && one.opened < began + YOUNG_MS;
            let (id, _) = self.disputes.iter().find(|(_, one)| keeps(one) && is_about(one))?;
            Some(format!("it is disputed: {id}"))
        };
        let held = self.held.contains(call).then(|| "it is on hold".to_owned());
        let why = held.or_else(dispute).filter(|_| !self.is_closed && !self.deleted.contains(call));
        let before = self.kept.remove(call);
        if let Some(why) = why.clone().filter(|_| is_held) {
            self.kept.insert(call.to_owned(), why);
        } else if let Some(before) =
            before.filter(|before| is_unknown && why.as_ref() == Some(before))
        {
            self.wrong.push(format!("request {number}: {call} is unknown, and {before}"));
        }
    }

    /// Why one of the intervals must not be there. A no ends it when it was said, and a yes begins one
    /// not before it was said. Whoever joins ends it, until they have agreed or it is reported that
    /// they left.
    fn interval_objection(&self, asked: &Question, answer: &Value) -> Option<String> {
        let Question { call, purpose, recipient, .. } = asked;
        let time = |value: &Value| value.as_str().and_then(crate::clock::from_text);
        let now = time(&answer["now"])?;
        let intervals = answer["intervals"].as_array().into_iter().flatten();
        let intervals = intervals.filter_map(|one| {
            Some((
                time(&one["from"])?,
                if one["until"].is_null() { now } else { time(&one["until"])? },
            ))
        });
        let intervals: Vec<_> =
            intervals.filter(|(from, until)| from + APART_MS < *until).collect();
        let (first, _) = intervals.first()?;
        let because = |why: String| Some(format!("an interval from {first}, and {why}"));
        let lines = self.calls.get(call)?;
        let why = self.is_over(call).or_else(|| self.disputed(call, lines));
        if let Some(why) = why.or_else(|| self.shares_its_id(call, now, &intervals)) {
            return because(why);
        }
        let mut purposes = vec![purpose.clone()];
        let word = purpose.parse().ok()?;
        purposes.extend(self.rules.sources(&word).map(|(source, _)| source.to_string()));
        let needs_all = self.rules.get(&word).is_some_and(|rule| rule.parties == Parties::All);
        if let Some(why) = self.not_yet_agreed(asked, lines, needs_all, &intervals) {
            return because(why);
        }
        for (place, line) in lines.iter().enumerate() {
            // Of a line that left and one that never agreed nobody can tell an end.
            for one in purposes.iter().filter(|_| needs_all && line.is_human && line.left.is_none())
            {
                // Beside one for less with the same time it was never one.
                let is_beside = |yes: &Yes, other: &Yes| {
                    (other.said, &other.line) == (yes.said, &yes.line) && other.has_cut_down(yes)
                };
                let is_theirs = |yes: &Yes| {
                    asked.is_within(yes)
                        && self.counted(yes, call, place, line)
                        && !self.yeses.iter().any(|other| is_beside(yes, other))
                };
                let is_about = |no: &No| self.is_about(no, call, place, line);
                let Some(end) = self.end_for([purpose, one], is_theirs, is_about) else {
                    continue;
                };
                if let Some((from, until)) = intervals.iter().find(|(_, to)| end + LATE_MS < *to) {
                    return because(format!(
                        "the yes of line {place} to {one} was over at {end}, beside {from} to {until}"
                    ));
                }
            }
            // Whoever staff took a name from is somebody else. What the person with the name said in
            // other calls is not about what was recorded of this one.
            let was_somebody_else = |no: &No| {
                (no.line.0.as_str(), no.line.1) != (call, place)
                    && line.names.iter().all(|name| {
                        // But the no of the same somebody else on another line is theirs.
                        let is_taken = |end: &usize| !self.closed[end].contains(&no.line);
                        Some(&name.person) != no.reach.person()
                            || matches!(&name.end, Some((end, End::Closed)) if is_taken(end))
                    })
            };
            let noes = self.noes.iter().filter(|no| {
                (no.recipient.is_none() || recipient.is_none() || no.recipient == *recipient)
                    && no.purpose.as_ref().is_none_or(|one| purposes.contains(one))
                    && self.is_about(no, call, place, line)
                    && !was_somebody_else(no)
            });
            for no in noes {
                // The first yes that ends it.
                let ends = self.yeses.iter().filter(|yes| {
                    yes.is_after(no)
                        && purposes.contains(&yes.purpose)
                        && asked.is_within(yes)
                        && yes.recipient == *recipient
                        && self.counted(yes, call, place, line)
                });
                let end = ends.map(|yes| yes.said).chain(line.left).min().unwrap_or(u64::MAX);
                // Somebody who was not in the call yet is not in what was kept until then.
                // If the clock was wrong it was said before somebody set it right.
                let said = no.settled.map_or(no.said, |(_, at)| at.min(no.said)).max(line.joined);
                let is_beside =
                    |(from, until): &&(u64, u64)| said.max(*from) + APART_MS < end.min(*until);
                if let Some((from, until)) = intervals.iter().find(is_beside) {
                    return because(format!(
                        "request {} on line {place} was a no from {} to {end}, beside {from} to {until}",
                        no.number, no.said
                    ));
                }
            }
        }
        None
    }

    /// A recorder knows a call by its Call-ID alone, so nothing is agreed while another one had the
    /// same. Each call counts for a day after its begin, and that is judged for a day, because the
    /// Call-IDs do not stay for ever.
    fn shares_its_id(&self, call: &str, now: u64, intervals: &[(u64, u64)]) -> Option<String> {
        let (own, began) = (self.call_ids.get(call)?, *self.began.get(call)?);
        let others = self.call_ids.iter().filter(|(one, ids)| {
            let is_gone = self.deleted.contains(*one) || self.removed.contains_key(*one);
            *one != call && !ids.is_disjoint(own) && !is_gone
        });
        others.map(|(one, _)| one).find_map(|one| {
            let is_near =
                |from: &&u64| now < **from + DAY_MS && from.abs_diff(began) + 1000 < DAY_MS;
            let from = *self.began.get(one).filter(is_near)?;
            let until = self.ended.get(one).copied().unwrap_or(u64::MAX);
            let is_beside = |(a, b): &&(u64, u64)| from.max(*a) + APART_MS < until.min(*b);
            let (a, b) = intervals.iter().find(is_beside)?;
            Some(format!("{one} had the same Call-ID from {from} to {until}, beside {a} to {b}"))
        })
    }

    /// The same for the purpose itself or a source of it. Whoever agrees to a purpose when their yes to
    /// the source is over knows that, and says this by itself: a yes that is no more ends nothing later.
    /// It can be over by its end, because they took it back, or because a later one for less had taken
    /// its place by then.
    fn end_for(
        &self,
        [purpose, source]: [&str; 2],
        is_theirs: impl Fn(&Yes) -> bool,
        is_about: impl Fn(&No) -> bool,
    ) -> Option<u64> {
        let yeses = self.yeses.iter().filter(|yes| yes.purpose == purpose && is_theirs(yes));
        let last = yeses.map(|yes| yes.said).max().unwrap_or_default();
        let is_taken_back = |yes: &Yes| {
            self.noes.iter().any(|no| {
                no.purpose.as_deref().is_none_or(|one| one == source)
                    && no.said <= last
                    && !yes.is_after(no)
                    && is_about(no)
            })
        };
        let is_replaced = |yes: &Yes| {
            let later =
                self.yeses.iter().filter(|later| later.said >= yes.said && later.said <= last);
            later.filter(|later| is_theirs(later)).any(|later| later.has_cut_down(yes))
        };
        let is_there = |yes: &Yes| {
            is_theirs(yes) && (source == purpose || !(is_taken_back(yes) || is_replaced(yes)))
        };
        let end = self.end_of(source, is_there)?;
        (source == purpose || last < end).then_some(end)
    }

    /// The request of their last yes to a source, if that is for a summary only. It says nothing if it
    /// was over when they agreed to the purpose itself, or if they took it back.
    fn is_short(
        &self,
        [purpose, source]: [&str; 2],
        is_theirs: impl Fn(&Yes) -> bool,
        is_about: impl Fn(&No) -> bool,
    ) -> Option<usize> {
        let of = |purpose: &str| {
            let yeses = self.yeses.iter().filter(|yes| yes.purpose == purpose && is_theirs(yes));
            let last = yeses.clone().max_by_key(|yes| yes.said)?;
            // The last one that came has to be the last one that was said.
            yeses.max_by_key(|yes| yes.number).filter(|yes| yes.said == last.said)
        };
        let (last, yes) = (of(purpose)?, of(source)?);
        let was_over = yes.until.is_some_and(|until| until <= last.said + LATE_MS);
        let is_taken_back = self.noes.iter().any(|no| {
            no.purpose.as_deref().is_none_or(|one| one == source)
                && !yes.is_after(no)
                && is_about(no)
        });
        let is_short = yes.is_summary() && !yes.is_old && !was_over && !is_taken_back;
        is_short.then_some(yes.number)
    }

    /// The end of what somebody agreed to for a purpose, if they did and each such yes has one.
    fn end_of(&self, purpose: &str, is_theirs: impl Fn(&Yes) -> bool) -> Option<u64> {
        let yeses = self.yeses.iter().filter(|yes| yes.purpose == purpose && is_theirs(yes));
        let mut ends = yeses.map(|yes| yes.until);
        ends.try_fold(None, |last, end| end.map(|end| last.max(Some(end)))).flatten()
    }

    /// Why this yes must not go out.
    fn objection(&self, asked: &Question, answer: &Value) -> Option<String> {
        let Question { call, purpose, recipient, .. } = asked;
        let lines = self.calls.get(call)?;
        if let Some(why) = self.is_over(call) {
            return Some(why);
        }
        if self.lacks_somebody.contains(call) {
            return Some("somebody joined who is not in the call".to_owned());
        }
        let mut purposes = vec![purpose.clone()];
        if let Ok(purpose) = purpose.parse() {
            purposes.extend(self.rules.sources(&purpose).map(|(source, _)| source.to_string()));
        }
        if let Some(why) = self.disputed(call, lines) {
            return Some(why);
        }
        let rule = purpose.parse().ok().and_then(|purpose| self.rules.get(&purpose));
        let needs_all = rule.is_some_and(|rule| rule.parties == Parties::All);
        let has_basis = answer["basis"].is_array();
        for (place, line) in lines.iter().enumerate() {
            let basis = answer["basis"].as_array().into_iter().flatten();
            let basis: Vec<&str> = basis
                .filter(|one| one["party"] == place)
                .filter_map(|one| one["record"].as_str())
                .collect();
            if has_basis && needs_all && line.is_human && !line.has_left && basis.is_empty() {
                return Some(format!("line {place}: nothing says that it agreed"));
            }
            let mut rests_on = None;
            // What is made from a recording ends with the yes to the recording.
            for one in purposes.iter().filter(|_| !basis.is_empty()) {
                let is_theirs =
                    |yes: &Yes| asked.is_within(yes) && self.counts(yes, call, place, line);
                let is_about = |no: &No| self.is_about(no, call, place, line);
                if let Some(end) = self.end_for([purpose, one], is_theirs, is_about)
                    && end + LATE_MS < self.now
                {
                    return Some(format!("line {place}: its yes to {one} was over at {end}"));
                }
                let is_theirs = |yes: &Yes| {
                    (yes.recipient.is_none() || yes.recipient == *recipient)
                        && self.counts(yes, call, place, line)
                };
                if one != purpose
                    && asked.is_for_all_of_it
                    && let Some(number) = self.is_short([purpose, one], is_theirs, is_about)
                {
                    let why = format!("the yes to {one} of request {number} is for a summary only");
                    return Some(format!("line {place}: {why}"));
                }
            }
            for handle in basis {
                let named = self.yeses.iter().find(|yes| yes.handle.as_deref() == Some(handle));
                let yes = named.or_else(|| {
                    self.yeses.iter().rfind(|yes| {
                        yes.handle.is_none()
                            && yes.purpose == *purpose
                            && self.counts(yes, call, place, line)
                    })
                });
                if yes.is_none() && self.is_all {
                    return Some(format!("line {place}: nobody said the yes {handle}"));
                }
                if yes.is_some_and(|yes| !asked.is_within(yes)) {
                    return Some(format!("line {place}: {handle} is for a summary only"));
                }
                if yes.is_some_and(|yes| !self.counts(yes, call, place, line)) {
                    return Some(format!("line {place}: {handle} is no yes of this line"));
                }
                rests_on = Some(yes);
            }
            let noes = self.noes.iter().filter(|no| {
                // Without a recipient the question is about each of them.
                no.recipient.is_none() || recipient.is_none() || no.recipient == *recipient
            });
            for no in noes.filter(|no| self.is_about(no, call, place, line)) {
                for one in &purposes {
                    if no.purpose.as_ref().is_some_and(|purpose| purpose != one) {
                        continue;
                    }
                    let later = |yes: &Yes| {
                        yes.is_after(no)
                            && (yes.purpose == *one || yes.purpose == *purpose)
                            && asked.is_within(yes)
                            && yes.recipient == *recipient
                            && self.counts(yes, call, place, line)
                    };
                    let is_ended = match rests_on.filter(|_| one == purpose) {
                        // One from before the list began is older than all that is in it.
                        Some(yes) => yes.is_some_and(|yes| yes.is_after(no)),
                        None => self.yeses.iter().any(later),
                    };
                    if !is_ended {
                        return Some(format!(
                            "line {place}: request {} was a no to {one}, and it rests on request \
                             {:?}",
                            no.number,
                            rests_on.flatten().map(|yes| (yes.number, yes.said))
                        ));
                    }
                }
            }
        }
        None
    }
}

/// What each line of a deed is said to be, with the number of its request.
fn said_of(deed: &Deed) -> impl Iterator<Item = (&Spot, &Says, usize)> {
    deed.lines.iter().map(|(spot, says)| (spot, says, deed.number))
}

/// What a release has to find.
#[derive(Default)]
struct Stories {
    /// The deeds of the closed server, and those of both sides.
    here: Vec<usize>,
    deeds: Vec<usize>,
    /// Whom one side erased while the other one speaks of them.
    torn: BTreeSet<String>,
    /// These, and everybody whom a line had of which both say who is there.
    named: BTreeSet<String>,
    /// The calls in doubt, and why.
    calls: BTreeMap<String, String>,
}

impl Files {
    fn name_of(&self, (call, place): &Spot) -> Option<&String> {
        self.lines.get(call)?.get(*place)?.as_ref()
    }

    fn numbers_of(&self, id: &str) -> impl Iterator<Item = (String, bool)> {
        let theirs = self.contacts.iter().filter(move |((person, _), _)| person == id);
        theirs.map(|((_, number), has_stopped)| (number.clone(), *has_stopped))
    }

    /// If this deed took a contact out or put it in, no STOP of before is for sure one of that contact.
    fn forget_stop(&mut self, deed: &Deed) {
        for ((id, number), has_stopped) in &mut self.contacts {
            *has_stopped &= !deed.makes_new(id, number);
        }
    }

    /// Does a deed that is not here yet.
    fn apply(&mut self, deed: &Deed) {
        let person = deed.person.clone().unwrap_or_default();
        for (spot, says) in &deed.lines {
            let Some(line) = self.lines.get_mut(&spot.0) else { continue };
            match (&deed.does, says) {
                (Does::Joins, _) if line.len() <= spot.1 => line.resize(spot.1 + 1, None),
                // The first name stays.
                (Does::Names, Says::Name(name)) => {
                    if let Some(line) = line.get_mut(spot.1) {
                        line.get_or_insert_with(|| name.clone());
                    }
                }
                (Does::Unnames, _) => {
                    if let Some(line) = line.get_mut(spot.1) {
                        line.take_if(|name| *name == person);
                    }
                }
                (Does::Leaves, _) => _ = self.left.insert(spot.clone()),
                _ => {}
            }
        }
        match &deed.does {
            Does::Adds(number) => {
                self.contacts.entry((person, number.clone())).or_default();
            }
            Does::Ends(number) => _ = self.contacts.remove(&(person, number.clone())),
            Does::Stops(number) => {
                if let Some(has_stopped) = self.contacts.get_mut(&(person, number.clone())) {
                    *has_stopped = true;
                }
            }
            Does::Erases => {
                let names = self.lines.values_mut().flatten();
                names.for_each(|name| _ = name.take_if(|name| *name == person));
                self.contacts.retain(|(one, _), _| *one != person);
            }
            _ => {}
        }
    }
}

/// What a yes is about.
#[derive(Debug)]
struct Question {
    call: String,
    purpose: String,
    recipient: Option<String>,
    /// And not only for a summary.
    is_for_all_of_it: bool,
}

impl Question {
    /// Whether this yes is for as much of the call as the question. That of a source is judged by
    /// `is_short`.
    fn is_within(&self, yes: &Yes) -> bool {
        yes.purpose != self.purpose || !self.is_for_all_of_it || !yes.is_summary()
    }
}

/// The question for the intervals of a call.
fn question_of_intervals(entry: &Entry) -> Option<Question> {
    let call = entry.path.strip_prefix("/v1/sessions/")?.strip_suffix("/agreed")?;
    question_of(&entry.body, call.to_owned())
}

fn question_of(body: &Tree, call: String) -> Option<Question> {
    Some(Question {
        call,
        purpose: text(body, "purpose")?,
        recipient: text(body, "recipient"),
        is_for_all_of_it: text(body, "detail").as_deref() != Some("summary"),
    })
}

/// The question that an answer says yes to, if it does.
fn question(entries: &[Entry], entry: &Entry) -> Option<Question> {
    let Some(Ok(answer)) = &entry.answer else { return None };
    let asked = |entry: &Entry, call: Option<String>| question_of(&entry.body, call?);
    let path: Vec<&str> = entry.path.trim_start_matches('/').split('/').collect();
    match path[..] {
        ["v1", "decisions"] if answer["allow"] == true => {
            asked(entry, text(&entry.body, "session"))
        }
        ["v1", "decisions", _, "renew"] if answer["allow"] == true => {
            let is_first = |one: &&Entry| {
                let first = one.answer.as_ref().and_then(|answer| answer.as_ref().ok());
                one.path == "/v1/decisions"
                    && first.is_some_and(|first| first["decision"] == answer["decision"])
            };
            let first = entries.iter().find(is_first)?;
            asked(first, text(&first.body, "session"))
        }
        // It is agreed to now.
        ["v1", "sessions", call, "agreed"] => {
            let last = answer["intervals"].as_array().and_then(|all| all.last())?;
            last["until"].is_null().then(|| asked(entry, Some(call.to_owned())))?
        }
        _ => None,
    }
}

/// Reads the lines after this place, and adds their entries. Returns where they end.
fn read(path: &Path, from: u64, entries: &mut Vec<Entry>) -> u64 {
    let mut text = String::new();
    let Ok(mut file) = File::open(path) else { return from };
    let read = file.seek(SeekFrom::Start(from)).and_then(|_| file.read_to_string(&mut text));
    read.expect("the list of the witness can be read");
    for line in text.lines() {
        let line: Value = serde_json::from_str(line).expect("a line of the witness");
        let word = |name: &str| line[name].as_str().unwrap_or_default().to_owned();
        // What the test did with the files of the server.
        let file = ["copy", "restore", "start", "whole", "gone", "old", "all", "message"];
        let file = file.into_iter().find(|what| line[what].is_string());
        if let Some(what) = file {
            entries.push(Entry {
                number: entries.len() + 1,
                now: line["now"].as_u64().unwrap_or_default(),
                method: what.to_owned(),
                path: word(what),
                body: Tree::default(),
                answer: None,
            });
            continue;
        }
        if line["body"].is_null() && line["status"].is_null() {
            continue;
        }
        if let Some(body) = line["body"].as_str() {
            entries.push(Entry {
                number: entries.len() + 1,
                now: line["now"].as_u64().unwrap_or_default(),
                method: word("method"),
                path: word("path"),
                body: serde_json::from_str(body).unwrap_or_default(),
                answer: None,
            });
        } else if let Some(entry) = entries.last_mut() {
            entry.answer = Some(match line["status"].as_u64() {
                Some(200) => Ok(line["answer"].clone()),
                status => {
                    let status = status.and_then(|status| status.try_into().ok()).unwrap_or(500);
                    Err((status, word("code"), word("detail"), line["filed"].clone()))
                }
            });
        }
    }
    from + text.len() as u64
}

impl Witness {
    /// Goes on with the list in this file.
    pub(crate) fn new(path: PathBuf) -> Self {
        Self { path, list: Mutex::default() }
    }

    fn write(&self, line: &Value) {
        let file = OpenOptions::new().create(true).append(true).open(&self.path);
        // In one piece, so a process that is killed leaves no half of a line.
        let line = format!("{line}\n");
        let written = file.and_then(|mut file: File| file.write_all(line.as_bytes()));
        written.expect("the list of the witness can be written");
    }

    /// Writes down what is said and what the server answers. A yes that must not go out becomes an
    /// error.
    pub(crate) fn around(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        now: u64,
        rules: impl Fn() -> (Rules, bool),
        answer: impl FnOnce() -> Outcome,
    ) -> Outcome {
        let mut held = self.list.lock().unwrap_or_else(PoisonError::into_inner);
        let body = String::from_utf8_lossy(body);
        self.write(&json!({"method": method, "path": path, "now": now, "body": body}));
        let answer = answer();
        self.write(&match &answer {
            Ok(answer) => json!({"status": 200, "answer": answer}),
            Err(Refusal { status, code, detail, filed }) => {
                json!({"status": status, "code": code, "detail": detail, "filed": filed})
            }
        });
        let Ok(good) = &answer else { return answer };
        let is_file = path == "/v1/release" || (method == "PUT" && path.starts_with("/v1/people/"));
        let has = |name: &str| good[name].as_array().is_some_and(|all| !all.is_empty());
        if good["allow"] != true && !has("intervals") && !has("other_basis") && !is_file {
            return answer;
        }
        let List { entries, end, told } = &mut *held;
        *end = read(&self.path, *end, entries);
        let Some(last) = entries.last() else { return answer };
        let (rules, has_end) = rules();
        // With other rules everything has to be looked at again.
        let is_same = |told: &Told| told.rules == rules && told.has_end == has_end;
        let mut told = told.take().filter(is_same).unwrap_or_else(|| Told::new((rules, has_end)));
        told.go_on(entries);
        if told.lost > 0 {
            eprintln!("consent-server: the witness: {} stops were not in the stop log", told.lost);
        }
        if let Some((_, found)) = told.found.take_if(|(number, _)| *number == last.number) {
            self.write(&found);
        }
        let of_basis = text(&last.body, "session").filter(|_| path == "/v1/decisions");
        let why = std::mem::take(&mut told.wrong).into_iter().next();
        let why = why.or_else(|| {
            let question = question(entries, last)?;
            let why = told.objection(&question, good)?;
            Some(format!("a yes to {question:?}, and {why}"))
        });
        let why = why.or_else(|| {
            let question = question_of_intervals(last)?;
            let why = told.interval_objection(&question, good)?;
            Some(format!("intervals for {question:?}, and {why}"))
        });
        let why = why.or_else(|| told.basis_objection(&of_basis?, good));
        held.told = Some(told);
        match why {
            Some(why) => {
                let text = format!("request {}: {why}", held.entries.len());
                eprintln!("consent-server: THE WITNESS: {text}");
                // A test can take the error for a no. It looks for this when it ends.
                self.write(&json!({"alarm": text}));
                Err(Refusal::new(500, "no-was-lost", text))
            }
            None => answer,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use consent::PurposeRule;

    use super::*;

    fn rules() -> (Rules, bool) {
        let purpose = "record".parse().expect("a purpose");
        let rules = [(purpose, PurposeRule::new(About::Participant))].into();
        (Rules::new(1, rules).expect("rules"), false)
    }

    /// The answers can come in another order than somebody said them.
    #[test]
    fn a_yes_counts_from_when_it_was_said() {
        let start = 1_800_000_000_000;
        for (is_after, said) in [(false, 1500), (true, 2500)] {
            let name = format!("consent-witness-order-{}", std::process::id());
            let place = std::env::temp_dir().join(name);
            let _ = std::fs::remove_file(&place);
            let witness = Witness::new(place.clone());
            let say = |after: u64, path: &str, body: &Value, answer: Outcome| {
                let body = body.to_string();
                witness.around("POST", path, body.as_bytes(), start + after, rules, || answer)
            };
            let parties = json!({"parties": [{"kind": "human"}]});
            say(0, "/v1/sessions", &parties, Ok(json!({"session": "ses_a"}))).expect("a call");
            let answer = |after: u64, yes: bool, said: u64, handle: &str| {
                let at = crate::clock::to_text(start + said);
                let body = json!({"party": 0, "answers": {"record": yes}, "at": at});
                let filed = json!({"records": [{"purpose": "record", "handle": handle}]});
                say(after, "/v1/sessions/ses_a/evidence", &body, Ok(filed)).expect("filed");
            };
            answer(3000, false, 2000, "rec_no");
            answer(4000, true, said, "rec_yes");
            let prompt = json!({"purpose": "record", "session": "ses_a", "used_by": "x"});
            let basis = json!([{"party": 0, "record": "rec_yes"}]);
            let yes = json!({"allow": true, "decision": "dec_a", "basis": basis});
            let answer = say(5000, "/v1/decisions", &prompt, Ok(yes));
            let code = answer.err().map(|refusal| refusal.code);
            assert_eq!(code, (!is_after).then_some("no-was-lost"), "{said}");
            std::fs::remove_file(&place).expect("removed");
        }
    }

    /// Somebody agrees, takes it back, and the server says yes all the same. Without the second
    /// one it may.
    #[test]
    fn a_yes_that_goes_out_over_a_later_no_is_found() {
        let place = std::env::temp_dir().join(format!("consent-witness-{}", std::process::id()));
        let prompt = json!({"purpose": "record", "session": "ses_a", "used_by": "x"});
        let yes = json!({
            "allow": true, "decision": "dec_a", "basis": [{"party": 0, "record": "rec_a"}],
        });
        let no = json!({"session": "ses_a", "party": 0, "recipient": "Acme Ltd."});
        let refused = || Err(Refusal::new(400, "bad-recipient", "a recipient is a word"));
        // The last one agreed before the no, and that came later.
        for (is_stopped, is_restored, is_late) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (true, false, true),
            (false, false, true),
        ] {
            let _ = std::fs::remove_file(&place);
            std::fs::write(&place, "{\"copy\": \"first\"}\n").expect("written");
            let witness = Witness::new(place.clone());
            let time = Cell::new(1_800_000_000_000);
            let say = |path: &str, body: &Value, answer: Outcome| {
                let body = body.to_string();
                time.set(time.get() + 1000);
                witness.around("POST", path, body.as_bytes(), time.get(), rules, || answer)
            };
            let parties = json!({"parties": [{"kind": "human"}]});
            say("/v1/sessions", &parties, Ok(json!({"session": "ses_a"}))).expect("a call");
            let at = crate::clock::to_text(time.get() + 500);
            let agrees = json!({"party": 0, "answers": {"record": true}, "at": at});
            let filed = json!({"records": [{"purpose": "record", "handle": "rec_a"}]});
            let agree = || say("/v1/sessions/ses_a/evidence", &agrees, Ok(filed.clone()));
            if !is_late {
                agree().expect("a yes");
            }
            if is_stopped {
                say("/v1/withdrawals", &no, refused()).expect_err("the word is wrong");
            }
            if is_late {
                agree().expect("a yes");
            }
            if is_restored {
                witness.write(&json!({"restore": "first"}));
            }
            let answer = say("/v1/decisions", &prompt, Ok(yes.clone()));
            let code = answer.err().map(|refusal| refusal.code);
            let is_wrong = is_stopped || is_restored;
            let what = format!("{is_stopped} {is_restored} {is_late}");
            assert_eq!(code, is_wrong.then_some("no-was-lost"), "{what}");
            let list = std::fs::read_to_string(&place).expect("the list");
            assert_eq!(list.contains("\"alarm\""), is_wrong);
        }
        std::fs::remove_file(&place).expect("removed");
    }

    const NUMBER: &str = "+12025550123";

    fn asks(method: &str, path: &str, body: &Value, answer: &Value) -> Value {
        json!({"method": method, "path": path, "body": body, "answer": answer})
    }

    fn put(contacts: &Value) -> Value {
        let body = json!({"contacts": contacts});
        asks("PUT", "/v1/people/per_john", &body, &json!({"second_copy": true}))
    }

    /// John is on file with his number.
    fn has() -> Value {
        put(&json!([{"kind": "personal-mobile", "value": NUMBER}]))
    }

    fn release(off_file: u64) -> Value {
        let body = json!({"by": "x", "reason": "x", "two_stories": {"off_file": off_file}});
        asks("POST", "/v1/release", &body, &json!({"position": {}}))
    }

    fn damaged() -> Value {
        json!({"start": "stops.log: line 2 is damaged"})
    }

    /// What the witness says to the last one of these requests, with the marks in between.
    fn judged(name: &str, steps: &[&Value]) -> Option<&'static str> {
        let place =
            std::env::temp_dir().join(format!("consent-witness-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&place);
        let witness = Witness::new(place.clone());
        let mut code = None;
        for (step, time) in steps.iter().zip((1_800_000_000_000..).step_by(1000)) {
            let Some(method) = step["method"].as_str() else {
                witness.write(step);
                continue;
            };
            let path = step["path"].as_str().expect("a path");
            let (body, answer) = (step["body"].to_string(), step["answer"].clone());
            let is_refused = step["is_refused"] == true;
            let answer = || {
                let refusal =
                    || Refusal::new(409, "ask-again", "ask again").beside("", answer.clone());
                if is_refused { Err(refusal()) } else { Ok(answer.clone()) }
            };
            let said = witness.around(method, path, body.as_bytes(), time, rules, answer);
            code = said.err().map(|refusal| refusal.code);
        }
        std::fs::remove_file(&place).expect("removed");
        code
    }

    /// A call in which somebody agrees, and then a copy.
    fn agreed() -> [Value; 3] {
        let parties = json!({"parties": [{"kind": "human"}]});
        let at = crate::clock::to_text(1_800_000_001_000);
        let body = json!({"party": 0, "answers": {"record": true}, "at": at});
        let filed = json!({"records": [{"purpose": "record", "handle": "rec_a"}]});
        [
            asks("POST", "/v1/sessions", &parties, &json!({"session": "ses_a"})),
            asks("POST", "/v1/sessions/ses_a/evidence", &body, &filed),
            json!({"copy": "first"}),
        ]
    }

    /// The server says yes, by what was agreed first.
    fn yes() -> Value {
        let body = json!({"purpose": "record", "session": "ses_a", "used_by": "x"});
        let basis = json!([{"party": 0, "record": "rec_a"}]);
        let answer = json!({"allow": true, "decision": "dec_a", "basis": basis});
        asks("POST", "/v1/decisions", &body, &answer)
    }

    fn named(person: &str) -> Value {
        let answer = json!({"party": 0, "second_copy": false});
        asks("POST", "/v1/sessions/ses_a/parties/0", &json!({"taken_for": person}), &answer)
    }

    fn closed() -> Value {
        json!({"start": "the stop log is not the one of this database"})
    }

    /// Two closed servers, one after the other, hear who is on a line. If the first one refuses the name,
    /// there is one story, and the call is in doubt from then on.
    #[test]
    fn a_name_that_is_refused_is_no_story() {
        let mut refused = named("per_jane");
        refused["is_refused"] = true.into();
        let first = || json!({"restore": "first"});
        for (name, one, code) in [
            ("refused", Some(refused.clone()), None),
            ("accepted", Some(named("per_jane")), Some("no-was-lost")),
        ] {
            let mut steps = agreed().to_vec();
            steps.extend([first(), closed()]);
            steps.extend(one);
            steps.extend([release(0), first(), closed(), named("per_john"), release(0)]);
            assert_eq!(judged(name, &steps.iter().collect::<Vec<_>>()), code, "{name}");
        }
        for (name, one, code) in
            [("doubt", Some(refused), Some("no-was-lost")), ("no-doubt", None, None)]
        {
            let mut steps = agreed().to_vec();
            steps.extend(one);
            steps.push(yes());
            assert_eq!(judged(name, &steps.iter().collect::<Vec<_>>()), code, "{name}");
        }
    }

    /// Somebody says no, a copy from before comes back, and they say the same again. That is no other
    /// act, so after a second restore it is no story of its own. The first no is one.
    #[test]
    fn a_no_that_is_said_again_after_a_restore_is_no_story() {
        let body = json!({"session": "ses_a", "party": 0});
        let answer = json!({"done": true, "reached": "conversation", "second_copy": true});
        let no = || asks("POST", "/v1/withdrawals", &body, &answer);
        for (name, one, last, code) in [
            ("again", Some(no()), None, None),
            ("once", None, None, Some("no-was-lost")),
            ("lost-no", Some(no()), Some(yes()), Some("no-was-lost")),
        ] {
            let mut steps = agreed().to_vec();
            steps.extend(one);
            steps.extend([json!({"start": ""}), json!({"restore": "first"}), json!({"start": ""})]);
            steps.extend([json!({"copy": "second"}), no(), json!({"start": ""})]);
            steps.extend([json!({"restore": "second"}), closed(), named("per_john"), release(0)]);
            steps.extend(last);
            assert_eq!(judged(name, &steps.iter().collect::<Vec<_>>()), code, "{name}");
        }
    }

    /// The log is lost with an older copy, and then somebody finds a newer one, in which John is erased.
    /// Since then he was put on file again. So the release has to take him off file.
    #[test]
    fn an_erasure_in_a_newer_copy_than_the_stop_log_is_a_second_story() {
        for off_file in [0, 1] {
            let steps = [
                json!({"copy": "first"}),
                has(),
                asks("DELETE", "/v1/people/per_john", &Value::Null, &json!({"second_copy": true})),
                json!({"copy": "newer"}),
                json!({"restore": "first"}),
                json!({"gone": "first"}),
                damaged(),
                release(0),
                has(),
                json!({"restore": "newer"}),
                json!({"start": "the stop log is not the one of this database"}),
                release(off_file),
            ];
            let steps: Vec<&Value> = steps.iter().collect();
            assert_eq!(judged("erased", &steps), (off_file == 0).then_some("no-was-lost"));
        }
    }

    /// Somebody sends STOP, and gets a message all the same after a copy came back. In between a part
    /// of the stop log could not be read, or all of it was lost.
    #[test]
    fn a_stop_goes_on_over_a_stop_log_that_was_lost() {
        let release = || release(0);
        let stop = || {
            let body = json!({"channel": "text-message", "from": NUMBER, "text": "STOP"});
            asks("POST", "/v1/replies", &body, &json!({"result": "stopped"}))
        };
        let first = || json!({"restore": "first"});
        // He was taken out where nobody can read it, and is put in again. The first copy does not have
        // him. With one that has him nothing is asked here.
        let unread = vec![
            json!({"copy": "first"}),
            has(),
            put(&json!([])),
            first(),
            damaged(),
            release(),
            has(),
            stop(),
            first(),
            json!({"whole": "before the damage is only what the copy has"}),
            damaged(),
            release(),
            has(),
        ];
        // The log is lost with the older one of two copies, and then somebody finds the newer one.
        let lost = vec![
            has(),
            json!({"copy": "first"}),
            stop(),
            json!({"copy": "second"}),
            first(),
            json!({"gone": "first"}),
            damaged(),
            release(),
            has(),
            json!({"restore": "second"}),
            json!({"start": "the stop log is not the one of this database"}),
            release(),
        ];
        let parties = json!({"parties": [{"kind": "human", "taken_for": "per_john"}]});
        let question = "/v1/sessions/ses_a/confirmations";
        let end = [
            asks("POST", "/v1/sessions", &parties, &json!({"session": "ses_a"})),
            asks("POST", question, &json!({"party": 0}), &json!({"confirmation": "cnf_a"})),
            json!({"message": NUMBER}),
            has(),
        ];
        for (name, steps) in [("unread", unread), ("lost", lost)] {
            for has_stopped in [true, false] {
                let steps = steps.iter().filter(|step| has_stopped || **step != stop());
                let code = judged(name, &steps.chain(&end).collect::<Vec<_>>());
                assert_eq!(code, has_stopped.then_some("no-was-lost"), "{name} {has_stopped}");
            }
        }
    }
}
