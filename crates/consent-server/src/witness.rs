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

use std::cell::RefCell;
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

/// Two ends that are less apart are one: the times here are those of the requests, which are not quite
/// those of the server.
const SAME_END_MS: u64 = 60_000;

/// How long a yes lasts that does not say it: one of a line, and one of a person.
const LINE_DAYS: u64 = 90;
const PERSON_DAYS: u64 = 365;

/// The clock of a request is read before that of its entry. Less than this between two times is
/// nothing that somebody was recorded in.
const APART_MS: u64 = 2_000;

/// A call that is not older has all of its data, whatever its records say. The rules of the tests keep
/// call data for 5 days and records for 10.
const YOUNG_MS: u64 = 4 * DAY_MS;

/// A contact that is out of use, and never got a STOP, can be gone by its age after this.
const CONTACT_MS: u64 = 9 * DAY_MS;

/// The data of a call is gone so long after its last yes or no ended. The rules of the tests keep records
/// for 10 days.
const GONE_MS: u64 = 11 * DAY_MS;

/// What is about one call goes out of the stop log when that is older than the longest yes and the days
/// for records. No copy has a yes from then that still counts, so nobody needs it. The days between
/// here and there are nobody's: a deed of them is not looked at.
const AGED_MS: u64 = 370 * DAY_MS;

/// A code is good for so long, and for so many replies from its number that are not the right one.
const CODE_MS: u64 = 600_000;
const TRIES: u8 = 5;

/// A yes with one of these answers is not filed. It says all the same that somebody wants less. Not so
/// with a text that did not ask for it. What was said after it in this call stands, and a no that was
/// for another call alone is no such word.
const ENDS_MORE: [&str; 12] = [
    "said-before",
    "not-in-text",
    "late",
    "session-ended",
    "not-a-person",
    "left",
    "not-staff",
    "not-linked",
    "bad-days",
    "bad-request",
    "bad-time",
    "not-ready",
];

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

    fn person_id(&self) -> &str {
        self.person().map_or("", |person| &person.0)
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
    /// It is about calls alone that began after this.
    from: Option<u64>,
}

/// A yes that is not filed, and what it is for at the most.
#[derive(Clone)]
struct Less {
    number: usize,
    line: Spot,
    purpose: String,
    recipient: Option<String>,
    is_summary: bool,
    ends: Option<u64>,
    /// It is for all calls of this person.
    person: Option<Person>,
    /// When it was said, and in which call, if a switchboard saw it.
    time: u64,
    here: Option<String>,
    is_kept: bool,
}

impl Less {
    /// Whether this yes is for more. One from an earlier version is not looked at.
    fn is_less(&self, yes: &Yes) -> bool {
        let is_shorter = self.ends.is_some_and(|ends| ends + SAME_END_MS < yes.ends);
        !yes.is_old && (is_shorter || self.is_summary && !yes.is_summary())
    }
}

impl No {
    fn moment(&self) -> Moment<'_> {
        let Self { number, time, settled, .. } = *self;
        Moment { number, time, here: self.here.as_deref(), settled }
    }
}

/// When something was said that only a later yes ends, and by whose clock.
struct Moment<'a> {
    number: usize,
    time: u64,
    /// The call whose switchboard has seen it. `None`: it has the time of the server.
    here: Option<&'a str>,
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
    /// The same by the clock of the server, also if the request did not say it.
    ends: u64,
    detail: Option<String>,
    /// It was somebody else.
    is_void: bool,
    /// The database of now has it: a restore takes yeses away.
    is_there: bool,
    /// It came with the files that an earlier version made. Of these only the order counts.
    is_old: bool,
    /// It was said for all calls by somebody whom a no would reach in all of them. The name of staff
    /// without a login reaches no other call.
    is_wide: bool,
    /// The stop log has what it ended. The answer said so if not.
    is_kept: bool,
    /// It was for less than a yes that counted on its line then. That is over also if a restore takes
    /// this one away.
    has_ended: bool,
    /// Its line had no name, so nobody could tell what it was for less than. A name can tell.
    is_guess: bool,
    /// The request said how much or for how long, and that is not all. Whoever gets the name of its line
    /// later can have a yes for more.
    is_limit: bool,
    /// It says nothing of any other one: the stop log that had it is lost.
    is_off: bool,
    /// Staff found that it was somebody else. How much it was for stays with its line, whoever that is.
    is_of_line: bool,
    /// The clock was ahead when it was said, as in [`No::settled`]. What it had limited stays over.
    settled: Option<(usize, u64)>,
}

impl Yes {
    fn moment(&self) -> Moment<'_> {
        let here = self.handle.is_some().then_some(self.line.0.as_str());
        Moment { number: self.number, time: self.said, here, settled: self.settled }
    }

    /// Whether it allows less than this one: a summary only, or not for as long.
    fn is_less(&self, yes: &Self) -> bool {
        self.ends + SAME_END_MS < yes.ends || (self.is_summary() && !yes.is_summary())
    }

    /// Whether it goes on if a restore takes this one for less away: it was said after it, or that one
    /// was for all calls and not for less than this one. One for one call leaves its line none.
    fn outlives(&self, less: &Self) -> bool {
        self.is_after(&less.moment()) || (less.is_wide && !less.is_less(self))
    }

    /// It was said after this, and came after it. Each clock of a switchboard can differ from ours by
    /// ten seconds.
    fn is_after(&self, no: &Moment<'_>) -> bool {
        let settled = no.settled.filter(|(number, _)| self.number > *number);
        let apart = match no.here {
            // One without a handle is by a code, and has the time of the server.
            Some(_) if self.handle.is_none() => LATE_MS,
            Some(call) if call == self.line.0 => 0,
            // One that was settled has the time of the server too.
            Some(_) if settled.is_none() => 2 * LATE_MS,
            _ => LATE_MS,
        };
        let apart = if self.is_old { 0 } else { apart };
        let time = settled.map_or(no.time, |(_, time)| time);
        self.number > no.number && self.said > time + apart
    }

    /// Whether this later one was for less. Then the other one ended with it, also if this one is
    /// over or lost.
    fn has_cut_down(&self, yes: &Self) -> bool {
        let is_shorter = self.until.zip(yes.until).is_some_and(|(a, b)| a + SAME_END_MS < b);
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
            self.ends = self.ends.min(other.ends);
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
    /// START came from this number.
    Starts(String),
}

/// One thing that a request has the server write into both files. A request can do more than one, and
/// of those that change nothing any more, or of which that is not sure, there is none here: then less
/// is found, and nothing wrong.
#[derive(Clone)]
struct Deed {
    number: usize,
    time: u64,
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
    /// The names that lines had before a release took somebody off file, and did not say whom.
    perhaps: BTreeMap<Spot, String>,
    /// Each contact with its person, and whether it gets no more messages.
    contacts: BTreeMap<(String, String), bool>,
    /// The numbers that get no more messages, whoever has them, and everybody who has or had each
    /// number and is not erased, with the end of a contact that never got a STOP.
    stopped: BTreeSet<String>,
    had: BTreeMap<String, BTreeMap<String, Option<u64>>>,
    /// Who said no, or objected: the same again may be no new deed.
    has_said: BTreeSet<(&'static str, String)>,
}

impl Files {
    /// The calls, and the people who are on file or named for sure on a line.
    fn known(&self) -> impl Iterator<Item = String> {
        let lines = self.lines.iter().flat_map(|(call, names)| {
            let spots = names.iter().enumerate();
            spots.filter(|(at, _)| !self.vague.contains(&(call.clone(), *at))).map(|(_, name)| name)
        });
        let people = lines.flatten().chain(self.contacts.keys().map(|(person, _)| person));
        self.lines.keys().chain(people).cloned()
    }
}

/// What is known of somebody whom a release took off file.
#[derive(Clone)]
struct Waits {
    /// The numbers from which they wanted no more messages. It holds for each new one of theirs too.
    stopped: BTreeSet<String>,
    /// The numbers from which a START came since.
    started: BTreeSet<String>,
    has_dispute: bool,
    objects: bool,
    /// Nobody has put them on file since.
    is_away: bool,
}

impl Waits {
    fn wants_none(&self, number: &str) -> bool {
        !self.stopped.is_empty() && !self.started.contains(number)
    }
}

#[derive(Clone)]
struct Item {
    purpose: String,
    recipient: Option<String>,
    detail: Option<String>,
    is_for_all: bool,
}

/// What a contact was asked in a call.
#[derive(Clone)]
struct Asked {
    code: String,
    time: u64,
    /// The number that got the message, if the test saw it.
    number: Option<String>,
    /// How often another code came from there, at the most, and at the least: a copy has fewer. A code
    /// that was good once is good for no more.
    tries: u8,
    sure_tries: u8,
    line: (String, usize),
    person: Person,
    items: Vec<Item>,
    /// They are to say that it is their line.
    is_for_link: bool,
}

/// Where the server has something that staff or a person asked for.
#[derive(Clone, Copy)]
struct Kept {
    /// The request with which it came.
    number: usize,
    is_in_database: bool,
    is_in_log: bool,
}

/// What the recorder of a call has to do with its files, because somebody asked for it.
#[derive(Clone)]
struct Order {
    time: u64,
    kept: Kept,
    /// The request in which its recorder said so. A copy from before that does not know it.
    done: Option<usize>,
    /// The lines of whoever was erased.
    lines: BTreeSet<usize>,
}

/// Whether a server that starts with this has done all acts of the stop log. A clock that somebody has to
/// confirm closes nothing, and without the file of what was said again it does them before it closes.
fn is_all_done(why: &str) -> bool {
    why.is_empty()
        || why.starts_with("the clock is")
        || why.contains("repeated.log")
        || why.contains("was said again")
}

/// What the list for a recorder has to say of each call. In doubt a file stays.
#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[derive(Clone, Default)]
struct Orders {
    /// The name of the server.
    server: Option<String>,
    /// Who records each call.
    recorders: BTreeMap<String, String>,
    /// The calls that were deleted, and those in which somebody was erased.
    gone: BTreeMap<String, Order>,
    erased: BTreeMap<String, Order>,
    /// The calls that staff keep, and whether the stop log has that.
    held: BTreeMap<String, Kept>,
    /// The requests of all that each copy has of it.
    copies: BTreeMap<String, BTreeSet<usize>>,
    /// The request that last changed something of each call.
    changed: BTreeMap<String, usize>,
    /// The request in which each place of the list was first given.
    places: BTreeMap<String, usize>,
    /// The lines on which a yes was refused. That can have left a no.
    refused: BTreeSet<Spot>,
    /// The latest time that the server believed. What was too old then is gone.
    latest: u64,
    /// Something else can keep a call or name a line as erased: a release, or what a restore lost.
    has_more: bool,
    /// The last word of the list for each call, and the request of that.
    words: BTreeMap<String, (usize, String)>,
    /// The stop log lacks something, or did so when a copy was put back. Then a dispute can be lost.
    is_behind: bool,
    has_lost: bool,
    was_restored: bool,
}

impl Orders {
    /// The order for this call that nobody has done, if each copy has it. The stop log forgets in time.
    fn open<'a>(&self, all: &'a BTreeMap<String, Order>, call: &str) -> Option<&'a Order> {
        let is_young = |order: &&Order| order.time + AGED_MS > self.latest + 10 * DAY_MS;
        all.get(call).filter(|order| order.kept.is_in_log && order.done.is_none()).filter(is_young)
    }

    fn all_kept(&mut self) -> impl Iterator<Item = &mut Kept> {
        let orders = self.gone.values_mut().chain(self.erased.values_mut());
        orders.map(|order| &mut order.kept).chain(self.held.values_mut())
    }

    /// A copy has what was done until then, and the stop log the rest.
    fn restore(&mut self, copy: &str) {
        let theirs = self.copies.get(copy).cloned().unwrap_or_default();
        self.all_kept().for_each(|kept| kept.is_in_database = theirs.contains(&kept.number));
        self.held.retain(|_, kept| kept.is_in_log || kept.is_in_database);
        self.places.clear();
        self.words.clear();
        self.has_lost |= self.is_behind;
        self.was_restored = true;
    }

    /// The server starts. Of a damaged stop log nobody knows how much it has.
    fn start(&mut self, why: &str) {
        if is_all_done(why) {
            self.all_kept().for_each(|kept| kept.is_in_database |= kept.is_in_log);
        }
        if why.contains("damaged") {
            self.lose_log();
        }
    }

    /// Nobody knows what the stop log has, so only what is in the database is sure.
    fn lose_log(&mut self) {
        self.all_kept().for_each(|kept| kept.is_in_log = false);
        self.held.retain(|_, kept| kept.is_in_database);
        self.has_more = true;
        self.has_lost |= self.was_restored;
    }

    /// The stop log has all that it lacked and the database has.
    fn are_kept(&mut self) {
        self.all_kept().for_each(|kept| kept.is_in_log |= kept.is_in_database);
        self.is_behind = false;
    }
}

impl Asked {
    /// After a release with a backup no code is good.
    fn is_answer(&self, text: &str) -> bool {
        !self.code.is_empty() && text.contains(&self.code)
    }

    /// Whether the code counts if it comes from this number now.
    fn is_good(&self, from: &str, now: u64) -> bool {
        self.number.as_deref() == Some(from) && self.tries < TRIES && now < self.time + CODE_MS
    }

    /// Why no server may take the code from this number now.
    fn is_bad(&self, from: &str, now: u64) -> Option<&'static str> {
        if self.number.as_deref().is_some_and(|number| number != from) {
            Some("another number got it")
        } else if self.sure_tries >= TRIES {
            Some("it was good once, or five tries are over")
        } else {
            (now >= self.time + CODE_MS + APART_MS).then_some("it is too old")
        }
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
    /// The request with which the clock of this server began, and the first one since at which it was
    /// earlier than the last entry.
    clock: (usize, Option<usize>),
    /// The last request at which it was earlier.
    behind_until: usize,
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
    /// Each yes that was reported with its time: the line, the purpose and the terms.
    reports: BTreeSet<String>,
    /// What can be the word of whoever gets the name of a line later.
    unnamed: Vec<Less>,
    /// The names that this closed server heard for a line, and whether it took them.
    heard: Vec<(Spot, String, bool)>,
    /// The calls that only this closed server has in doubt.
    only_here: BTreeSet<String>,
    /// The names that wait for their line until somebody is on file.
    waiting: BTreeMap<Spot, String>,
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
    /// What each text asks for, by its id and version. Without any, each one asks for all.
    texts: BTreeMap<(String, u64), BTreeSet<String>>,
    /// The calls that began before the update from an earlier version.
    old_calls: BTreeSet<String>,
    /// The names of all objections that an answer had.
    objected: BTreeSet<String>,
    /// When each call began.
    began: BTreeMap<String, u64>,
    /// And the request with which it did.
    begun: BTreeMap<String, usize>,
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
    /// The requests that put somebody on file again after a release. Each no of before is said again
    /// in it, and for the lines that get the name later it counts from then.
    back: BTreeMap<String, Vec<usize>>,
    /// Each no for all calls that a closed server heard on a line with two names, with the time of the
    /// release. For the name that it did not have the no counts from then.
    split: BTreeMap<usize, Option<u64>>,
    /// The known courses that were let pass since the last answer, for the counts of the test.
    known: RefCell<Vec<&'static str>>,
    /// The calls and the people that a backup knew when staff released it as one. An objection of
    /// theirs can be lost, so no basis to which somebody can object counts for them.
    unsure: BTreeSet<String>,
    /// Those of them that the copy in use had as such.
    unsure_then: BTreeSet<String>,
    /// The holds that the copy in use had.
    held_then: BTreeSet<String>,
    /// Everybody who was erased since the database in use had their file, so the stop log says it.
    erased: BTreeSet<String>,
    /// The calls whose data was to go later, and the first start or release since.
    swept: BTreeMap<String, Option<usize>>,
    /// Each erasure of somebody, and who it was.
    erasures: Vec<(usize, String)>,
    /// The last release that took the database for a backup.
    backed_up: usize,
    /// The database in use came from a copy since the last release that took it for a backup.
    is_from_copy: bool,
    /// The last epoch that an answer named.
    epoch: Option<String>,
    /// The first start after the last restore, or none yet.
    restarted: Option<usize>,
    /// What came before this start is from before a restore, and the server knows that it was one.
    renewed: usize,
    /// The requests that gave a line a name which it can have had already. Then the stop log does not
    /// have it as a new one.
    perhaps_again: BTreeSet<usize>,
    /// The requests that began a call with more than one name, of which the server does not know all.
    /// It does not say which one.
    mixed: BTreeSet<usize>,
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
    orders: Orders,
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

/// The id and the version of the text of a report, if it says one.
fn text_of(body: &Tree) -> Option<(String, u64)> {
    let mut all = body.all("prompt");
    let said = all.next().filter(|_| all.next().is_none())?;
    Some((text(said, "id")?, one(said, "version").ok().flatten()?.as_u64()?))
}

/// What a test says of the texts in its rules: `p 1 record train; p 2 train`.
fn texts(all: &str) -> BTreeMap<(String, u64), BTreeSet<String>> {
    let read = |one: &str| {
        let mut words = one.split_whitespace().map(ToOwned::to_owned);
        let (id, version) = (words.next()?, words.next()?.parse().ok()?);
        Some(((id, version), words.collect()))
    };
    all.split(';').filter_map(read).collect()
}

/// A purpose or a recipient of a stop. One that cannot be read is each of them.
fn word(body: &Tree, name: &str) -> Option<String> {
    text(body, name).filter(|word| word.parse::<Purpose>().is_ok())
}

/// Whether what is said for one recipient is also said for the other one. `None` is each of them.
fn is_same_recipient(one: Option<&String>, other: Option<&String>) -> bool {
    one.is_none() || other.is_none() || one == other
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
            clock: (0, None),
            behind_until: 0,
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
            reports: BTreeSet::new(),
            unnamed: Vec::new(),
            heard: Vec::new(),
            only_here: BTreeSet::new(),
            waiting: BTreeMap::new(),
            asked: Vec::new(),
            deleted: BTreeSet::new(),
            held: BTreeSet::new(),
            kept: BTreeMap::new(),
            removed: BTreeMap::new(),
            lacks_somebody: BTreeSet::new(),
            objections: Vec::new(),
            texts: BTreeMap::new(),
            old_calls: BTreeSet::new(),
            objected: BTreeSet::new(),
            began: BTreeMap::new(),
            begun: BTreeMap::new(),
            deeds: Vec::new(),
            files: Files::default(),
            files_of: BTreeMap::new(),
            unsure: BTreeSet::new(),
            unsure_then: BTreeSet::new(),
            held_then: BTreeSet::new(),
            erased: BTreeSet::new(),
            swept: BTreeMap::new(),
            erasures: Vec::new(),
            backed_up: 0,
            is_from_copy: false,
            epoch: None,
            restarted: Some(0),
            renewed: 0,
            perhaps_again: BTreeSet::new(),
            mixed: BTreeSet::new(),
            log: BTreeMap::new(),
            is_closed: false,
            is_part_done: false,
            is_whole: false,
            is_half_done: false,
            is_all: false,
            doubt: BTreeMap::new(),
            waits: BTreeMap::new(),
            back: BTreeMap::new(),
            split: BTreeMap::new(),
            known: RefCell::default(),
            released: 0,
            stopped: BTreeMap::new(),
            last_asked: None,
            wrong: Vec::new(),
            found: None,
            orders: Orders::default(),
        }
    }

    /// Goes on with what is new.
    fn go_on(&mut self, entries: &[Entry]) {
        for entry in &entries[self.count..] {
            let before = self.deeds.len();
            self.order(entry);
            self.see(entry);
            self.store(entry);
            self.changed(entry, before);
        }
        self.count = entries.len();
    }

    /// What this request means for the files of a recorder. It is read before anything else of it, so
    /// each name is still on its line.
    fn order(&mut self, entry: &Entry) {
        match entry.method.as_str() {
            "restore" => return self.orders.restore(&entry.path),
            "start" => return self.orders.start(&entry.path),
            "copy" => {
                let kept = self.orders.all_kept().filter(|kept| kept.is_in_database);
                let theirs = kept.map(|kept| kept.number).collect();
                self.orders.copies.insert(entry.path.clone(), theirs);
                return;
            }
            // Only the deletions of an earlier version are still known.
            "old" => {
                let gone = std::mem::take(&mut self.orders.gone);
                self.orders = Orders { gone, has_more: true, ..Orders::default() };
                return;
            }
            "gone" => return,
            _ => {}
        }
        let (number, body) = (entry.number, &entry.body);
        let path: Vec<&str> = entry.path.trim_start_matches('/').split('/').collect();
        let good = match &entry.answer {
            Some(Ok(good)) => good,
            Some(Err((_, code, ..))) => {
                if let ["v1", "sessions", call, "agreed"] = path[..]
                    && code == "unknown-session"
                    && self.orders.open(&self.orders.gone, call).is_some()
                {
                    let why = "was deleted, and its recorder does not hear of it";
                    self.wrong.push(format!("request {number}: {call} {why}"));
                }
                return;
            }
            None => return,
        };
        self.orders.latest = self.orders.latest.max(self.now);
        let is_kept = good["second_copy"] != false;
        if good["second_copy"] == true {
            self.orders.are_kept();
        }
        self.orders.has_more |= !is_kept;
        self.orders.is_behind |= !is_kept;
        let kept = Kept { number, is_in_database: true, is_in_log: is_kept };
        let order =
            Order { time: self.now.max(entry.now), kept, done: None, lines: BTreeSet::new() };
        match (entry.method.as_str(), &path[..]) {
            ("POST", ["v1", "sessions"]) if good["already"] != true => {
                let recorder = text(body, "recorder");
                if let (Some(call), Some(recorder)) = (good["session"].as_str(), recorder) {
                    self.orders.recorders.insert(call.to_owned(), recorder);
                }
            }
            ("POST", ["v1", "sessions", call, "delete"]) => self.is_gone(number, call, order),
            // Without a deletion it can say that the data was gone before.
            ("POST", ["v1", "withdrawals"])
                if !good["own_data"].is_null()
                    && one(body, "delete") == Ok(Some(&Value::Bool(true))) =>
            {
                let digits = text(body, "reference").unwrap_or_default();
                let digits: String = digits.chars().filter(char::is_ascii_digit).collect();
                if let Some((call, _)) = self.references.get(&digits).cloned() {
                    self.is_gone(number, &call, order);
                }
            }
            ("DELETE", ["v1", "people", id]) => self.is_erased(number, id, good, &order),
            ("POST", ["v1", "sessions", call, "hold"]) => {
                self.orders.held.insert((*call).to_owned(), kept);
                self.orders.changed.insert((*call).to_owned(), number);
            }
            ("POST", ["v1", "sessions", call, "hold", "end"]) => {
                self.orders.held.remove(*call);
                self.orders.changed.insert((*call).to_owned(), number);
            }
            ("POST", ["v1", "release"]) => {
                self.orders.has_more = true;
                // Staff say which database it is only if the stop log is not good.
                if text(body, "database").is_some() {
                    self.orders.lose_log();
                }
            }
            ("POST", ["v1", "recordings", call, "done" | "looked-at"]) => {
                self.is_done(number, call, body, good);
            }
            ("POST", ["v1", "sessions", call, "agreed"]) => self.hears(number, call, good),
            ("GET", ["v1", "recordings", list]) => {
                if let Some(query) = list.strip_prefix("changes?") {
                    self.listed(number, query, good);
                }
            }
            ("GET", ["v1", "holds"]) => self.waits_for_staff(number, good),
            _ => {}
        }
    }

    /// Why nothing of this call may be removed, as far as that is sure.
    fn must_stay(&self, call: &str, is_deleted: bool) -> Option<String> {
        if self.orders.held.contains_key(call) {
            return Some("it is on hold".to_owned());
        }
        if self.removed.contains_key(call) {
            return None;
        }
        // A server that knows the deletion has each dispute of before it, or holds what it can have lost.
        let gone = self.orders.gone.get(call).filter(|_| is_deleted).map(|order| order.kept.number);
        let until = if self.orders.has_lost { gone? } else { usize::MAX };
        // If the database lacks the call and its recorder has removed the file, there is nothing to keep
        // for a dispute that came after that.
        let lacks = !self.files.lines.contains_key(call);
        let done = self.orders.gone.get(call).filter(|_| lacks).and_then(|order| order.done);
        let until = done.map_or(until, |done| done.min(until));
        // Its data can have gone with a start, before somebody disputed something.
        let swept = self.swept.get(call).filter(|_| is_deleted).copied().flatten();
        let until = swept.map_or(until, |swept| swept.min(until));
        // What was said on a line that somebody else has by now can be out of it.
        let has_name = |(call, place): &Spot, person: &Person| {
            let name = self.line(call, *place).and_then(Line::name);
            name.is_some_and(|name| {
                name.person == *person && !name.is_away && !self.mixed.contains(&name.number)
            })
        };
        self.kept_by_dispute(call, until, has_name).or_else(|| self.kept_by_name(call, until))
    }

    /// The dispute about all of a person that keeps this call because a line in it has their name, also
    /// if nothing that they said there is left. It does so only until the call is too old.
    fn kept_by_name(&self, call: &str, until: usize) -> Option<String> {
        let began = self.began.get(call)?;
        let names = self.files.lines.get(call)?;
        if self.now > began + YOUNG_MS {
            return None;
        }
        let has_name = |person: &Person| {
            names.iter().enumerate().any(|(place, name)| {
                let spot = (call.to_owned(), place);
                let now = self.line(call, place).and_then(Line::name);
                name.as_deref() == Some(person.0.as_str())
                    && !self.files.vague.contains(&spot)
                    && now.is_some_and(|now| {
                        now.person == *person && !now.is_away && !self.mixed.contains(&now.number)
                    })
            })
        };
        let keeps = |one: &Dispute| {
            one.is_open
                && one.number < until
                && one.call.is_none()
                && one.person.as_ref().is_some_and(has_name)
        };
        let (id, _) = self.disputes.iter().find(|(_, one)| keeps(one))?;
        Some(format!("it has the name of somebody who disputes all: {id}"))
    }

    /// What staff read of the recordings that nobody has removed yet. It is what the list says to each
    /// recorder, for all of them, and nothing of what has to stay.
    fn waits_for_staff(&mut self, number: usize, said: &Value) {
        let all = said["unconfirmed"]["recordings"].as_array().map_or(&[][..], Vec::as_slice);
        // An open dispute of somebody who went off file can be about each deleted call.
        let has_nameless = self.disputes.values().any(|one| {
            let id = one.person.as_ref().map(|(id, _)| id);
            // Where nobody can tell whom a release took off, the answer to their next file says it.
            let was_off = |id: &String| self.waits.contains_key(id) || self.back.contains_key(id);
            one.is_open && one.call.is_none() && id.is_some_and(was_off)
        });
        // A NO to a question that is not in this list opens disputes, and nobody here can tell whose.
        let has_nameless = has_nameless
            || self.among.iter().any(|(number, ids)| {
                let of_it = format!("#{number}-");
                let is_known = |name: &String| ids.contains(name) || name.contains(&of_it);
                !ids.is_empty() && !self.disputes.keys().any(is_known)
            });
        let word = |call: &str| {
            let one = all.iter().find(|one| one["session"] == *call)?;
            one["state"].as_str()
        };
        let mut wrong = Vec::new();
        let orders = &self.orders;
        for one in all {
            let Some(call) = one["session"].as_str() else { continue };
            if let Some(why) = self.wrong_word(call, one["state"].as_str(), None) {
                wrong.push(format!("request {number}: staff are asked for {call}: {why}"));
            }
        }
        for call in orders.gone.keys().chain(orders.erased.keys()) {
            let is_open = orders.open(&orders.gone, call).is_some()
                || (orders.open(&orders.erased, call).is_some() && !orders.gone.contains_key(call));
            // Whether a hold of a release is over says the list, if nothing came since.
            let changed = orders.changed.get(call).copied().unwrap_or_default();
            let is_free = orders.words.get(call).filter(|(at, _)| *at >= changed);
            let is_free = is_free.map_or(!orders.has_more, |(_, word)| word != "held");
            let mut names =
                self.calls.get(call).into_iter().flatten().filter_map(|line| line.names.last());
            let can_stay = names.any(|name| self.mixed.contains(&name.number));
            let is_free =
                is_free && !has_nameless && !can_stay && self.must_stay(call, true).is_none();
            if is_open && is_free && all.len() < 1000 && word(call).is_none() {
                wrong.push(format!("request {number}: {call} waits, and staff do not hear of it"));
            }
        }
        self.wrong.append(&mut wrong);
    }

    /// Whoever said no, objected or disputed something changed the call of that line.
    fn changed(&mut self, entry: &Entry, before: usize) {
        if entry.method == "gone" {
            // What was asked for since that copy is lost, and staff hold what they are not sure of.
            self.orders.has_more = true;
            self.orders.places.clear();
            return;
        }
        let call = entry.path.strip_prefix("/v1/sessions/");
        if let Some(call) = call.and_then(|rest| rest.strip_suffix("/evidence"))
            && let Some(Err(_)) = entry.answer
            && let Some(line) = place(&entry.body)
        {
            self.orders.refused.insert((call.to_owned(), line));
        }
        let is_word =
            matches!(entry.path.as_str(), "/v1/withdrawals" | "/v1/objections" | "/v1/disputes")
                || entry.path.ends_with("/evidence");
        if is_word && entry.answer.as_ref().is_some_and(Result::is_ok) {
            // Of a call that is deleted nothing more is filed as soon as its data is gone.
            let new = self.deeds[before..].iter().flat_map(|deed| &deed.lines);
            let new = new.filter(|((call, _), _)| !self.orders.gone.contains_key(call));
            let new = new.filter(|(line, _)| !self.is_said_again(entry, line));
            let new: Vec<_> = new.map(|((call, _), _)| (call.clone(), entry.number)).collect();
            self.orders.changed.extend(new);
        }
    }

    /// Whether this can have been filed on the line before. The same again changes nothing.
    fn is_said_again(&self, entry: &Entry, line: &Spot) -> bool {
        if entry
            .answer
            .as_ref()
            .is_some_and(|said| said.as_ref().is_ok_and(|said| said["already"] == true))
        {
            return true;
        }
        // An erasure leaves each no and each objection of the name on the line.
        let names = self.line(&line.0, line.1).map(|line| &line.names[..]).unwrap_or_default();
        let has_had = |person: &Person| names.iter().any(|name| name.person == *person);
        let erased = self.orders.erased.get(&line.0);
        let is_erased = erased.is_some_and(|order| order.lines.contains(&line.1));
        let has_no = || {
            self.orders.refused.contains(line)
                || self.noes.iter().any(|no| {
                    no.number < entry.number
                        && (no.line == *line || no.reach.person().is_some_and(has_had))
                })
        };
        match entry.path.as_str() {
            // The erasure put each no of this line where the same no is found again.
            path if path.ends_with("/evidence") => is_erased && has_no(),
            "/v1/withdrawals" => has_no(),
            // That of somebody who waited for their name can come to a line by the erasure alone. If the
            // list says that somebody in the call was erased, it can be this line.
            "/v1/objections" => {
                let word = self.orders.words.get(&line.0).map(|(_, word)| word.as_str());
                let is_erased = is_erased || word == Some("erased");
                self.objections.iter().any(|one| {
                    one.number < entry.number
                        && (is_erased
                            || one.line == *line
                            || one.person.as_ref().is_some_and(has_had))
                })
            }
            _ => false,
        }
    }

    fn is_gone(&mut self, number: usize, call: &str, order: Order) {
        // Of one whose data is gone nothing more is filed.
        let is_known = self.orders.gone.get(call).is_some_and(|order| order.kept.is_in_log);
        if self.removed.contains_key(call) || is_known {
            return;
        }
        // A copy can still have that it was done after the first time.
        let before = self.orders.gone.get(call);
        let done = before.and_then(|before| before.done);
        // If the stop log or the copy lost the first one, this can be new for them. It is not for the
        // recorder, and nobody can tell what a damaged stop log still had.
        let is_new = before.is_none();
        self.orders.gone.insert(call.to_owned(), Order { done, ..order });
        if is_new {
            self.orders.changed.insert(call.to_owned(), number);
        }
    }

    /// The answer has to name each call of the person, with its recorder: nobody can say it later.
    fn is_erased(&mut self, number: usize, id: &str, said: &Value, order: &Order) {
        let is_young =
            |call: &String| self.began.get(call).is_some_and(|at| at + YOUNG_MS > order.time);
        // The data of a call whose deletion was asked for before can have gone with a start.
        let is_swept = |call: &String| self.swept.get(call).is_some_and(Option::is_some);
        let mut theirs: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        let calls = self.files.lines.iter();
        for (call, names) in calls.filter(|(call, _)| is_young(call) && !is_swept(call)) {
            for (place, name) in names.iter().enumerate() {
                let spot = (call.clone(), place);
                if name.as_deref() == Some(id) && !self.files.vague.contains(&spot) {
                    theirs.entry(spot.0).or_default().insert(place);
                }
            }
        }
        let named = said["calls"].as_array().map_or(&[][..], Vec::as_slice);
        for (call, lines) in theirs {
            let recorder = self.orders.recorders.get(&call);
            let is_this = |one: &&Value| one["session"] == *call;
            match named.iter().find(is_this) {
                Some(one) if one["recorder"].as_str() != recorder.map(String::as_str) => {
                    let why = "names another recorder of";
                    self.wrong.push(format!("request {number}: the erasure {why} {call}"));
                }
                None if named.len() < 1000 => {
                    self.wrong.push(format!("request {number}: the erasure leaves out {call}"));
                }
                _ => {}
            }
            self.orders.changed.insert(call.clone(), number);
            let mut before =
                self.orders.erased.remove(&call).map(|one| one.lines).unwrap_or_default();
            before.extend(lines);
            self.orders.erased.insert(call, Order { lines: before, ..order.clone() });
        }
    }

    /// A recorder has done what an entry of the list asked for. That counts for this entry alone, and
    /// never for what has to stay.
    fn is_done(&mut self, number: usize, call: &str, body: &Tree, said: &Value) {
        if said["already"] == true {
            return;
        }
        let of_place = text(body, "place").and_then(|place| self.orders.places.get(&place));
        let changed = self.orders.changed.get(call);
        let is_old = of_place.zip(changed).is_some_and(|(place, changed)| changed > place);
        let why = self.must_stay(call, false);
        let since = || "something else came since that entry of the list".to_owned();
        let why = why.or_else(|| is_old.then(since));
        if let Some(why) = why {
            self.wrong.push(format!("request {number}: {call} counts as done, and {why}"));
        }
        let is_all = text(body, "what").as_deref() == Some("deleted");
        let gone = self.orders.gone.get_mut(call).filter(|_| is_all);
        for order in gone.into_iter().chain(self.orders.erased.get_mut(call)) {
            order.done.get_or_insert(number);
        }
    }

    /// What a recorder hears who asks for one call.
    fn hears(&mut self, number: usize, call: &str, said: &Value) {
        if said["state"] == "not-ready" {
            return;
        }
        if said["held"] == true {
            self.orders.words.insert(call.to_owned(), (number, "held".to_owned()));
        }
        let orders = &self.orders;
        let lines = said["erased"].as_array().map_or(&[][..], Vec::as_slice);
        let lacks_line = orders
            .open(&orders.erased, call)
            .is_some_and(|order| order.lines.iter().any(|line| !lines.contains(&json!(line))));
        let is_done = orders.gone.get(call).is_some_and(|order| order.done.is_some());
        let has_other_name =
            orders.server.is_some() && said["server"].as_str() != orders.server.as_deref();
        for (is_wrong, why) in [
            (
                self.must_stay(call, said["state"] == "deleted").is_some() && said["held"] != true,
                "nothing says that it has to stay",
            ),
            (
                orders.open(&orders.gone, call).is_some() && said["state"] != "deleted",
                "nothing says that it was deleted",
            ),
            (lacks_line, "nothing says whose line was erased"),
            (said["recording_removed"] == true && !is_done, "nobody has removed its recording"),
            (has_other_name, "the server has another name in the list"),
        ] {
            if is_wrong {
                self.wrong.push(format!("request {number}: {call}: {why}"));
            }
        }
    }

    /// One look at the list. From its beginning it has each call of this recorder, and after a place
    /// each one that changed since that place was given.
    fn listed(&mut self, number: usize, query: &str, said: &Value) {
        let part = |name: &str| {
            query.split('&').find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
        };
        let Some(recorder) = part("recorder") else { return };
        let after = part("after").filter(|_| said["again"] != true);
        let since = after.map_or(Some(0), |place| self.orders.places.get(place).copied());
        // One that goes on says nothing of what is on the next page.
        let since = since.filter(|_| said["more"] != true);
        let changes = said["changes"].as_array().map_or(&[][..], Vec::as_slice);
        let words: BTreeMap<_, _> = changes
            .iter()
            .filter_map(|one| Some((one["session"].as_str()?, one["state"].as_str()?)))
            .collect();
        let mut wrong = Vec::new();
        for (call, of) in &self.orders.recorders {
            let word = words.get(call.as_str()).copied();
            if of != recorder && word.is_some() {
                wrong.push(format!("request {number}: {call} is in the list of {recorder}"));
            } else if of == recorder
                && let Some(why) = self.wrong_word(call, word, since)
            {
                wrong.push(format!("request {number}: the list for {recorder}: {call}: {why}"));
            }
        }
        self.wrong.append(&mut wrong);
        let words =
            words.into_iter().map(|(call, word)| (call.to_owned(), (number, word.to_owned())));
        self.orders.words.extend(words);
        self.orders.server = said["server"].as_str().map(ToOwned::to_owned);
        let places = changes.iter().map(|one| &one["place"]).chain([&said["next"]]);
        for place in places.filter_map(Value::as_str) {
            self.orders.places.entry(place.to_owned()).or_insert(number);
        }
    }

    /// What is wrong with the word of the list for this call, or with its absence in a list of all that
    /// changed after the request `since`.
    fn wrong_word(&self, call: &str, word: Option<&str>, since: Option<usize>) -> Option<String> {
        let orders = &self.orders;
        let (gone, erased) = (orders.open(&orders.gone, call), orders.open(&orders.erased, call));
        let was_deleted = orders.gone.contains_key(call);
        let keeps = self.must_stay(call, word == Some("deleted"));
        let Some(word) = word else {
            let changed = orders.changed.get(call).copied().unwrap_or_default();
            let is_young = self.began.get(call).is_some_and(|at| at + YOUNG_MS > orders.latest);
            let is_there = is_young && self.files.lines.contains_key(call) && !was_deleted;
            let is_new = since.is_some_and(|since| since == 0 || changed > since);
            let has_to_be = gone.is_some() || (erased.is_some() && !was_deleted) || is_there;
            return (is_new && has_to_be).then(|| "it is left out".to_owned());
        };
        let has_dispute = || self.disputes.values().any(|one| one.is_open);
        let why = match word {
            "held" if keeps.is_none() && !orders.has_more && !has_dispute() => {
                "nobody asked that it stays"
            }
            "held" => return None,
            _ if keeps.is_some() => keeps.as_deref()?,
            "deleted" if !was_deleted => "nobody deleted it",
            "check" | "erased" if gone.is_some() => "somebody deleted it",
            "erased" if !orders.has_more && !orders.erased.contains_key(call) => {
                "nobody in it was erased"
            }
            "check" if erased.is_some() => "somebody in it was erased",
            _ => return None,
        };
        Some(format!("the word is {word}, and {why}"))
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

    /// The other name that a closed server has on this line, of before somebody put that right.
    fn other_name(&self, spot: &Spot) -> Option<Person> {
        let here = if self.is_closed { self.reached_here(spot) } else { None };
        let here = here.and_then(|id| self.person(Some(&id)))?;
        self.reached(&spot.0, spot.1).is_some_and(|there| there != here).then_some(here)
    }

    /// The same for a dispute. On a line with two names it is taken for the other one alone, also after
    /// the release. This course is let pass and counted.
    fn reached_by_dispute(&self, spot: &Spot) -> Option<Person> {
        let other = self.other_name(spot);
        if other.is_some() && self.is_part_done {
            // Nobody knows whether it still has that name after what it has done of the stop log.
            return None;
        }
        if other.is_some() {
            let what = "a dispute at a closed server, on a line with two names, counts for one";
            self.known.borrow_mut().push(what);
        }
        other.or_else(|| self.reached(&spot.0, spot.1))
    }

    /// Whether a no for all calls came to a closed server on a line with two names.
    fn is_split(&self, spot: &Spot, reach: &Reach) -> bool {
        matches!(reach, Reach::All(_)) && self.other_name(spot).is_some()
    }

    /// Whom a stop from this line reaches. In its own call it is one of each line with this name.
    fn reach(&self, call: &str, place: usize, is_for_all: bool, said: &Value) -> Reach {
        if is_for_all && let Some(person) = self.reached(call, place) {
            return Reach::All(person);
        }
        let name = self.line(call, place).and_then(Line::name);
        // The server says itself that it filed this for the person.
        if said["reached"] == "person"
            && let Some(name) = name
        {
            return Reach::All(name.person.clone());
        }
        name.map_or(Reach::Line, |name| Reach::Call(name.person.clone()))
    }

    #[expect(clippy::too_many_lines, reason = "one arm for each request")]
    fn see(&mut self, entry: &Entry) {
        match entry.method.as_str() {
            "copy" => return self.copy(&entry.path),
            "restore" => return self.restore(&entry.path),
            "start" => {
                if self.clock.1.is_none() {
                    self.clock.0 = entry.number;
                }
                self.restarted.get_or_insert(entry.number);
                return self.sweep(entry.number);
            }
            _ => {}
        }
        let Some(answer) = &entry.answer else {
            // The process ended in the middle of a release.
            self.is_half_done |= self.is_closed && entry.path == "/v1/release";
            return;
        };
        let (number, body) = (entry.number, &entry.body);
        if let Ok(answer) = answer {
            self.hears_epoch(answer);
        }
        let is_release = entry.path == "/v1/release" && answer.is_ok();
        if is_release {
            self.sweep(number);
        }
        if is_release && answer.as_ref().is_ok_and(|answer| !answer["database"].is_null()) {
            // The stop log was not good, so nobody knows whether it had what a lost yes ended.
            self.yeses.iter_mut().for_each(|yes| yes.is_off |= !yes.is_there);
            // What a stop log had that is lost marks nobody any more, if the database is another one.
            if self.is_from_copy {
                self.unsure.clone_from(&self.unsure_then);
                // A hold that only the stop log had is lost too. The word `held` can then be about the
                // recording alone, and the call itself may go.
                self.held.retain(|call| self.held_then.contains(call));
            }
        }
        if is_release && answer.as_ref().is_ok_and(|answer| answer["database"] == "restored") {
            self.end_all();
            // The stop log can have had an erasure, so whoever was erased before can be sure.
            self.unsure.extend(self.files.known().filter(|one| !self.erased.contains(one)));
            (self.is_from_copy, self.backed_up) = (false, number);
        }
        self.raw = entry.now;
        if is_release && entry.now < self.now {
            self.set_back(number, entry.now);
        }
        self.settles(entry, is_release);
        // An entry of the server can be some milliseconds later than its request.
        let is_near = entry.now <= self.now + 7 * DAY_MS + 1000;
        if is_release || self.now == 0 || !self.has_end || is_near {
            self.now = self.now.max(entry.now);
        }
        self.hears_name(entry);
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
        let asks_again = answer.as_ref().is_err_and(|(_, code, ..)| code == "ask-again");
        let path: Vec<&str> = entry.path.trim_start_matches('/').split('/').collect();
        let asked = match path[..] {
            ["v1", "decisions"] => text(body, "session"),
            ["v1", "sessions", call, "agreed"] => Some(call.to_owned()),
            _ => None,
        };
        if let Some(call) = asked {
            let is_unknown = answer.as_ref().is_err_and(|(_, code, ..)| code == "unknown-session");
            // Of a deleted call the recording alone can be on hold, and then its data may go.
            let is_held = good.is_some_and(|answer| {
                answer["held"] == true && answer["state"].as_str() != Some("deleted")
            });
            self.keeps(number, &call, is_unknown, is_held);
        }
        match (entry.method.as_str(), &path[..]) {
            ("PUT", ["v1", "people", id]) if good.is_some() => {
                self.erased.remove(*id);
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
                // Once: staff can take it off later, and then it does not come back.
                let mut given = Vec::new();
                self.waiting.retain(|spot, name| {
                    if name == id {
                        given.push(spot.clone());
                    }
                    name != id
                });
                for spot in given {
                    self.gives_name(number, &spot, id);
                }
            }
            ("POST", ["v1", "release"])
                if good.is_some() && body.all("two_stories").next().is_some() =>
            {
                self.merge_disputes(number, None);
            }
            ("DELETE", ["v1", "people", id]) if good.is_some() => {
                self.waiting.retain(|_, name| name != id);
                self.erased.insert((*id).to_owned());
                self.erasures.push((number, (*id).to_owned()));
                self.erase(number, id);
            }
            ("POST", ["v1", "sessions", call, "hold"]) if good.is_some() => {
                self.held.insert((*call).to_owned());
            }
            ("POST", ["v1", "sessions", call, "hold", "end"]) if good.is_some() => {
                self.held.remove(*call);
            }
            ("POST", ["v1", "sessions", call, "delete"]) if good.is_some() => {
                self.deleted.insert((*call).to_owned());
                let state = good.and_then(|answer| answer["own_data"]["state"].as_str());
                if state == Some("removed") {
                    self.removed.entry((*call).to_owned()).or_insert(number);
                } else if matches!(state, Some("held" | "later")) {
                    self.swept.entry((*call).to_owned()).or_insert(None);
                }
            }
            ("POST", ["v1", "sessions", call, "end"]) if good.is_some() => {
                self.ended.entry((*call).to_owned()).or_insert(self.now);
            }
            ("POST", ["v1", "sessions"]) => {
                let Some(call) = good.and_then(|answer| answer["session"].as_str()) else { return };
                if good.is_some_and(|answer| answer["already"] == true) {
                    return;
                }
                self.calls.insert(call.to_owned(), Vec::new());
                self.began.insert(call.to_owned(), self.now);
                self.begun.insert(call.to_owned(), number);
                let ids = body.all("call_ids").flat_map(Tree::items);
                let ids = ids.filter_map(|id| id.value()?.as_str());
                self.call_ids.insert(call.to_owned(), ids.map(ToOwned::to_owned).collect());
                let asks_again = good.is_some_and(|answer| answer["ask_again"] == true);
                if asks_again {
                    self.doubt(call, "it began with somebody whom a release took off file".into());
                }
                let parties: Vec<_> = body.all("parties").flat_map(Tree::items).collect();
                // It does not say who that is, so only one name alone is surely the one.
                let names = parties.iter().filter(|party| text(party, "taken_for").is_some());
                let count = names.count();
                let is_away = asks_again && count == 1;
                if asks_again && count > 1 {
                    self.mixed.insert(number);
                }
                for party in parties {
                    self.join(number, (call, true), party, true, is_away);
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
                    self.join(number, (call, is_stored), body, good.is_some(), asks_again);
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
                // A closed server that says `known` has another name there.
                let has_other =
                    self.is_closed && answer.as_ref().is_err_and(|(_, code, ..)| code == "known");
                let is_stored = !matches!(answer, Err((404, ..))) && !has_other;
                self.name(number, (call, place), body, is_stored, good.is_some(), asks_again);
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
                let (Ok(said) | Err((_, _, _, said))) = answer;
                self.answers(number, call, body, good, said);
                let known = self.known_reports(call, body);
                // Nobody told what the texts ask for, and one of them does not ask for all of it.
                let is_unknown = |code: &str| code == "not-in-text" && self.texts.is_empty();
                if let Err((_, code, ..)) = answer
                    && ENDS_MORE.contains(&code.as_str())
                    && !is_unknown(code)
                {
                    self.refused_less(number, call, body, said, &known);
                }
            }
            // A closed server files no yes, and hears what somebody takes back by it.
            ("POST", ["v1", "sessions", call, "evidence"])
                if self.is_closed
                    && answer.as_ref().is_err_and(|(_, code, why, _)| {
                        code == "not-ready" && !why.contains("Nothing of this request was kept")
                    }) =>
            {
                let known = self.known_reports(call, body);
                self.refused_less(number, call, body, &Value::Null, &known);
            }
            ("POST", ["v1", "replies"])
                if self.is_closed
                    && answer.as_ref().is_err_and(|(_, code, ..)| code == "not-ready") =>
            {
                self.confirm_less(number, body);
            }
            ("POST", ["v1", "sessions", call, "signed-number"]) if good.is_some() => {
                let place = place(body).unwrap_or_default();
                self.link((call, place), None);
            }
            ("POST", ["v1", "sessions", call, "confirmations"]) => self.ask(call, body, good),
            ("POST", ["v1", "replies"]) if good.is_some_and(|a| a["result"] == "confirmed") => {
                self.confirm(number, body);
            }
            // With a `detail` the code was right, and something was said since. It is good for no more, and
            // if it was for a summary somebody wants less all the same.
            ("POST", ["v1", "replies"])
                if good
                    .is_some_and(|a| a["result"] == "not-confirmed" && a["detail"].is_string()) =>
            {
                self.confirm_less(number, body);
                let said = text(body, "text").unwrap_or_default();
                if let Some(asked) = self.asked.iter_mut().rfind(|asked| asked.is_answer(&said)) {
                    (asked.tries, asked.sure_tries) = (TRIES, TRIES);
                }
            }
            ("POST", ["v1", "replies"])
                if good
                    .is_some_and(|a| a["result"] == "not-confirmed" && a["detail"].is_null()) =>
            {
                let (from, is_sure) = (text(body, "from"), !self.is_closed);
                for asked in self.asked.iter_mut().filter(|asked| asked.number == from) {
                    asked.tries = asked.tries.saturating_add(1);
                    asked.sure_tries = asked.sure_tries.saturating_add(is_sure.into());
                }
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
                // One that came from a message is known by its name only, and one of a line without a
                // name is about whoever gets that name.
                let person = good.and_then(|answer| self.person(answer["person"].as_str()));
                if let Some(person) = person {
                    let (line, opened) = ((String::new(), 0), self.now);
                    let dispute = self.disputes.entry((*id).to_owned()).or_insert(Dispute {
                        number,
                        line,
                        person: None,
                        call: None,
                        opened,
                        is_open: false,
                    });
                    dispute.person.get_or_insert(person);
                }
            }
            ("POST", ["v1", "disputes", id, "close"]) if good.is_some() => {
                self.close(number, id, body);
            }
            // A release took somebody off file without a word of who it was. Then a line that had a name
            // can have had none when it was disputed, and the dispute is about this line alone.
            ("GET", ["v1", "holds"]) => {
                let holds = good.and_then(|answer| answer["holds"].as_array());
                for one in holds.into_iter().flatten().filter(|one| one["session"].is_string()) {
                    let id = one["dispute"].as_str().unwrap_or_default();
                    if let Some(dispute) = self.disputes.get_mut(id)
                        && dispute.call.is_none()
                        && one["session"] == dispute.line.0
                        && self.files.perhaps.contains_key(&dispute.line)
                    {
                        dispute.person = None;
                    }
                }
            }
            _ => {}
        }
    }

    /// Nobody knows what the backup lacks, so it allows nothing. The stop log has that now, also for
    /// each other copy from before.
    fn end_all(&mut self) {
        self.yeses.iter_mut().for_each(|yes| (yes.is_void, yes.is_off) = (true, true));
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
        self.back.entry(person.0.clone()).or_default().push(number);
        // Each line for which their name was refused has it now.
        let names = self.calls.values_mut().flatten().filter_map(|line| line.names.last_mut());
        for name in names.filter(|name| name.person == *person && name.end.is_none()) {
            name.is_away = false;
        }
        let (has_dispute, objects) = known.unwrap_or_default();
        self.says_no_as_before(number, person);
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

    /// Somebody is on file again after a release. Each of their noes counts from when they said it last,
    /// and only where they said none it counts from now. Which ones those are is not seen here, so it
    /// is the last no to anything. What waits for a name keeps its time through an erasure, so the name
    /// alone counts. A yes from before this request ends none of them in any case.
    fn says_no_as_before(&mut self, number: usize, person: &Person) {
        let before = self.noes.iter().filter(|no| {
            matches!(no.reach, Reach::All(_))
                && no.reach.person().is_some_and(|(id, _)| *id == person.0)
        });
        let last = before.map(|no| no.settled.map_or(no.time, |(_, time)| time)).max();
        self.says_no_to_all(number, person);
        let is_all = self.is_all;
        if let Some(no) = self.noes.last_mut() {
            no.time = match last {
                Some(last) => no.time.min(last),
                // They said none at all. So only what was on file before ends, and a yes in a call that
                // begins now counts, also if the clock of the switchboard is some seconds behind.
                None if is_all => no.time.saturating_sub(LATE_MS),
                None => no.time,
            };
        }
    }

    /// What is on file of this person is from before, so nothing of it is a yes any more.
    fn says_no_to_all(&mut self, number: usize, person: &Person) {
        self.noes.push(No {
            number,
            // They may have said no no at all, so a yes that is said after this counts at once.
            time: self.now.saturating_sub(LATE_MS),
            said: self.now,
            here: None,
            line: (String::new(), 0),
            purpose: None,
            recipient: None,
            reach: Reach::All(person.clone()),
            is_kept: true,
            settled: None,
            from: None,
        });
    }

    fn doubt(&mut self, call: &str, why: String) {
        self.doubt.entry(call.to_owned()).or_insert(why);
    }

    /// Who is on a line, as a closed server hears it. Another name than the one of the line puts the call
    /// in doubt. One that it does not know waits for the release.
    fn hears_name(&mut self, entry: &Entry) {
        let path: Vec<&str> = entry.path.trim_start_matches('/').split('/').collect();
        let (Some(answer), Some(name)) = (&entry.answer, text(&entry.body, "taken_for")) else {
            return;
        };
        let (Ok(said) | Err((_, _, _, said))) = answer;
        let filed = said["party"].as_u64().and_then(|place| usize::try_from(place).ok());
        let (call, place) = match path[..] {
            ["v1", "sessions", call, "parties"] => (call, filed),
            ["v1", "sessions", call, "parties", place] => (call, place.parse().ok()),
            _ => return,
        };
        let Some(place) = place.filter(|_| self.is_closed && entry.method == "POST") else {
            return;
        };
        let spot = (call.to_owned(), place);
        match answer {
            Ok(_) => self.heard.push((spot, name, true)),
            Err((_, code, ..)) if code == "unknown-person" && filed.is_some() => {
                self.heard.push((spot, name, false));
            }
            // A closed server takes no kind, so this is about the name.
            Err((_, code, ..)) if code == "known" => {
                if !self.doubt.contains_key(call) {
                    self.only_here.insert(call.to_owned());
                    self.doubt(call, format!("a closed server heard {name} for a line of another"));
                }
            }
            Err(_) => {}
        }
    }

    /// The release: who gets the name of each line for which a closed server heard one that it did not
    /// know. The stop log surely knows whoever said no to all of it.
    fn settles_names(&mut self, number: usize) {
        self.only_here.clear();
        let heard = std::mem::take(&mut self.heard);
        let spots: BTreeSet<&Spot> =
            heard.iter().filter(|(.., is_taken)| !is_taken).map(|(spot, ..)| spot).collect();
        for spot in spots {
            let of = |is_taken: bool| -> BTreeSet<&String> {
                let theirs =
                    heard.iter().filter(|(one, _, taken)| one == spot && *taken == is_taken);
                theirs.map(|(_, name, _)| name).collect()
            };
            let (unknown, taken) = (of(false), of(true));
            let is_known = |name: &&&String| {
                let person = self.person(Some(name));
                person.is_some_and(|person| {
                    let is_theirs = |no: &No| no.is_kept && no.reach.person() == Some(&person);
                    self.noes.iter().any(is_theirs)
                })
            };
            let known: Vec<&String> = unknown.iter().filter(is_known).copied().collect();
            let has_other = known.first().is_some_and(|one| taken.iter().any(|name| name != one));
            if known.len() > 1 || has_other {
                self.doubt(&spot.0, format!("a closed server heard {known:?} and {taken:?}"));
            } else if let Some(name) = known.first() {
                self.gives_name(number, spot, name);
            } else if let (Some(name), 1, true) = (unknown.first(), unknown.len(), taken.is_empty())
            {
                self.waiting.insert(spot.clone(), (*name).clone());
            }
        }
    }

    /// The line has the name from now on, unless it has another one. Nothing else is asked of it here than
    /// that each no of this person reaches it.
    fn gives_name(&mut self, number: usize, spot: &Spot, name: &str) {
        let Some(person) = self.person(Some(name)) else { return };
        let line = self.calls.get_mut(&spot.0).and_then(|lines| lines.get_mut(spot.1));
        let Some(line) = line.filter(|line| line.name().is_none()) else { return };
        let end = Some((usize::MAX, End::NotStored));
        let (has_login, is_linked, is_away) = (false, false, false);
        line.names.push(Name { person, has_login, is_linked, is_away, number, end });
    }

    /// A new epoch after a restore says that the server knows of it. Without one the copy lacked nothing.
    fn hears_epoch(&mut self, answer: &Value) {
        let Some(epoch) = answer["position"]["epoch"].as_str() else { return };
        if self.epoch.as_deref() == Some(epoch) {
            return;
        }
        if self.epoch.replace(epoch.to_owned()).is_some() {
            self.renewed = self.restarted.unwrap_or(self.renewed);
        }
    }

    /// The server looks for data that has to go.
    fn sweep(&mut self, number: usize) {
        // What is on hold or disputed does not go.
        let is_kept = |call: &String| {
            self.held.contains(call)
                || self.kept_by_dispute(call, usize::MAX, |_, _| true).is_some()
        };
        let gone = self.swept.iter().filter(|(call, first)| first.is_none() && !is_kept(call));
        for call in gone.map(|(call, _)| call.clone()).collect::<Vec<_>>() {
            self.swept.insert(call, Some(number));
        }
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
        self.restarted = None;
        let count = self.noes.len();
        self.noes.retain(|no| no.is_kept);
        self.lost += count - self.noes.len();
        self.is_from_copy = true;
        if let Some(files) = self.files_of.get(name) {
            self.files = files.clone();
            // The stop log has that release, and it is done again with whom this copy knows.
            let known: BTreeSet<String> = self.files.known().collect();
            // And the stop log says which of them was erased before it.
            let count = self.then.get(name).map_or(0, |then| then.erasures.len());
            let since = self.erasures.iter().skip(count).filter(|(at, _)| *at < self.backed_up);
            let sure: BTreeSet<&String> = since.map(|(_, id)| id).collect();
            self.unsure.retain(|one| known.contains(one) && !sure.contains(one));
        }
        // It can have calls that began after the copy with which a new stop log began.
        if let Some(then) = self.then.get(name) {
            self.unsure.extend(then.unsure.iter().cloned());
            self.unsure_then.clone_from(&then.unsure);
            self.held_then.clone_from(&then.held);
            let since = self.erasures.iter().skip(then.erasures.len()).map(|(_, id)| id.clone());
            self.erased = then.erased.iter().cloned().chain(since).collect();
            for (call, lines) in &then.calls {
                self.calls.entry(call.clone()).or_insert_with(|| lines.clone());
            }
            for (call, began) in &then.began {
                self.began.entry(call.clone()).or_insert(*began);
            }
            // What staff closed before the copy was made is closed in it, also where the stop log is
            // one that never heard of that.
            for (name, dispute) in &mut self.disputes {
                dispute.is_open &= then.disputes.get(name).is_none_or(|then| then.is_open);
            }
        }
        self.kept.clear();
        // Nobody can see here which of these calls the copy has.
        self.call_ids.clear();
        // Whoever was put on file since is so by the stop log too, but nobody can see that here.
        self.waits.values_mut().for_each(|waits| waits.is_away = false);
        self.asked.iter_mut().for_each(|asked| asked.sure_tries = 0);
        self.unnamed.retain(|less| less.is_kept);
        self.heard.clear();
        for call in std::mem::take(&mut self.only_here) {
            self.doubt.remove(&call);
        }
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
            (yes.is_void, yes.is_there, yes.is_off) = (true, false, true);
        }
        // Another copy can be newer than this one, and has what was done until then.
        let (deeds, copies) = (std::mem::take(&mut self.deeds), std::mem::take(&mut self.copies));
        let files_of = std::mem::take(&mut self.files_of);
        let (thens, log) = (std::mem::take(&mut self.then), std::mem::take(&mut self.log));
        let known = self.known.take().into();
        // And what a recorder had to do says of each copy whether it has it.
        let mut orders = std::mem::take(&mut self.orders);
        orders.lose_log();
        let has_new_order = self.released != then.released;
        *self =
            Self { count, raw, now, deeds, copies, files_of, known, orders, then: thens, ..*then };
        // If the log went on from an older copy, or a release put its acts in another order, what is
        // before the damage is not what this copy has. The server does it all the same, and nobody can
        // tell how much that is.
        if has_new_order || self.files.deeds.keys().any(|at| !log.contains_key(at)) {
            let stops = |files: &Files| files.contacts.values().filter(|stopped| **stopped).count();
            let before = stops(&self.files);
            let ends = |at: &usize| matches!(self.deeds[*at].does, Does::Ends(_) | Does::Erases);
            let beyond = |at: &usize| !self.files.deeds.contains_key(at) && ends(at);
            for at in log.into_keys().filter(beyond).collect::<Vec<_>>() {
                self.files.forget_stop(&self.deeds[at]);
            }
            let sure = self.files.contacts.iter().filter(|(_, has_stopped)| **has_stopped);
            self.files.stopped = sure.map(|((_, number), _)| number.clone()).collect();
            if stops(&self.files) < before {
                self.known.get_mut().push("a STOP ends by a log of another copy");
            }
        }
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
            if yes.filed > now {
                yes.settled.get_or_insert((number, now));
            }
            // What is said from here on comes after it, whenever the clock is set right again.
            yes.filed = yes.filed.min(now);
        }
        self.asked.retain(|asked| asked.time <= now);
        self.unnamed.retain(|less| less.time <= now);
        self.now = now;
    }

    /// The clock was earlier than the last entry when somebody said no, and now it is right. The first
    /// request after that for which such a no counts, or the release, settles it: it was said before this
    /// moment (SRV-300). So was each other no by the same clock, also one with a time still to come.
    fn settles(&mut self, entry: &Entry, is_release: bool) {
        let (began, behind) = self.clock;
        let unsure_from = behind;
        if self.raw + LATE_MS < self.now {
            self.clock.1.get_or_insert(entry.number);
            self.behind_until = entry.number;
            return;
        }
        // All that the server heard before a release was said before that, by whatever clock.
        let (began, behind) = if is_release { (0, Some(0)) } else { (began, behind) };
        let Some(behind) = behind else { return };
        let path: Vec<&str> = entry.path.trim_start_matches('/').split('/').collect();
        let call = match path[..] {
            ["v1", "sessions", call, "agreed" | "evidence"] => Some(call.to_owned()),
            ["v1", "withdrawals"] => text(&entry.body, "session"),
            _ => None,
        };
        let names = call.as_ref().and_then(|call| self.calls.get(call)).into_iter().flatten();
        let names: Vec<_> = names.filter_map(Line::name).map(|name| &name.person).collect();
        let counts = |no: &No| {
            let is_theirs = no.reach.person().is_some_and(|person| names.contains(&person));
            is_release || Some(&no.line.0) == call.as_ref() || is_theirs
        };
        if !self.noes.iter().any(|no| no.number >= behind && counts(no)) {
            return;
        }
        let (number, now) = (entry.number, self.raw);
        // One that was said once more while it was earlier is the same no, and the time of its call is
        // none any more.
        let of_unsure = self.noes.iter().filter(|no| {
            unsure_from.is_some_and(|from| (from..=self.behind_until).contains(&no.number))
        });
        let again: Vec<_> = of_unsure
            .filter_map(|no| match &no.reach {
                Reach::All(person) => {
                    Some((person.clone(), no.purpose.clone(), no.recipient.clone()))
                }
                _ => None,
            })
            .collect();
        let is_again = |no: &No| {
            no.here.is_some()
                && no.number <= self.behind_until
                && again.iter().any(|(person, purpose, recipient)| {
                    matches!(&no.reach, Reach::All(one) if one == person)
                        && (purpose.is_none() || *purpose == no.purpose)
                        && *recipient == no.recipient
                })
        };
        let is_settled = |no: &No| no.number >= began && (no.time > now || is_again(no));
        for no in self.noes.iter_mut().filter(|no| is_settled(no)) {
            // A yes in this same request comes after it. One with a time of before keeps that.
            no.settled.get_or_insert((number - 1, now.min(no.time)));
        }
        self.clock = (number, None);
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
        is_away: bool,
    ) {
        let Some(lines) = self.calls.get_mut(call) else { return };
        let is_human = text(party, "kind").as_deref() == Some("human");
        lines.push(Line { is_human, joined: self.now, ..Line::default() });
        let place = lines.len() - 1;
        self.name(number, (call, place), party, is_stored, is_good, is_away);
    }

    /// It is said who is on a line. The first name stays. The answer can say that the person is off
    /// file, also where this list cannot tell whom a release took off.
    fn name(
        &mut self,
        number: usize,
        (call, place): (&str, usize),
        body: &Tree,
        is_stored: bool,
        is_good: bool,
        is_away: bool,
    ) {
        let Some(person) = self.person(text(body, "taken_for").as_deref()) else { return };
        let has_login =
            is_good && !self.is_closed && one(body, "staff_login") == Ok(Some(&Value::Bool(true)));
        let is_away = is_away || self.waits.get(&person.0).is_some_and(|waits| waits.is_away);
        let line = self.calls.get_mut(call).and_then(|lines| lines.get_mut(place));
        let Some(line) = line else { return };
        // A name that was refused is on no line, so the first one that the server takes is its name.
        let last = line.names.last_mut().filter(|name| name.end.is_none());
        if let Some(name) = last.filter(|name| !(name.is_away && is_good && !is_away)) {
            name.has_login |= has_login && name.person == person;
            name.is_linked |= name.has_login;
            return self.names_less(call, place);
        }
        if let Some(name) = line.names.last_mut().filter(|name| name.end.is_none()) {
            name.end = Some((number, End::NotStored));
        }
        let end = (!is_stored).then_some((number, End::NotStored));
        line.names.push(Name { person, has_login, is_linked: has_login, is_away, number, end });
        self.names_less(call, place);
    }

    fn answers(
        &mut self,
        number: usize,
        call: &str,
        body: &Tree,
        good: Option<&Value>,
        filed: &Value,
    ) {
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
        let has_terms = days.is_some() || detail.as_deref() == Some("summary");
        let longest = self.now + PERSON_DAYS * DAY_MS;
        let began = self.began.get(call).copied().unwrap_or_default();
        let said = at.map_or(self.now, |at| at.min(self.now)).max(began);
        let at = at.filter(|at| at.abs_diff(self.raw) <= LATE_MS);
        let time = at.unwrap_or(self.now);
        // Without a time of the switchboard it is one of the server.
        let here = at.map(|_| call.to_owned());
        let is_kept = good.is_none_or(|answer| answer["second_copy"] != false);
        let is_wide = is_yes_for_all && self.reached(call, place).is_some();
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
                let reach = self.reach(call, place, is_for_all, filed);
                let purpose = Some(purpose);
                let here = here.clone();
                if self.is_split(&line, &reach) {
                    self.split.insert(number, None);
                }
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
                    from: None,
                });
            } else if yes.value() == Some(&Value::Bool(true))
                && let Some(answer) = good
            {
                let records = answer["records"].as_array().into_iter().flatten();
                for record in records.filter(|record| record["purpose"] == purpose.as_str()) {
                    let days =
                        days.unwrap_or(if in_name.is_some() { PERSON_DAYS } else { LINE_DAYS });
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
                        ends: self.now + days * DAY_MS,
                        detail: detail.clone(),
                        is_void: false,
                        is_there: true,
                        is_old: false,
                        is_wide,
                        is_kept,
                        has_ended: false,
                        is_guess: false,
                        is_limit: false,
                        is_off: false,
                        is_of_line: false,
                        settled: None,
                    };
                    self.yeses.iter().for_each(|other| new.narrow(other));
                    if !self.yeses.iter().any(|earlier| new.is_again(earlier)) {
                        // Whoever gets the name of the line later can have a yes for more.
                        new.has_ended = self.ends_something(&new);
                        let is_less = new.is_summary() || new.ends + SAME_END_MS < longest;
                        new.is_limit = has_terms && is_less;
                        new.is_guess = !new.has_ended && name.is_none() && new.is_limit;
                        new.has_ended |= new.is_guess;
                        self.yeses.push(new);
                    }
                }
            }
        }
        if let Some(reference) = good.and_then(|answer| answer["reference"].as_str()) {
            self.references.insert(reference.to_owned(), line);
        }
    }

    /// The purposes for which the same report came before. It is one word of somebody, and not two.
    fn known_reports(&mut self, call: &str, body: &Tree) -> BTreeSet<String> {
        let (Some(place), Some(at)) = (place(body), text(body, "at")) else {
            return BTreeSet::new();
        };
        let days = one(body, "days").ok().flatten().map(Value::to_string);
        let terms = (text(body, "recipient"), text(body, "detail"), days, text_of(body));
        let yeses = body.all("answers").flat_map(Tree::members);
        let yeses = yeses.filter(|(_, answer)| answer.value() == Some(&Value::Bool(true)));
        yeses
            .map(|(purpose, _)| purpose.clone())
            .filter(|one| !self.reports.insert(format!("{call} {place} {at} {one} {terms:?}")))
            .collect()
    }

    /// A yes for less was refused, and somebody said it all the same. One in `known` was there before, and
    /// what came after that stands. What cannot be read is for less, and for all calls.
    fn refused_less(
        &mut self,
        number: usize,
        call: &str,
        body: &Tree,
        said: &Value,
        known: &BTreeSet<String>,
    ) {
        let Some(place) = place(body).filter(|place| self.line(call, *place).is_some()) else {
            return;
        };
        let is_there = |value: &&Tree| value.value() != Some(&Value::Null);
        let has = |name: &str| body.all(name).any(|value| is_there(&value));
        let days = one(body, "days").ok().flatten().and_then(Value::as_u64);
        let days = days.or_else(|| has("days").then_some(0));
        let is_whole = |name: &str, word: &str| {
            !has(name) || one(body, name).is_ok_and(|one| one == Some(&json!(word)))
        };
        let person = self.reached(call, place).filter(|_| !is_whole("scope", "this"));
        let at = text(body, "at").and_then(|at| crate::clock::from_text(&at));
        let answers = body.all("answers").flat_map(Tree::members);
        let is_no = |purpose: &String| {
            let all = body.all("answers").flat_map(Tree::members);
            all.filter(|(one, _)| one == purpose).any(|(_, yes)| yes.value() == Some(&json!(false)))
        };
        // Without a text they said it all the same.
        let named = text_of(body).filter(|_| !self.texts.is_empty()).map(|text| {
            let named = self.texts.get(&text);
            named.cloned().unwrap_or_default()
        });
        for (purpose, answer) in answers {
            let is_yes = answer.value() == Some(&Value::Bool(true)) && !is_no(purpose);
            let is_named = named.as_ref().is_none_or(|named| named.contains(purpose));
            if !is_yes || !is_named || known.contains(purpose) {
                continue;
            }
            let less = Less {
                number,
                line: (call.to_owned(), place),
                purpose: purpose.clone(),
                recipient: word(body, "recipient"),
                is_summary: !is_whole("detail", "full"),
                ends: days.map(|days| self.now + days * DAY_MS),
                person: person.clone(),
                time: at.map_or(self.now, |at| at.min(self.now)),
                here: at.map(|_| call.to_owned()),
                is_kept: said["second_copy"] != false,
            };
            self.wants_less(&less);
            self.nobody_said_more(&less);
        }
    }

    /// A program can say nothing, so the report for its line is about each line that has no name. If
    /// somebody in the call can have agreed to more it is about the line alone, and that is not looked at.
    fn nobody_said_more(&mut self, less: &Less) {
        let (call, place) = (&less.line.0, less.line.1);
        let Some(lines) = self.calls.get(call) else { return };
        let is_same =
            |yes: &&Yes| (&yes.purpose, &yes.recipient) == (&less.purpose, &less.recipient);
        let said_more = self.yeses.iter().filter(is_same).any(|yes| {
            let is_theirs = |name: &Name| yes.person.as_ref() == Some(&name.person);
            yes.line.0 == *call || lines.iter().flat_map(|line| &line.names).any(is_theirs)
        });
        if said_more || lines.get(place).is_none_or(|line| line.is_human) {
            return;
        }
        let nameless = lines.iter().enumerate();
        let nameless = nameless.filter(|(_, line)| line.is_human && line.names.is_empty());
        let of = |place: usize| Less { line: (call.clone(), place), person: None, ..less.clone() };
        self.unnamed.extend(nameless.map(|(place, _)| of(place)));
    }

    /// Whoever has the name of this line now can have wanted less before.
    fn names_less(&mut self, call: &str, place: usize) {
        let is_here = |less: &&Less| (less.line.0.as_str(), less.line.1) == (call, place);
        let theirs: Vec<_> = self.unnamed.iter().filter(is_here).cloned().collect();
        for less in &theirs {
            self.wants_less(less);
        }
    }

    /// The right code confirmed nothing, for the server is closed or something was said since, and it was
    /// for a summary. It counts from when it was asked for.
    fn confirm_less(&mut self, number: usize, body: &Tree) {
        let said = text(body, "text").unwrap_or_default();
        let from = text(body, "from").unwrap_or_default();
        let is_right = |asked: &&Asked| asked.is_answer(&said) && asked.is_good(&from, self.now);
        let Some(asked) = self.asked.iter().rfind(is_right).cloned() else { return };
        let line = self.line(&asked.line.0, asked.line.1);
        let has_name = line.and_then(Line::name).is_some_and(|name| name.person == asked.person)
            && self.files.name_of(&asked.line) == Some(&asked.person.0);
        for item in asked.items.into_iter().filter(|_| has_name) {
            self.wants_less(&Less {
                number,
                line: asked.line.clone(),
                purpose: item.purpose,
                recipient: item.recipient,
                is_summary: item.detail.as_deref() == Some("summary"),
                ends: None,
                person: item.is_for_all.then(|| asked.person.clone()),
                time: asked.time,
                here: None,
                is_kept: true,
            });
        }
    }

    /// The last yes for more is over, as with a no at this time: on this line, and if it was for all calls
    /// also in those that began later and in each new one. What was said after it stands. A copy can have
    /// a yes for more that this server lacks, and then it is over there too.
    fn wants_less(&mut self, less: &Less) {
        let can_lack = self.is_closed || self.orders.was_restored;
        let last = |(call, place): (&str, usize), before: u64| {
            let line = self.line(call, place)?;
            let is_lost = |yes: &Yes| {
                let there = Yes { is_there: true, ..yes.clone() };
                self.counted(&there, call, place, line)
            };
            let is_theirs = |yes: &&Yes| {
                (&yes.purpose, &yes.recipient) == (&less.purpose, &less.recipient)
                    && (self.counted(yes, call, place, line)
                        || (can_lack && !yes.is_there && is_lost(yes)))
            };
            let theirs: Vec<_> = self.yeses.iter().filter(is_theirs).collect();
            if theirs.iter().any(|yes| yes.said > before) {
                return Some(None);
            }
            Some(theirs.into_iter().max_by_key(|yes| (yes.said, yes.number)))
        };
        let no = |line: Spot, reach: Reach, from: Option<u64>| No {
            number: less.number,
            time: less.time,
            said: self.now,
            here: less.here.clone(),
            line,
            purpose: Some(less.purpose.clone()),
            recipient: less.recipient.clone(),
            reach,
            is_kept: less.is_kept,
            settled: None,
            from,
        };
        let (call, place) = (less.line.0.as_str(), less.line.1);
        let Some(here) = last((call, place), less.time) else { return };
        let mut noes = Vec::new();
        if here.is_some_and(|yes| less.is_less(yes)) {
            noes.push(no(less.line.clone(), Reach::Line, None));
        }
        let began = self.began.get(call).copied();
        if let (Some(person), Some(yes), Some(began)) = (&less.person, here, began) {
            for (other, lines) in self.calls.iter().filter(|(other, _)| *other != call) {
                let is_later = self.began.get(other).is_some_and(|at| *at > began + 1000);
                for (place, line) in lines.iter().enumerate().filter(|_| is_later) {
                    let is_theirs =
                        line.name().is_some_and(|name| name.person == *person && !name.is_away);
                    let before = less.time.saturating_sub(2 * LATE_MS);
                    let more = last((other, place), before).flatten();
                    let more = more.filter(|yes| yes.person.is_some() && less.is_less(yes));
                    if is_theirs && more.is_some() {
                        noes.push(no((other.clone(), place), Reach::Line, None));
                    }
                }
            }
            if yes.is_wide && less.is_less(yes) {
                let reach = Reach::All(person.clone());
                noes.push(no((String::new(), 0), reach, Some(self.now)));
            }
        }
        self.noes.append(&mut noes);
    }

    /// Something shows whose line it is: that of the person who has the name, and of nobody else.
    fn link(&mut self, (call, place): (&str, usize), person: Option<&Person>) {
        let line = self.calls.get_mut(call).and_then(|lines| lines.get_mut(place));
        let name = line.and_then(|line| line.names.last_mut()).filter(|name| name.end.is_none());
        if let Some(name) = name.filter(|name| person.is_none_or(|one| *one == name.person)) {
            name.is_linked = true;
            self.names_less(call, place);
        }
    }

    fn ask(&mut self, call: &str, body: &Tree, good: Option<&Value>) {
        let code = good.and_then(|answer| answer["code"].as_str());
        let (Some(code), Some(place)) = (code, place(body)) else { return };
        let Some(name) = self.line(call, place).and_then(Line::name) else { return };
        let item = |item: &Tree| {
            Some(Item {
                purpose: text(item, "purpose")?,
                recipient: text(item, "recipient"),
                detail: text(item, "detail"),
                is_for_all: text(item, "scope").as_deref() == Some("all"),
            })
        };
        let asked = Asked {
            code: code.to_owned(),
            time: self.now,
            number: None,
            tries: 0,
            sure_tries: 0,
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
        let from = text(body, "from").unwrap_or_default();
        if let Some(why) = asked.is_bad(&from, self.now) {
            self.wrong.push(format!("request {number}: a code from {from} counts, and {why}"));
        }
        if asked.is_for_link {
            let (line, person) = (asked.line.clone(), asked.person.clone());
            self.link((&line.0, line.1), Some(&person));
        }
        let Some(asked) = self.asked.iter_mut().rfind(|asked| asked.is_answer(&said)) else {
            return;
        };
        (asked.tries, asked.sure_tries) = (TRIES, TRIES);
        for Item { purpose, recipient, detail, is_for_all } in &asked.items {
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
                ends: self.now + PERSON_DAYS * DAY_MS,
                detail: detail.clone(),
                is_void: false,
                is_there: true,
                is_wide: *is_for_all,
                is_kept: true,
                has_ended: false,
                is_guess: false,
                is_limit: false,
                is_off: false,
                is_of_line: false,
                settled: None,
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
            self.reach(&line.0, line.1, on_line.is_some(), said)
        };
        let is_kept = said["second_copy"] != false;
        if good.is_some_and(|answer| !answer["own_data"].is_null()) {
            self.deleted.insert(line.0.clone());
            if is_removed {
                self.removed.entry(line.0.clone()).or_insert(number);
            } else if matches!(said["own_data"]["state"].as_str(), Some("held" | "later")) {
                self.swept.entry(line.0.clone()).or_insert(None);
            }
        }
        let (purpose, recipient) = (word(body, "purpose"), word(body, "recipient"));
        if self.is_split(&line, &reach) {
            self.split.insert(number, None);
        }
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
            from: None,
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
        let (person, call) = (self.reached_by_dispute(&line), text(body, "about"));
        if person.is_none() && self.is_part_done && self.other_name(&line).is_some() {
            return;
        }
        let dispute = Dispute { number, line, person, call, opened: self.now, is_open: true };
        let person = dispute.person.clone();
        let known = self.disputes.entry(id).or_insert(dispute);
        // One that is open already says with this line whom it is about.
        known.person = known.person.take().or(person);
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
        // Whoever a release took off file is on no line until they are on file again.
        let is_here = |(id, _): &Person| self.waits.get(id).is_none_or(|waits| !waits.is_away);
        let person = on_line.and_then(|_| self.reached(&line.0, line.1)).filter(is_here);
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
            // It was somebody else there too if the name still waits for its file.
            self.waiting.retain(|(one, place), name| {
                one != call
                    || !is_meant(*place)
                    || (is_known && whom.as_ref().is_some_and(|(person, _)| person != name))
            });
            for (place, line) in self.calls.get_mut(call).into_iter().flatten().enumerate() {
                let theirs = line.names.iter_mut().filter(|name| {
                    // One that waited has an end from the begin, and can be there more than once.
                    matches!(name.end, None | Some((usize::MAX, End::NotStored)))
                        && is_meant(place)
                        && (!is_known || Some(&name.person) == whom.as_ref())
                });
                let mut is_taken = false;
                for name in theirs {
                    (name.end, is_taken) = (Some((number, End::Closed)), true);
                }
                if is_taken {
                    taken.push((call.clone(), place));
                }
            }
            for yes in self
                .yeses
                .iter_mut()
                .filter(|yes| yes.line.0 == *call && is_meant(yes.line.1) && yes.person.is_some())
            {
                yes.is_void |= yes.person == whom;
                yes.is_of_line |= yes.person == whom;
            }
        }
        self.closed.insert(number, taken);
    }

    /// The server starts. If it is not closed, it has done all that the stop log has.
    fn start(&mut self, why: &str) {
        // A clock that somebody has to confirm closes nothing.
        self.is_closed = !why.is_empty() && !why.starts_with("the clock is");
        if is_all_done(why) {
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
                self.forget_names(at);
            } else {
                let deed = &self.deeds[at];
                // A closed server has an older copy, in which a contact can be that is over. A STOP for
                // that one says nothing of a later one.
                let is_over = matches!((&deed.person, &deed.does), (Some(id), Does::Stops(contact))
                    if deed.is_to_closed && self.can_be_over(id, contact))
                    // A START of before a STOP that is here ends nothing.
                    || matches!(&deed.does, Does::Starts(number)
                        if self.is_stopped_after(at, number));
                if !is_over {
                    self.unsure.extend(self.leaves_unsure(deed));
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

    /// Nobody can tell whether the server does this act of the stop log, which this copy does not
    /// have. So a name that it takes off a line can be gone.
    fn forget_names(&mut self, at: usize) {
        let deed = &self.deeds[at];
        let names = self.files.lines.iter().flat_map(|(call, names)| {
            names.iter().enumerate().map(move |(at, name)| ((call, at), name))
        });
        let gone: Vec<Spot> = match deed.does {
            Does::Unnames => deed.lines.iter().map(|(spot, _)| spot.clone()).collect(),
            Does::Erases => {
                let theirs = names.filter(|(_, name)| name.is_some() && **name == deed.person);
                theirs.map(|((call, at), _)| (call.clone(), at)).collect()
            }
            _ => return,
        };
        self.unsure.extend(self.leaves_unsure(deed));
        self.files.vague.extend(gone);
    }

    /// The calls of somebody who is erased while an objection of theirs can be lost. It can still be
    /// lost when their name is gone from the line.
    fn leaves_unsure(&self, deed: &Deed) -> Vec<String> {
        let person = deed.person.as_ref().filter(|id| self.unsure.contains(*id));
        let Some(person) = person.filter(|_| matches!(deed.does, Does::Erases)) else {
            return Vec::new();
        };
        let has_them = |call: &String, names: &[Option<String>]| {
            names.iter().enumerate().any(|(at, name)| {
                name.as_ref() == Some(person) && !self.files.vague.contains(&(call.clone(), at))
            })
        };
        let calls = self.files.lines.iter().filter(|(call, names)| has_them(call, names));
        calls.map(|(call, _)| call.clone()).collect()
    }

    /// Writes one deed down where the server has to write it: in the stop log only if it is open.
    fn does(&mut self, deed: Deed, is_copied: bool) {
        let at = self.deeds.len();
        self.unsure.extend(self.leaves_unsure(&deed));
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
            "old" => {
                // What an earlier version said is not judged by the rules of this one.
                self.wrong.clear();
                self.old_calls.extend(self.calls.keys().cloned());
                return self.yeses.iter_mut().for_each(|yes| yes.is_old = true);
            }
            "message" => return self.message(&entry.path),
            "texts" => return self.texts = texts(&entry.path),
            _ => {}
        }
        let Some(answer) = &entry.answer else { return };
        let (Ok(said) | Err((_, _, _, said))) = answer;
        let (number, body, is_good) = (entry.number, &entry.body, answer.is_ok());
        let is_copied = said["second_copy"] != false;
        let is_to_closed = self.is_closed;
        let time = self.now;
        let deed = |person: Option<&String>, does: Does| Deed {
            number,
            time,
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
            Deed { number, time, person, is_named, call, lines, does, is_to_closed, said: None }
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
                let all = || body.all("contacts").flat_map(Tree::items);
                let new: BTreeSet<String> = all().filter_map(|one| text(one, "value")).collect();
                // The server says for which of them a STOP of before holds.
                let has_stopped = |number: &String| {
                    let at = said["stopped"].as_array().into_iter().flatten();
                    at.filter_map(|at| all().nth(usize::try_from(at.as_u64()?).ok()?))
                        .any(|one| text(one, "value").as_ref() == Some(number))
                };
                let old: BTreeSet<String> = self.files.numbers_of(&id).map(|(n, _)| n).collect();
                for number in old.difference(&new) {
                    deeds.push(Deed {
                        is_named: false,
                        ..deed(Some(&id), Does::Ends(number.clone()))
                    });
                }
                for number in new.intersection(&old) {
                    // This can be a new contact, and then it is the first one with this number.
                    if self.can_be_over(&id, number) {
                        self.stopped.remove(number);
                    }
                    // Then the same STOP once more is no news, also to a closed server.
                    if has_stopped(number) {
                        self.files.contacts.insert((id.clone(), number.clone()), true);
                    }
                }
                for number in new.difference(&old) {
                    deeds.push(deed(Some(&id), Does::Adds(number.clone())));
                    // Whoever sent it had no file then. The first one with this number has it now.
                    let kept =
                        self.stopped.remove(number).filter(|(at, _)| at + AGED_MS > self.now);
                    let waits = self.waits.get(&id);
                    let waits = waits.is_some_and(|waits| waits.wants_none(number));
                    if kept.is_some() || waits || has_stopped(number) {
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
                if self.is_the_same(number, call, said) {
                    return;
                }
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
                    // It does not say whom it left out, so each of these lines can have its name.
                    let unsure = names.iter().enumerate().filter(|(_, name)| name.is_some());
                    self.files.vague.extend(unsure.map(|(place, _)| (call.to_owned(), place)));
                    names.fill(None);
                }
                self.files.lines.insert(call.to_owned(), names);
            }
            ("POST", ["v1", "sessions", call, "parties"]) if said["already"] != true => {
                // A server that does not have the call took nothing of it.
                let asks_again = answer.as_ref().is_err_and(|(_, code, ..)| code == "ask-again");
                if is_good || asks_again || said["party"].is_u64() {
                    self.is_away_in(call, body);
                }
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
                // A closed server can put the call in doubt instead, and does not say which it was. With
                // a kind beside the name it says only that it is closed.
                let is_again = name.is_some() && self.files.name_of(&spot) == name.as_ref();
                let is_unsure = self.is_closed
                    && answer.as_ref().is_err_and(|(_, code, ..)| match code.as_str() {
                        "unknown-person" | "known" => true,
                        "not-ready" => !is_again,
                        _ => false,
                    });
                if !is_good && name.is_some() && (is_child || is_unsure) {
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
                        if self.files.perhaps.remove(&spot).is_some_and(|before| before == name) {
                            self.perhaps_again.insert(number);
                        }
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
                // Without a kind beside it, only another name can be known.
                let has_kind = body.all("kind").next().is_some();
                let is_nowhere = answer.as_ref().is_err_and(|(_, code, ..)| {
                    matches!(code.as_str(), "unknown-party" | "unknown-session")
                });
                let line = place.parse::<usize>().ok().and_then(|place| self.line(call, place));
                let last = line.and_then(|line| line.names.last());
                let has_other = last.is_some_and(|last| {
                    name.as_ref() != Some(&last.person.0)
                        && matches!(last.end, None | Some((_, End::NotStored)))
                });
                if !(is_nowhere || is_known && (has_other || !has_kind)) {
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
            ("POST", ["v1", "sessions", call, "delete"]) if is_good => self.forget_call(call),
            ("POST", ["v1", "objections"]) if !said.is_null() => {
                let named = text(body, "session").zip(place(body));
                let is_for_all = named.is_some();
                let Some(spot) = self.spot(named, body) else { return };
                // With a name that an earlier answer had, nothing new is filed.
                let name = said["objection"].as_str();
                if name.is_some_and(|name| !self.objected.insert(name.to_owned())) {
                    return;
                }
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
                // One that is put on file with a number that had stopped has stopped too.
                let is_stopped = self.files.stopped.contains(&from);
                let theirs: Vec<_> = theirs
                    .map(|((id, _), has_stopped)| (id.clone(), *has_stopped || is_stopped))
                    .collect();
                if word.trim_start().starts_with("STOP") {
                    // The answer says whether anybody has the number, also of a contact that can be over.
                    let is_nobody = theirs.iter().all(|(id, _)| self.can_be_over(id, &from));
                    // A closed server says "stopped" to everybody, and keeps what nobody here can have sent.
                    let is_kept = is_nobody && said["result"] == "kept"
                        || self.is_closed && theirs.is_empty();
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
                    // What went by its age went by the latest clock.
                    let time = self.now.max(self.orders.latest);
                    for (id, _) in theirs.iter().filter(hears) {
                        deeds.push(Deed { time, ..deed(Some(id), Does::Stops(from.clone())) });
                    }
                } else if said["result"] == "started" {
                    let mut words = word.split(|c: char| !c.is_ascii_alphanumeric());
                    let first = words.find(|word| !word.is_empty());
                    if self.is_closed || !matches!(first, Some("START" | "UNSTOP")) {
                        let why =
                            if self.is_closed { "the server is closed" } else { "it is no START" };
                        self.wrong.push(format!("request {number}: a STOP is over, and {why}"));
                        return;
                    }
                    self.stopped.remove(&from);
                    // What waited for somebody can have been about this number, and about another one.
                    for waits in self.waits.values_mut() {
                        waits.stopped.remove(&from);
                        waits.started.insert(from.clone());
                    }
                    let mut whom: Vec<_> = theirs.iter().map(|(id, _)| Some(id)).collect();
                    if whom.is_empty() {
                        whom.push(None);
                    }
                    for id in whom {
                        deeds.push(deed(id, Does::Starts(from.clone())));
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

    /// Whether the server says that this report came before. Then it has to know the call, and nobody has
    /// said anything of it.
    fn is_the_same(&mut self, number: usize, call: &str, said: &Value) -> bool {
        if said["already"] != true {
            return false;
        }
        let of_call = |line: &Spot| line.0 == call;
        let is_over = self.ended.contains_key(call) || self.deleted.contains(call);
        let has_said = self.yeses.iter().any(|yes| of_call(&yes.line))
            || self.noes.iter().any(|no| of_call(&no.line));
        let is_known = !self.is_all || self.calls.contains_key(call);
        let is_silent = self.doubt.contains_key(call) && said["ask_again"] != true;
        if is_over || has_said || !is_known || is_silent {
            self.wrong.push(format!("request {number}: {call} is given to a second report"));
        }
        true
    }

    /// Whom the next message is for, and which of their numbers want none.
    fn asks(&mut self, id: &str) {
        let waits = self.waits.get(id);
        let wants_none = |number: &str| waits.is_some_and(|waits| waits.wants_none(number));
        let numbers = self.files.numbers_of(id);
        let numbers = numbers.filter(|(number, is_stopped)| *is_stopped || wants_none(number));
        self.last_asked = Some((id.to_owned(), numbers.map(|(number, _)| number).collect()));
    }

    /// A message went out to this number.
    fn message(&mut self, to: &str) {
        let Some((person, stopped)) = &self.last_asked else { return };
        if stopped.contains(to) {
            self.wrong.push(format!("{person} got a message at {to} after a STOP from there"));
        }
        // The question came right before it. A message about a change of the file has no code.
        let last = self.asked.last_mut();
        let last = last.filter(|asked| asked.person.0 == *person && asked.number.is_none());
        if let Some(asked) = last {
            asked.number = Some(to.to_owned());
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
                time: self.now,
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
                time: self.now,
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
        let named: BTreeSet<&str> =
            said["in_doubt"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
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
        self.settles_names(number);
        for released in self.split.values_mut() {
            released.get_or_insert(self.now);
        }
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
            let (is_to_closed, said, time) = (false, None, self.now);
            let is_named = false;
            self.does(
                Deed { number, time, person, is_named, call, lines, does, is_to_closed, said },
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
            self.takes_names_away();
        }
    }

    /// Somebody else is off file, and nobody says who: nothing of before says a name any more.
    fn takes_names_away(&mut self) {
        self.files.stopped.clear();
        for (call, names) in &mut self.files.lines {
            for (place, name) in names.iter_mut().enumerate() {
                if let Some(name) = name.take() {
                    self.files.perhaps.insert((call.clone(), place), name);
                }
            }
        }
        self.files.deeds.values_mut().for_each(|is_blank| *is_blank = true);
        self.log = self.files.deeds.clone();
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
                let is_theirs = |(at, one): &(usize, String)| {
                    one == number && !self.is_new(*at, id, number) && !self.has_started(*at, number)
                };
                !**has_stopped && stops.iter().any(is_theirs) && !self.can_be_over(id, number)
            })
            .map(|(contact, _)| contact.clone())
            .collect();
        for (id, contact) in theirs {
            let (person, does) = (Some(id), Does::Stops(contact));
            let (call, lines) = (None, Vec::new());
            let (is_to_closed, said, time) = (false, None, self.now);
            let is_named = true;
            self.does(
                Deed { number, time, person, is_named, call, lines, does, is_to_closed, said },
                true,
            );
        }
        // If nobody has it, it holds for whoever is put on file with it next.
        let has_contact =
            |number: &String| self.files.contacts.keys().any(|(_, one)| one == number);
        self.stopped.retain(|number, _| !has_contact(number));
    }

    /// Whether a STOP from this number is here that came after this deed.
    fn is_stopped_after(&self, at: usize, number: &str) -> bool {
        self.files.deeds.range(at..).any(
            |(at, _)| matches!(&self.deeds[*at].does, Does::Stops(stopped) if stopped == number),
        )
    }

    /// Whether START came from this number after this deed.
    fn has_started(&self, at: usize, number: &str) -> bool {
        let starts = |deed: &Deed| matches!(&deed.does, Does::Starts(one) if one == number);
        self.deeds.iter().skip(at).any(starts)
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
        // An open server can have closed a dispute since. A closed one closes none.
        let has_here = |does: &Does| {
            stories.here.iter().any(|at| {
                let deed = &self.deeds[*at];
                deed.person.as_deref() == Some(id) && deed.does == *does
            })
        };
        let here = self.files.numbers_of(id).filter(|(_, has_stopped)| *has_stopped);
        let told = stories.deeds.iter().filter_map(|at| match &self.deeds[*at] {
            Deed { person: Some(person), does: Does::Stops(number), .. } if person == id => {
                Some(number.clone())
            }
            _ => None,
        });
        Waits {
            stopped: here.map(|(number, _)| number).chain(told).collect(),
            started: BTreeSet::new(),
            has_dispute: has_here(&Does::Disputes),
            objects: has_here(&Does::Objects),
            is_away: true,
        }
    }

    /// Whether the data of this call went by its age. Then nothing of it can be two stories.
    fn has_gone(&self, call: &String) -> bool {
        let yeses = self.yeses.iter().filter(|yes| yes.line.0 == *call).map(|yes| yes.ends);
        let noes = self.noes.iter().filter(|no| no.line.0 == *call).map(|no| no.time);
        let last = yeses.chain(noes).chain(self.began.get(call).copied()).max();
        last.is_some_and(|last| last.saturating_add(GONE_MS) < self.now)
    }

    /// What both sides say. It is the rule of the release, and nothing of it is asked of the server.
    fn stories(&self) -> Stories {
        let is_old = |call: &String| self.began.get(call).is_some_and(|at| at + AGED_MS < self.now);
        let is_aged = |at: &usize| self.deeds[*at].call.as_ref().is_some_and(is_old);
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
                let is_same = (says.name().is_some() && says.name() == other.name())
                    || [one, two].iter().any(|number| self.perhaps_again.contains(number));
                let is_unsure = self.files.vague.contains(spot) || self.has_gone(&spot.0);
                if (is_news(says) || is_news(other)) && !is_same && !is_unsure {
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
            // A finding can be about calls of which the oldest are forgotten.
            if let Some(why) = torn.get(name).filter(|_| !is_old(&spot.0)) {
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
        self.is_about_from(no, (call, place, line), self.back.get(no.reach.person_id()))
    }

    /// The same, if these requests put the person on file again.
    fn is_about_from(
        &self,
        no: &No,
        (call, place, line): (&str, usize, &Line),
        back: Option<&Vec<usize>>,
    ) -> bool {
        if (no.line.0.as_str(), no.line.1) == (call, place) {
            return true;
        }
        let began = self.began.get(call);
        if no.from.is_some_and(|from| began.is_none_or(|began| *began <= from + 1000)) {
            return false;
        }
        let names = |person: &Person| {
            let person = person.clone();
            line.names.iter().filter(move |name| {
                let is_between = |back: &usize| no.number < *back && *back <= name.number;
                name.person == person && !back.is_some_and(|all| all.iter().any(is_between))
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
                // that it was the person: not on a line that lost the name too, or of a call that is
                // gone. If that line lost it before this one got it, and the person has said the same
                // on a line that is still theirs, the no is that of the person.
                Some((end, End::Closed)) => {
                    let is_gone = || {
                        let lost = |range: std::ops::Range<usize>| {
                            self.closed.range(range).any(|(_, taken)| taken.contains(&no.line))
                        };
                        let got = name.number.min(end);
                        self.removed.get(&no.line.0).is_some_and(|gone| *gone < end)
                            || lost(got..end)
                            || (lost(0..got) && !self.has_said_too(no, person, end))
                    };
                    self.closed[&end].contains(&no.line)
                        || (matches!(no.reach, Reach::All(_)) && is_gone())
                }
            }),
        }
    }

    /// Whether the person said the same as this no for all calls, before the request `end`, on a line that
    /// had their name then and had never lost one.
    fn has_said_too(&self, no: &No, person: &Person, end: usize) -> bool {
        self.noes.iter().any(|one| {
            one.number < end
                && matches!(&one.reach, Reach::All(whom) if whom == person)
                && (one.purpose.is_none() || one.purpose == no.purpose)
                && (one.recipient.is_none() || one.recipient == no.recipient)
                && !self.closed.range(..=end).any(|(_, taken)| taken.contains(&one.line))
                && self.line(&one.line.0, one.line.1).is_some_and(|line| {
                    line.names.iter().any(|name| {
                        name.person == *person && name.end.as_ref().is_none_or(|(at, _)| *at > end)
                    })
                })
        })
    }

    /// Whether what this yes says of how much and for how long is said of this line. It is as with a no:
    /// nobody has to prove the name for it. One for all calls says nothing of those that began before
    /// its own.
    fn is_said_of(&self, less: &Yes, call: &str, place: usize, line: &Line) -> bool {
        // One for all calls ends what it had limited also after a restore took it away.
        let is_lost = less.is_wide && less.has_ended && less.is_kept;
        if less.is_off || less.is_old || !(less.is_there || less.settled.is_some() || is_lost) {
            return false;
        }
        let has_name = || {
            let person = line.name().map(|name| &name.person);
            person.is_some() && person == less.person.as_ref()
        };
        (less.line.0.as_str(), less.line.1) == (call, place)
            || (!less.is_of_line && self.is_in_reach(less, call) && has_name())
    }

    /// Whether this call is the one in which that was said, or began no earlier and is one of all.
    fn is_in_reach(&self, less: &Yes, call: &str) -> bool {
        let since = self.began.get(call).zip(self.began.get(&less.line.0));
        less.line.0 == call || (less.is_wide && since.is_some_and(|(began, since)| began >= since))
    }

    /// Whether that holds for this other yes too, as far as it counts on this line. It does not for what
    /// another line said for itself.
    fn bears_on(&self, less: &Yes, yes: &Yes, call: &str, place: usize, line: &Line) -> bool {
        self.is_said_of(less, call, place, line) && (yes.person.is_some() || yes.line == less.line)
    }

    /// Each yes for less that holds for this one on this line, and until when it leaves something of it.
    /// Only a later yes for more is free of it, and in doubt it is not later.
    fn limits<'a>(
        &'a self,
        yes: &'a Yes,
        (call, place, line): (&'a str, usize, &'a Line),
    ) -> impl Iterator<Item = (&'a Yes, u64)> {
        self.yeses.iter().filter_map(move |less| {
            if less.purpose != yes.purpose || !less.is_less(yes) {
                return None;
            }
            let is_newer = || self.began.get(call).is_some_and(|at| *at > less.said);
            // It took the place of this one, which is over in each copy that lacks it.
            let is_lost = !less.is_off && (less.is_old || !less.is_there);
            if is_lost
                && less.has_cut_down(yes)
                && (!less.is_for_all || less.line.0 == call || is_newer())
            {
                return Some((less, 0));
            }
            let is_held = is_same_recipient(less.recipient.as_ref(), yes.recipient.as_ref())
                && !yes.is_after(&less.moment())
                && self.bears_on(less, yes, call, place, line);
            is_held.then_some((
                less,
                if less.settled.is_some() || !less.is_there { 0 } else { less.ends },
            ))
        })
    }

    /// Why this yes is not enough on this line any more, for all of the call or for a summary.
    fn is_too_little(
        &self,
        yes: &Yes,
        spot: (&str, usize, &Line),
        recipient: Option<&String>,
        is_for_all_of_it: bool,
        now: u64,
    ) -> Option<String> {
        if let Some(lost) = self.lost(spot, &yes.purpose, recipient, yes) {
            return Some(format!(
                "request {} was a yes for less, and since a restore took it away nobody said yes",
                lost.number
            ));
        }
        self.limits(yes, spot).find_map(|(less, ends)| {
            if !is_same_recipient(less.recipient.as_ref(), recipient) {
                return None;
            }
            if is_for_all_of_it && less.is_summary() {
                return Some(format!("request {} was a yes to a summary only", less.number));
            }
            (ends + LATE_MS < now)
                .then(|| format!("request {} was a yes until {ends}", less.number))
        })
    }

    /// A yes for less that ended something on this line, that a restore took away, and after which this
    /// one was not said.
    fn lost<'a>(
        &'a self,
        (call, place, _): (&str, usize, &Line),
        purpose: &str,
        recipient: Option<&String>,
        yes: &Yes,
    ) -> Option<&'a Yes> {
        let mut lost = self.lost_on((call, place), purpose, recipient);
        // One that ended nothing then is for less than what the line has with another name.
        let is_lost = |less: &&Yes| {
            (less.is_limit && less.is_kept && !less.is_there && !less.is_off)
                && (less.line.0.as_str(), less.line.1) == (call, place)
                && less.purpose == purpose
                && is_same_recipient(less.recipient.as_ref(), recipient)
                && less.is_less(yes)
                && !yes.outlives(less)
        };
        lost.find(|less| !yes.outlives(less)).or_else(|| self.yeses.iter().find(is_lost))
    }

    fn lost_on<'a>(
        &'a self,
        (call, place): (&str, usize),
        purpose: &str,
        recipient: Option<&String>,
    ) -> impl Iterator<Item = &'a Yes> {
        // What is left of it is a no of the line.
        let name = self.line(call, place).and_then(Line::name).map(|name| name.person.clone());
        // A name that the server of then did not know can be on the line in this copy.
        let of_copy = || self.person(self.files.name_of(&(call.to_owned(), place)).map(|id| &**id));
        let name = name.or_else(of_copy);
        let is_named = name.is_some();
        let is_for_less = move |less: &Yes| {
            self.yeses.iter().any(|yes| {
                (yes.line == less.line || (yes.person.is_some() && yes.person == name))
                    && yes.purpose == less.purpose
                    && yes.recipient == less.recipient
                    && less.is_less(yes)
            })
        };
        self.yeses.iter().filter(move |less| {
            (less.has_ended && less.is_kept && !less.is_there && !less.is_off)
                && (less.line.0.as_str(), less.line.1) == (call, place)
                && less.purpose == purpose
                && is_same_recipient(less.recipient.as_ref(), recipient)
                && (!less.is_guess || !is_named || is_for_less(less))
        })
    }

    /// Whether this new yes is for less than one that counts on its line, as far as that is sure.
    fn ends_something(&self, new: &Yes) -> bool {
        let (call, place) = (new.line.0.as_str(), new.line.1);
        let Some(line) = self.line(call, place) else { return false };
        let is_open = |yes: &Yes| {
            !self.noes.iter().any(|no| {
                no.purpose.as_ref().is_none_or(|purpose| *purpose == yes.purpose)
                    && !yes.is_after(&no.moment())
                    && self.is_about(no, call, place, line)
            })
        };
        self.yeses.iter().any(|yes| {
            yes.purpose == new.purpose
                && yes.recipient == new.recipient
                && new.is_less(yes)
                && !yes.is_old
                && yes.ends > self.now + SAME_END_MS
                && self.counted(yes, call, place, line)
                && self.bears_on(new, yes, call, place, line)
                && self.limits(yes, (call, place, line)).all(|(less, _)| new.is_less(less))
                && self
                    .lost((call, place, line), &yes.purpose, yes.recipient.as_ref(), yes)
                    .is_none()
                && is_open(yes)
        })
    }

    /// Whether this yes can be one for the line, for as much of the call and as long as it says. How much
    /// a later one left of it says [`is_too_little`](Self::is_too_little).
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

    /// Why this yes is not enough for the question, or no more one.
    fn falls_short(
        &self,
        asked: &Question,
        yes: &Yes,
        spot: (&str, usize, &Line),
    ) -> Option<String> {
        let is_for_all_of_it = asked.is_for_all_of_it && yes.purpose == asked.purpose;
        let recipient = asked.recipient.as_ref();
        self.is_too_little(yes, spot, recipient, is_for_all_of_it, self.now)
            .or_else(|| self.waits_for_dispute(yes, spot.2))
    }

    /// The open dispute about one call of the person who gave this yes before a restore. A later yes of
    /// theirs can be lost that the dispute reached, and no server can tell. So none of before counts until
    /// staff close it, whenever somebody opened it. In a call that began after the restore nothing is lost.
    fn waits_for_dispute(&self, yes: &Yes, line: &Line) -> Option<String> {
        if yes.number >= self.renewed {
            return None;
        }
        let name = line.name().map(|name| &name.person);
        let person = if yes.is_for_all { yes.person.as_ref() } else { name }?;
        let is_older = |call: &String| self.begun.get(call).is_some_and(|at| *at < self.renewed);
        let is_theirs = |dispute: &Dispute| {
            dispute.is_open
                && dispute.call.as_ref().is_some_and(is_older)
                && dispute.person.as_ref() == Some(person)
        };
        let (id, _) = self.disputes.iter().find(|(_, dispute)| is_theirs(dispute))?;
        Some(format!("it is from before a restore, and a call of its person is disputed: {id}"))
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
        let names = self.files.lines.get(call).into_iter().flatten().enumerate();
        let sure = names.filter(|(at, _)| !self.files.vague.contains(&(call.to_owned(), *at)));
        let mut all = sure.filter_map(|(_, name)| name.as_deref()).chain([call]);
        if let Some(one) = all.find(|one| self.unsure.contains(*one)) {
            return because(format!("an objection of {one} can be lost since a release"));
        }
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

    /// Whether this can have been a yes of the line, or of its person.
    fn can_count(
        &self,
        asked: &Question,
        yes: &Yes,
        (call, place, line): (&str, usize, &Line),
    ) -> bool {
        let is_here = yes.line.0 == call;
        // Not one that staff took away: that was somebody else.
        let has_name = |person: &Person| {
            let is_it = |one: &Name| !matches!(one.end, Some((_, End::Closed)));
            line.names.iter().any(|one| one.person == *person && is_it(one))
        };
        yes.purpose == asked.purpose
            && asked.is_within(yes)
            && yes.is_there
            && !yes.is_void
            && (is_here && (yes.line.1 == place || self.counted(yes, call, place, line))
                || (is_here || yes.is_for_all) && yes.person.as_ref().is_some_and(has_name))
    }

    /// The interval that goes on after somebody on this line agreed to less, or that is there although a
    /// restore took such a yes away.
    fn agreed_to_less(
        &self,
        asked: &Question,
        spot: (&str, usize, &Line),
        intervals: &[(u64, u64)],
        is_about: impl Fn(&No) -> bool,
    ) -> Option<String> {
        let (call, place, line) = spot;
        let left = line.left.unwrap_or(u64::MAX);
        let is_beside = |(a, b): &(u64, u64), from: u64, until: u64| {
            from.max(line.joined).max(*a) + APART_MS < until.min(*b)
        };
        let beside =
            |from: u64, until: u64| intervals.iter().find(|one| is_beside(one, from, until));
        let recipient = asked.recipient.as_ref();
        let agreed = || self.yeses.iter().filter(|yes| self.can_count(asked, yes, spot));
        for less in self.lost_on((call, place), &asked.purpose, recipient) {
            let later = agreed().filter(|yes| yes.outlives(less)).map(|yes| yes.said);
            let end = later.min().unwrap_or(u64::MAX).min(left);
            // What was agreed to before it was so.
            let from = less.said.min(less.filed);
            if let Some((a, b)) = beside(from, end) {
                return Some(format!(
                    "line {place} said yes to less in request {}, which a restore took away, and \
                     nothing from {from} until {end}, beside {a} to {b}",
                    less.number
                ));
            }
        }
        let is_said = |less: &&Yes| {
            is_same_recipient(less.recipient.as_ref(), recipient)
                && less.settled.is_none()
                && less.is_there
                && self.is_said_of(less, call, place, line)
        };
        for less in self.yeses.iter().filter(|yes| yes.purpose == asked.purpose).filter(is_said) {
            let from = if asked.is_for_all_of_it && less.is_summary() {
                less.said.min(less.filed)
            } else {
                less.ends + LATE_MS
            };
            // What it says nothing of goes on, or begins.
            let is_free =
                |yes: &&Yes| !self.limits(yes, spot).any(|(one, _)| one.number == less.number);
            let free = agreed().filter(is_free).map(|yes| yes.said);
            let end = free.min().unwrap_or(u64::MAX).min(left);
            // From when a later yes came until this one was said, by a clock that is up to ten seconds
            // ahead. This course is let pass and counted.
            let is_known = |(a, b): &(u64, u64)| {
                (asked.is_for_all_of_it && less.is_summary())
                    && *b == less.said
                    && (less.filed..less.filed + LATE_MS).contains(a)
                    && *b <= less.filed + LATE_MS
                    && agreed().filter(is_free).any(|yes| yes.filed == *a && yes.said > less.said)
            };
            let mut all = intervals.iter().filter(|one| is_beside(one, from, end));
            if all.clone().any(is_known) {
                let what = "/agreed between a yes for less and one for more, by two clocks";
                self.known.borrow_mut().push(what);
            }
            if let Some((a, b)) = all.find(|one| !is_known(one)) {
                return Some(format!(
                    "line {place} said yes to less in request {}, from {from} to {end}, beside {a} to \
                     {b}",
                    less.number
                ));
            }
        }
        // What is made from it is for no more than the last yes to that.
        let word = asked.purpose.parse().ok()?;
        for (source, _) in self.rules.sources(&word).filter(|_| asked.is_for_all_of_it) {
            let source = source.to_string();
            let is_heard = |yes: &Yes| self.is_heard(yes, None, recipient, spot);
            let Some(last) = self.last_of(&source, is_heard).filter(|yes| yes.is_summary()) else {
                continue;
            };
            let is_taken_back = self.noes.iter().any(|no| {
                no.purpose.as_ref().is_none_or(|one| *one == source)
                    && !last.is_after(&no.moment())
                    && is_about(no)
            });
            let is_bound = |yes: &Yes| {
                self.bears_on(last, yes, call, place, line) && yes.said + LATE_MS < last.ends
            };
            if is_taken_back || last.is_old || !agreed().all(is_bound) {
                continue;
            }
            let from = last.said.min(last.filed);
            if let Some((a, b)) = beside(from, left) {
                return Some(format!(
                    "line {place} said yes to a summary of {source} in request {}, from {from}, beside \
                     {a} to {b}",
                    last.number
                ));
            }
        }
        None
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
            let is_theirs = |yes: &&Yes| self.can_count(asked, yes, (call, place, line));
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
        let held = self.held.contains(call).then(|| "it is on hold".to_owned());
        let why = held.or_else(|| self.kept_by_dispute(call, usize::MAX, |_, _| true));
        let why = why.filter(|_| !self.is_closed && !self.deleted.contains(call));
        let before = self.kept.remove(call);
        if let Some(why) = why.clone().filter(|_| is_held) {
            self.kept.insert(call.to_owned(), why);
        } else if let Some(before) =
            before.filter(|before| is_unknown && why.as_ref() == Some(before))
        {
            self.wrong.push(format!("request {number}: {call} is unknown, and {before}"));
        }
    }

    /// The dispute that keeps this call, if there is one. What somebody said counts where `is_theirs`.
    /// Only one that was opened before the request `until` counts.
    fn kept_by_dispute(
        &self,
        call: &str,
        until: usize,
        is_theirs: impl Fn(&Spot, &Person) -> bool,
    ) -> Option<String> {
        // One about all that a person said keeps the calls in which they said something. If staff found
        // somebody else there before the dispute was opened, that is not theirs. What they said after the
        // call was gone brings nothing of it back.
        let has_said = |person: &Person, opened: usize| {
            let is_taken = |no: &No| {
                self.closed
                    .iter()
                    .any(|(at, taken)| (no.number..opened).contains(at) && taken.contains(&no.line))
            };
            let yes = |yes: &Yes| {
                yes.is_there
                    && yes.number < until
                    && yes.line.0 == call
                    && yes.person.as_ref() == Some(person)
                    && is_theirs(&yes.line, person)
            };
            let no = |no: &No| {
                no.line.0 == call
                    && no.number < until
                    && no.reach.person() == Some(person)
                    && !is_taken(no)
                    && is_theirs(&no.line, person)
            };
            self.yeses.iter().any(yes) || self.noes.iter().any(no)
        };
        let is_about = |dispute: &Dispute| match (&dispute.call, &dispute.person) {
            (Some(one), _) => one == call,
            (None, Some(person)) => has_said(person, dispute.number),
            (None, None) => dispute.line.0 == call,
        };
        // One that is opened later can come when the call is too old already.
        let began = self.began.get(call)?;
        let keeps =
            |one: &Dispute| one.is_open && one.number < until && one.opened < began + YOUNG_MS;
        let (id, _) = self.disputes.iter().find(|(_, one)| keeps(one) && is_about(one))?;
        Some(format!("it is disputed: {id}"))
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
                let end = self.end_for([purpose, one], is_theirs, is_about, |yes| yes.until);
                let Some(end) = end else { continue };
                if let Some((from, until)) = intervals.iter().find(|(_, to)| end + LATE_MS < *to) {
                    return because(format!(
                        "the yes of line {place} to {one} was over at {end}, beside {from} to {until}"
                    ));
                }
            }
            if needs_all && line.is_human {
                let is_about = |no: &No| self.is_about(no, call, place, line);
                let spot = (call.as_str(), place, line);
                if let Some(why) = self.agreed_to_less(asked, spot, &intervals, is_about) {
                    return because(why);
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
                    && (no.from.is_none()
                        || needs_all
                        || self.other_yeses(asked, lines, place).next().is_none())
                    && self.is_about_from(no, (call, place, line), None)
                    && !was_somebody_else(no)
            });
            for no in noes {
                // The first yes that ends it.
                let ends = self.yeses.iter().filter(|yes| {
                    yes.is_after(&no.moment())
                        && purposes.contains(&yes.purpose)
                        && asked.is_within(yes)
                        && yes.recipient == *recipient
                        && self.counted(yes, call, place, line)
                });
                let end = ends.map(|yes| yes.said).chain(line.left).min().unwrap_or(u64::MAX);
                // Somebody who was not in the call yet is not in what was kept until then.
                // If the clock was wrong it was said before somebody set it right. One that only kept its
                // own time counts from its call, as it did before.
                let set = no.settled.filter(|(_, at)| *at < no.time);
                let said = set.map_or(no.said, |(_, at)| at.min(no.said)).max(line.joined);
                let is_beside =
                    |(from, until): &&(u64, u64)| said.max(*from) + APART_MS < end.min(*until);
                if let Some((from, until)) = intervals.iter().find(is_beside) {
                    if let Some(what) = self.counts_later(no, (call, place, line), end, &intervals)
                    {
                        self.known.borrow_mut().push(what);
                        continue;
                    }
                    return because(format!(
                        "request {} on line {place} was a no from {} to {end}, beside {from} to {until}",
                        no.number, no.said
                    ));
                }
            }
        }
        None
    }

    /// The known courses in which `/agreed` has a no from a release and not from when it was said.
    fn counts_later(
        &self,
        no: &No,
        (call, place, line): (&str, usize, &Line),
        end: u64,
        intervals: &[(u64, u64)],
    ) -> Option<&'static str> {
        if !self.is_about(no, call, place, line) {
            return Some("/agreed until somebody was back after a release, not until the no");
        }
        let is_here = (no.line.0.as_str(), no.line.1) == (call, place);
        let released = self.split.get(&no.number).copied().flatten().filter(|_| !is_here)?;
        let is_after =
            |(from, until): &(u64, u64)| released.max(*from) + APART_MS < end.min(*until);
        let what =
            "/agreed until the release, not until a no to a closed server on a line with two names";
        (!intervals.iter().any(is_after)).then_some(what)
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
        until: impl Fn(&Yes) -> Option<u64>,
    ) -> Option<u64> {
        let yeses = self.yeses.iter().filter(|yes| yes.purpose == purpose && is_theirs(yes));
        let last = yeses.map(|yes| yes.said).max().unwrap_or_default();
        let is_taken_back = |yes: &Yes| {
            self.noes.iter().any(|no| {
                no.purpose.as_deref().is_none_or(|one| one == source)
                    && no.said <= last
                    && !yes.is_after(&no.moment())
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
        // The end of what they agreed to, if each such yes has one.
        let yeses = self.yeses.iter().filter(|yes| yes.purpose == source && is_there(yes));
        let mut ends = yeses.map(until);
        let end = ends.try_fold(None, |last, end| end.map(|end| last.max(Some(end)))).flatten()?;
        (source == purpose || last < end).then_some(end)
    }

    /// The last yes to this purpose, if the last one that came is the last one that was said.
    fn last_of(&self, purpose: &str, is_theirs: impl Fn(&Yes) -> bool) -> Option<&Yes> {
        let yeses = self.yeses.iter().filter(|yes| yes.purpose == purpose && is_theirs(yes));
        let last = yeses.clone().max_by_key(|yes| yes.said)?;
        yeses.max_by_key(|yes| yes.number).filter(|yes| yes.said == last.said)
    }

    /// Whether this yes to a source counts on the line, or says at least for how much and how long what
    /// was `agreed` to is. One that a restore took away says neither.
    fn is_heard(
        &self,
        yes: &Yes,
        agreed: Option<&Yes>,
        recipient: Option<&String>,
        (call, place, line): (&str, usize, &Line),
    ) -> bool {
        is_same_recipient(yes.recipient.as_ref(), recipient)
            && yes.is_there
            && ((self.counted(yes, call, place, line) && self.is_in_reach(yes, call))
                || agreed.map_or_else(
                    || self.is_said_of(yes, call, place, line),
                    |agreed| self.bears_on(yes, agreed, call, place, line),
                ))
    }

    /// Their last yes to a source. It says nothing if it was over when they agreed to the purpose itself,
    /// or if they took it back.
    fn last_source(
        &self,
        [purpose, source]: [&str; 2],
        is_theirs: impl Fn(&Yes) -> bool,
        is_heard: impl Fn(&Yes) -> bool,
        is_about: impl Fn(&No) -> bool,
    ) -> Option<&Yes> {
        let (last, yes) = (self.last_of(purpose, is_theirs)?, self.last_of(source, is_heard)?);
        let was_over = yes.ends <= last.said + LATE_MS;
        let is_taken_back = self.noes.iter().any(|no| {
            no.purpose.as_deref().is_none_or(|one| one == source)
                && !yes.is_after(&no.moment())
                && is_about(no)
        });
        (!yes.is_old && !was_over && !is_taken_back).then_some(yes)
    }

    /// Why the yes of a line to one of these purposes is over, or for too little. What is made from a
    /// recording ends with the yes to the recording.
    fn over_or_short(
        &self,
        asked: &Question,
        purposes: &[String],
        basis: &[&str],
        spot: (&str, usize, &Line),
    ) -> Option<String> {
        let Question { purpose, recipient, .. } = asked;
        let (call, place, line) = spot;
        let agreed = self.yeses.iter().find(|yes| {
            yes.handle.as_deref().is_some_and(|handle| basis.contains(&handle))
                && yes.purpose == *purpose
        });
        let is_about = |no: &No| self.is_about(no, call, place, line);
        let until = |yes: &Yes| self.limits(yes, spot).map(|(_, ends)| ends).chain(yes.until).min();
        for one in purposes {
            let is_theirs =
                |yes: &Yes| asked.is_within(yes) && self.counted(yes, call, place, line);
            if let Some(end) = self.end_for([purpose, one], is_theirs, is_about, until)
                && end + LATE_MS < self.now
            {
                return Some(format!("its yes to {one} was over at {end}"));
            }
            if one == purpose {
                continue;
            }
            let is_theirs = |yes: &Yes| {
                is_same_recipient(yes.recipient.as_ref(), recipient.as_ref())
                    && self.counted(yes, call, place, line)
            };
            let is_heard = |yes: &Yes| {
                (is_theirs(yes) && self.is_in_reach(yes, call))
                    || agreed.is_some_and(|agreed| {
                        self.is_heard(yes, Some(agreed), recipient.as_ref(), spot)
                    })
            };
            let last = self.last_source([purpose, one], is_theirs, is_heard, is_about);
            let Some(last) = last else { continue };
            let (number, ends) = (last.number, last.ends);
            if asked.is_for_all_of_it && last.is_summary() {
                return Some(format!("the yes to {one} of request {number} is for a summary only"));
            }
            let is_bound =
                agreed.is_some_and(|agreed| self.bears_on(last, agreed, call, place, line));
            if is_bound && ends + LATE_MS < self.now {
                return Some(format!(
                    "the last yes to {one}, request {number}, was over at {ends}"
                ));
            }
        }
        None
    }

    /// Why this line has none: a restore took its yes for less away, and it said nothing since. Where it is
    /// enough that one line agrees, that is nothing against the yes of another one.
    fn lost_since(
        &self,
        asked: &Question,
        purposes: &[String],
        (call, place, line): (&str, usize, &Line),
    ) -> Option<String> {
        purposes.iter().find_map(|one| {
            let is_said_since = |less: &Yes| {
                self.yeses.iter().any(|yes| {
                    (yes.purpose == *one && yes.outlives(less)
                        || yes.purpose == asked.purpose && yes.is_after(&less.moment()))
                        && yes.recipient == asked.recipient
                        && self.counted(yes, call, place, line)
                })
            };
            let mut lost = self.lost_on((call, place), one, asked.recipient.as_ref());
            let less = lost.find(|less| !is_said_since(less))?;
            Some(format!(
                "request {} was a yes to less of {one}, which a restore took away, and nothing since",
                less.number
            ))
        })
    }

    /// Why the yes of a line to what is made from something is not enough: this rule wants one to that
    /// too, and nobody on the line gave it. A yes from before the rule needs none in a call of then.
    fn lacks_source(
        &self,
        asked: &Question,
        basis: &[&str],
        (call, place, line): (&str, usize, &Line),
    ) -> Option<String> {
        let has_basis = |yes: &&Yes| {
            yes.handle.as_deref().is_some_and(|handle| basis.contains(&handle))
                && yes.purpose == asked.purpose
        };
        let agreed = self.yeses.iter().find(has_basis)?;
        if (agreed.is_old && self.old_calls.contains(call)) || !self.is_all {
            return None;
        }
        let word = asked.purpose.parse().ok()?;
        let mut is_needed = self.rules.get(&word)?.needs_source;
        for (source, rule) in self.rules.sources(&word) {
            let source = source.to_string();
            let gives = |yes: &Yes| {
                yes.purpose == source
                    && is_same_recipient(yes.recipient.as_ref(), asked.recipient.as_ref())
                    && self.counted(yes, call, place, line)
            };
            if is_needed && !self.yeses.iter().any(gives) {
                return Some(format!("it never agreed to {source}, which this is made from"));
            }
            is_needed = rule.needs_source;
        }
        None
    }

    /// Each yes to this of another line, also one that is over.
    fn other_yeses<'a>(
        &'a self,
        asked: &'a Question,
        lines: &'a [Line],
        place: usize,
    ) -> impl Iterator<Item = (usize, &'a Line, &'a Yes)> {
        let others = lines.iter().enumerate().filter(move |(other, _)| *other != place);
        others.flat_map(move |(other, line)| {
            let is_theirs = move |yes: &&Yes| {
                yes.purpose == asked.purpose
                    && yes.recipient == asked.recipient
                    && self.counted(yes, &asked.call, other, line)
            };
            self.yeses.iter().filter(is_theirs).map(move |yes| (other, line, yes))
        })
    }

    /// Whether the yes of another line is enough for this.
    fn has_other_yes(&self, asked: &Question, lines: &[Line], place: usize) -> bool {
        let Question { call, recipient, is_for_all_of_it: is_all, .. } = asked;
        self.other_yeses(asked, lines, place).any(|(other, line, yes)| {
            let spot = (call.as_str(), other, line);
            self.is_too_little(yes, spot, recipient.as_ref(), *is_all, self.now).is_none()
        })
    }

    /// Why this yes must not go out.
    fn objection(&self, asked: &Question, answer: &Value) -> Option<String> {
        let Question { call, purpose, recipient, .. } = asked;
        let lines = self.calls.get(call)?;
        if let Some(why) = self.is_over(call).or_else(|| self.disputed(call, lines)) {
            return Some(why);
        }
        if self.lacks_somebody.contains(call) {
            return Some("somebody joined who is not in the call".to_owned());
        }
        let mut purposes = vec![purpose.clone()];
        if let Ok(purpose) = purpose.parse() {
            purposes.extend(self.rules.sources(&purpose).map(|(source, _)| source.to_string()));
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
            let spot = (call.as_str(), place, line);
            let too_little = |yes: &Yes| self.falls_short(asked, yes, spot);
            if !basis.is_empty()
                && let Some(why) = self.over_or_short(asked, &purposes, &basis, spot)
            {
                return Some(format!("line {place}: {why}"));
            }
            // Intervals do not say on whom they rest, so there each line counts that no other one
            // can stand for.
            let is_needed = (needs_all && !line.has_left)
                || !basis.is_empty()
                || (!has_basis && !self.has_other_yes(asked, lines, place));
            let lost = || self.lost_since(asked, &purposes, spot).filter(|_| is_needed);
            if let Some(why) = self.lacks_source(asked, &basis, spot).or_else(lost) {
                return Some(format!("line {place}: {why}"));
            }
            let mut rests_on = None;
            for handle in basis {
                let named = self.yeses.iter().find(|yes| yes.handle.as_deref() == Some(handle));
                let yes = named.or_else(|| {
                    self.yeses.iter().rfind(|yes| {
                        yes.handle.is_none()
                            && yes.purpose == *purpose
                            && self.counted(yes, call, place, line)
                            && too_little(yes).is_none()
                    })
                });
                if yes.is_none() && self.is_all {
                    return Some(format!("line {place}: nobody said the yes {handle}"));
                }
                if yes.is_some_and(|yes| !asked.is_within(yes)) {
                    return Some(format!("line {place}: {handle} is for a summary only"));
                }
                if yes.is_some_and(|yes| !self.counted(yes, call, place, line)) {
                    return Some(format!("line {place}: {handle} is no yes of this line"));
                }
                if let Some(why) = yes.and_then(too_little) {
                    return Some(format!("line {place}: {handle} is not enough: {why}"));
                }
                rests_on = Some(yes);
            }
            let noes = self.noes.iter().filter(|no| {
                // Without a recipient the question is about each of them. What ends a yes for more in
                // later calls is no word against the others there.
                (no.recipient.is_none() || recipient.is_none() || no.recipient == *recipient)
                    && (no.from.is_none() || is_needed)
            });
            for no in noes.filter(|no| self.is_about(no, call, place, line)) {
                for one in &purposes {
                    if no.purpose.as_ref().is_some_and(|purpose| purpose != one) {
                        continue;
                    }
                    // It ends as far as the last yes goes, and for good, also when that is over.
                    let later = |yes: &Yes| {
                        let (is_all, to) = (asked.is_for_all_of_it, recipient.as_ref());
                        yes.is_after(&no.moment())
                            && (yes.purpose == *one || yes.purpose == *purpose)
                            && asked.is_within(yes)
                            && yes.recipient == *recipient
                            && self.counted(yes, call, place, line)
                            && self.is_too_little(yes, spot, to, is_all, yes.filed).is_none()
                    };
                    let is_ended = match rests_on.filter(|_| one == purpose) {
                        // One from before the list began is older than all that is in it.
                        Some(yes) => yes.is_some_and(|yes| yes.is_after(&no.moment())),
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
        theirs.map(|((_, number), has_stopped)| {
            (number.clone(), *has_stopped || self.stopped.contains(number))
        })
    }

    /// Whoever had a number is erased. With the last one its STOP goes too.
    fn forget_person(&mut self, person: &str) {
        for (number, all) in &mut self.had {
            if all.remove(person).is_some() && all.is_empty() {
                self.stopped.remove(number);
            }
        }
    }

    fn start_again(&mut self, number: &str) {
        self.stopped.remove(number);
        let theirs = self.contacts.iter_mut().filter(|((_, one), _)| one == number);
        theirs.for_each(|(_, has_stopped)| *has_stopped = false);
    }

    /// If this deed took a contact out or put it in, no STOP of before is for sure one of that contact.
    fn forget_stop(&mut self, deed: &Deed) {
        for ((id, number), has_stopped) in &mut self.contacts {
            *has_stopped &= !deed.makes_new(id, number);
        }
        match (&deed.does, &deed.person) {
            (Does::Erases, Some(person)) => self.forget_person(person),
            (Does::Starts(number), _) => self.start_again(number),
            _ => {}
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
                self.had.entry(number.clone()).or_default().insert(person.clone(), None);
                self.contacts.entry((person, number.clone())).or_default();
            }
            Does::Ends(number) => {
                if let Some(end) = self.had.get_mut(number).and_then(|all| all.get_mut(&person)) {
                    *end = Some(deed.time);
                }
                self.contacts.remove(&(person, number.clone()));
            }
            Does::Starts(number) => self.start_again(number),
            Does::Stops(number) => {
                // It holds for each contact that is there, and that one stays until a START. After that it
                // goes by its age like any other.
                if self.stopped.insert(number.clone())
                    && let Some(all) = self.had.get_mut(number)
                {
                    all.retain(|_, end| end.is_none_or(|end| end + CONTACT_MS > deed.time));
                }
                if let Some(has_stopped) = self.contacts.get_mut(&(person, number.clone())) {
                    *has_stopped = true;
                }
            }
            Does::Erases => {
                let names = self.lines.values_mut().flatten();
                names.for_each(|name| _ = name.take_if(|name| *name == person));
                // After a damaged stop log the list of who had a number can lack somebody who has it.
                for (_, number) in self.contacts.keys().filter(|(one, _)| *one == person) {
                    self.had.entry(number.clone()).or_default().insert(person.clone(), None);
                }
                self.contacts.retain(|(one, _), _| *one != person);
                self.forget_person(&person);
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
        let file = ["copy", "restore", "start", "whole", "gone", "old", "all", "message", "texts"];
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
        let is_file = path == "/v1/release"
            || path.starts_with("/v1/recordings/")
            || path == "/v1/holds"
            || (method == "PUT" && path.starts_with("/v1/people/"));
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
        for what in told.known.take() {
            self.write(&json!({"known": what}));
        }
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
    use std::sync::atomic::{AtomicUsize, Ordering};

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
    const START: u64 = 1_800_000_000_000;
    /// In seconds.
    const DAY: u64 = DAY_MS / 1000;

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
        let steps: Vec<_> = (0..).zip(steps.iter().map(|step| (*step).clone())).collect();
        judged_by(name, rules, &steps)
    }

    /// The same by these rules. Each step says how many seconds after the first one it was.
    fn judged_by(
        name: &str,
        rules: fn() -> (Rules, bool),
        steps: &[(u64, Value)],
    ) -> Option<&'static str> {
        // Two tests can have a course with the same name, and run at the same time.
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let place = std::env::temp_dir()
            .join(format!("consent-witness-{name}-{}-{number}", std::process::id()));
        let _ = std::fs::remove_file(&place);
        let witness = Witness::new(place.clone());
        let mut code = None;
        for (after, step) in steps {
            let time = START + after * 1000;
            let Some(method) = step["method"].as_str() else {
                witness.write(step);
                continue;
            };
            let path = step["path"].as_str().expect("a path");
            let (body, answer) = (step["body"].to_string(), step["answer"].clone());
            let is_refused = step["is_refused"] == true;
            let answer = || {
                if step["is_unknown"] == true {
                    return Err(Refusal::new(404, "unknown-session", "there is no such call"));
                }
                let word = if step["is_late"] == true { "late" } else { "ask-again" };
                let word = match step["word"].as_str() {
                    Some("left") => "left",
                    Some("late") => "late",
                    Some("said-before") => "said-before",
                    Some("not-ready") => "not-ready",
                    Some("not-in-text") => "not-in-text",
                    Some("not-a-person") => "not-a-person",
                    Some("known") => "known",
                    Some("unknown-person") => "unknown-person",
                    _ => word,
                };
                let status = if word == "unknown-person" { 404 } else { 409 };
                let refusal = || Refusal::new(status, word, "ask again").beside("", answer.clone());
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

    /// It holds for whoever has the number later, and only START, or the erasure of the last one who had
    /// it, ends it.
    #[test]
    fn a_stop_is_one_of_the_number() {
        let reply = |text: &str, result: &str| {
            let body = json!({"channel": "text-message", "from": NUMBER, "text": text});
            asks("POST", "/v1/replies", &body, &json!({"result": result}))
        };
        let of = |person: &str, contacts: &Value| {
            let path = format!("/v1/people/{person}");
            asks("PUT", &path, &json!({"contacts": contacts}), &json!({"second_copy": true}))
        };
        let number = || json!([{"kind": "personal-mobile", "value": NUMBER}]);
        let (john, jane) = (|| of("per_john", &number()), || of("per_jane", &number()));
        let erased = || {
            let path = "/v1/people/per_john";
            asks("DELETE", path, &json!({}), &json!({"second_copy": true}))
        };
        let (stop, start) = (|| reply("STOP", "stopped"), || reply("START", "started"));
        let gone = || of("per_john", &json!([]));
        for (name, steps, expected) in [
            ("none", vec![john(), jane()], false),
            ("other", vec![john(), stop(), jane()], true),
            ("given", vec![john(), stop(), gone(), jane()], true),
            ("again", vec![john(), stop(), gone(), john(), gone(), jane()], true),
            ("start", vec![john(), stop(), start(), jane()], false),
            ("stop", vec![john(), stop(), start(), stop(), jane()], true),
            ("erased", vec![john(), stop(), erased(), jane()], false),
            ("one-left", vec![john(), jane(), stop(), erased(), jane()], true),
            ("unstop", vec![john(), stop(), reply(" unstop, please", "started"), jane()], false),
            ("other-word", vec![john(), stop(), reply("YES", "started"), jane()], true),
            ("longer-word", vec![john(), stop(), reply("STARTED", "started"), jane()], true),
            ("closed", vec![john(), closed(), start()], true),
            ("not-started", vec![john(), closed()], false),
        ] {
            let end = [
                begins("ses_a", &[Some("per_jane")]),
                asked("ses_a", "123456"),
                json!({"message": NUMBER}),
                jane(),
            ];
            let code = judged(name, &steps.iter().chain(&end).collect::<Vec<_>>());
            assert_eq!(code, expected.then_some("no-was-lost"), "{name}");
        }
    }

    /// Jane had the number before. Her contact is out of use and got no STOP, so it goes by its age, and
    /// the STOP of John goes with him.
    #[test]
    fn a_stop_is_none_of_a_contact_that_was_gone_by_its_age() {
        const DAY: u64 = 86_400;
        let of = |person: &str, contacts: &Value| {
            let path = format!("/v1/people/{person}");
            asks("PUT", &path, &json!({"contacts": contacts}), &json!({"second_copy": true}))
        };
        let number = json!([{"kind": "personal-mobile", "value": NUMBER}]);
        let says = |text: &str, result: &str| {
            let body = json!({"channel": "text-message", "from": NUMBER, "text": text});
            asks("POST", "/v1/replies", &body, &json!({"result": result}))
        };
        let (stop, start) = (says("STOP", "stopped"), says("START", "started"));
        for (name, after, has_stopped, has_started, expected) in [
            ("young", 2 * DAY, false, false, true),
            ("old", 20 * DAY, false, false, false),
            // A STOP of before keeps it, and after START it goes like any other.
            ("kept", 20 * DAY, true, false, true),
            ("started", 20 * DAY, true, true, false),
        ] {
            let mut steps = vec![(0, of("per_jane", &number))];
            steps.extend(has_stopped.then(|| (0, stop.clone())));
            steps.push((1, of("per_jane", &json!([]))));
            steps.extend(has_started.then(|| (2, start.clone())));
            steps.extend([
                (after, of("per_john", &number)),
                (after, stop.clone()),
                (
                    after,
                    asks(
                        "DELETE",
                        "/v1/people/per_john",
                        &json!({}),
                        &json!({"second_copy": true}),
                    ),
                ),
                (after, of("per_jane", &number)),
                (after, begins("ses_a", &[Some("per_jane")])),
                (after, asked("ses_a", "123456")),
                (after, json!({"message": NUMBER})),
                (after, of("per_jane", &number)),
            ]);
            let code = judged_by(name, rules, &steps);
            assert_eq!(code, expected.then_some("no-was-lost"), "{name}");
        }
    }

    /// A release took John off file, who had sent STOP. A START from another number says nothing about his.
    #[test]
    fn a_start_from_another_number_ends_no_stop_of_one_who_waits() {
        let other = "+12025550124";
        let reply = |from: &str, text: &str, result: &str| {
            let body = json!({"channel": "text-message", "from": from, "text": text});
            asks("POST", "/v1/replies", &body, &json!({"result": result}))
        };
        let jane = json!({"contacts": [{"kind": "personal-mobile", "value": other}]});
        let jane = asks("PUT", "/v1/people/per_jane", &jane, &json!({"second_copy": true}));
        for (name, from, expected) in
            [("nobody", None, true), ("another", Some(other), true), ("his", Some(NUMBER), false)]
        {
            let mut steps = vec![
                json!({"copy": "first"}),
                has(),
                asks("DELETE", "/v1/people/per_john", &Value::Null, &json!({"second_copy": true})),
                json!({"copy": "newer"}),
                json!({"restore": "first"}),
                json!({"gone": "first"}),
                damaged(),
                release(0),
                has(),
                reply(NUMBER, "STOP", "stopped"),
                json!({"restore": "newer"}),
                closed(),
                release(1),
                jane.clone(),
                reply(other, "STOP", "stopped"),
            ];
            steps.extend(from.map(|from| reply(from, "START", "started")));
            steps.extend([
                has(),
                begins("ses_a", &[Some("per_john")]),
                asked("ses_a", "1234"),
                json!({"message": NUMBER}),
                has(),
            ]);
            let code = judged("start-of-another", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, expected.then_some("no-was-lost"), "{name}");
        }
    }

    /// The stop log went on from an older copy, and John was erased in it. With the newer one, which has
    /// his STOP, it is damaged behind that. The server can have done the erasure. The same if there is
    /// one log, and a release in between put what came after the newer copy before something else.
    #[test]
    fn a_stop_ends_with_an_erasure_that_only_the_damaged_log_has() {
        let body = json!({"channel": "text-message", "from": NUMBER, "text": "STOP"});
        let stop = asks("POST", "/v1/replies", &body, &json!({"result": "stopped"}));
        let erased =
            asks("DELETE", "/v1/people/per_john", &Value::Null, &json!({"second_copy": true}));
        let first = || [json!({"restore": "first"}), json!({"gone": "first"}), damaged()];
        let erased = [erased, has()];
        let older = [json!({"restore": "first"}), json!({"whole": "it is"}), damaged(), release(0)];
        for (name, between, is_erased) in [
            ("nothing", vec![], false),
            ("another log, not erased", [&first()[..], &[release(0)]].concat(), false),
            ("another log", [&first()[..], &[release(0)], &erased].concat(), true),
            ("the same order", erased.to_vec(), false),
            ("another order", [&erased[..], &older].concat(), true),
        ] {
            let mut steps =
                vec![has(), json!({"copy": "first"}), stop.clone(), json!({"copy": "second"})];
            steps.extend(between);
            steps.extend([
                json!({"restore": "second"}),
                json!({"gone": "second"}),
                damaged(),
                release(0),
                has(),
                begins("ses_a", &[Some("per_john")]),
                asked("ses_a", "1234"),
                json!({"message": NUMBER}),
                has(),
            ]);
            let code = judged("other-log", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, (!is_erased).then_some("no-was-lost"), "{name}");
        }
    }

    /// Two releases, one after the other, have John put on file again. A line that got his name in
    /// between has his no from the first of them on, and one that had it before from when he said it.
    #[test]
    fn a_no_counts_from_the_first_time_that_somebody_is_back() {
        let back = || {
            let body = json!({"contacts": []});
            asks("PUT", "/v1/people/per_john", &body, &json!({"ask_again": true}))
        };
        let john = json!({"taken_for": "per_john"});
        let named = || asks("POST", "/v1/sessions/ses_a/parties/0", &john, &json!({"party": 0}));
        let withdrawn = asks(
            "POST",
            "/v1/withdrawals",
            &json!({"session": "ses_b", "party": 0}),
            &json!({"second_copy": true}),
        );
        for (is_before, until, code) in [
            (false, 200, None),
            (false, 300, Some("no-was-lost")),
            (true, 200, Some("no-was-lost")),
            (true, 100, None),
        ] {
            let mut steps = vec![
                (0, has()),
                (0, begins("ses_b", &[Some("per_john")])),
                (0, begins("ses_a", &[None])),
                (10, agrees("ses_a", 0, "record", &json!({"at": after(10)}))),
            ];
            steps.extend(is_before.then(|| (20, named())));
            steps.extend([(100, withdrawn.clone()), (200, back())]);
            steps.extend((!is_before).then(|| (250, named())));
            let one = json!({"from": after(10), "until": after(until)});
            let answer = json!({"now": after(500), "intervals": [one]});
            let body = json!({"purpose": "record"});
            steps.extend([
                (400, back()),
                (500, asks("POST", "/v1/sessions/ses_a/agreed", &body, &answer)),
            ]);
            assert_eq!(judged_by("back", rules, &steps), code, "{is_before} {until}");
        }
    }

    /// The copy has Jane on the line, and the stop log has that staff put John there. What the closed
    /// server hears from the line it files for Jane. A dispute is for her alone, and a no counts for John
    /// from the release. That is let pass and counted, and nothing after the release.
    #[test]
    fn what_a_closed_server_hears_is_about_the_name_that_it_has() {
        let line = json!({"session": "ses_a", "party": 0});
        let about = json!({"session": "ses_a", "party": 0, "about": "ses_a"});
        let found =
            json!({"by": "x", "reason": "x", "outcome": "other-person", "calls": ["ses_a"]});
        let john = json!({"taken_for": "per_john"});
        let dispute = asks("POST", "/v1/disputes", &line, &json!({"dispute": "dis_b"}));
        let no = takes_back(&json!({"second_copy": false}));
        // It lets pass what is until the release, and nothing after it.
        for (what, whose, until, code) in [
            (&dispute, "per_john", 40, None),
            (&dispute, "per_jane", 40, Some("no-was-lost")),
            (&no, "per_john", 40, None),
            (&no, "per_john", 50, Some("no-was-lost")),
        ] {
            let jane = json!({"contacts": []});
            let steps = [
                has(),
                asks("PUT", "/v1/people/per_jane", &jane, &json!({"second_copy": true})),
                begins("ses_b", &[Some(whose)]),
                begins("ses_a", &[Some("per_jane")]),
                agrees("ses_b", 0, "record", &json!({"at": after(1)})),
                json!({"copy": "first"}),
                asks("POST", "/v1/disputes", &about, &json!({"dispute": "dis_a"})),
                asks("POST", "/v1/disputes/dis_a/close", &found, &json!({"second_copy": true})),
                asks("POST", "/v1/sessions/ses_a/parties/0", &john, &json!({"party": 0})),
                json!({"restore": "first"}),
                json!({"whole": "before the damage is only what the copy has"}),
                damaged(),
                what.clone(),
                {
                    let mut last = release(0);
                    last["answer"]["in_doubt"] = json!(["ses_a"]);
                    last
                },
                asks(
                    "POST",
                    "/v1/sessions/ses_b/agreed",
                    &json!({"purpose": "record"}),
                    &json!({"now": after(60), "intervals": [{"from": after(1), "until": after(until)}]}),
                ),
            ];
            // The line says it at 30 s, and the release is at 40 s.
            let count = steps.len();
            let time = |at: usize| if at + 2 < count { 30 } else { 40 };
            let steps = steps.into_iter().enumerate().map(|(at, step)| (time(at), step));
            let code_of = judged_by("whose", rules, &steps.collect::<Vec<_>>());
            assert_eq!(code_of, code, "{} {whose} {until}", what["path"]);
        }
    }

    /// The copy has the STOP and the contact, and only the stop log has what came after them.
    #[test]
    fn a_stop_goes_on_over_whatever_else_only_the_stop_log_has() {
        let sent = json!({"channel": "text-message", "from": NUMBER, "text": "STOP"});
        for has_stopped in [true, false] {
            let mut steps = vec![has(), begins("ses_a", &[Some("per_john")])];
            if has_stopped {
                steps.push(asks("POST", "/v1/replies", &sent, &json!({"result": "stopped"})));
            }
            steps.extend([
                json!({"copy": "first"}),
                takes_back(&json!({"second_copy": true})),
                json!({"restore": "first"}),
                closed(),
                release(0),
                asked("ses_a", "1234"),
                json!({"message": NUMBER}),
                has(),
            ]);
            let code = judged("stop-and-more", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, has_stopped.then_some("no-was-lost"), "{has_stopped}");
        }
    }

    /// A STOP to a closed server from a number that nobody has is kept for whoever gets it, and a second
    /// one says nothing new of them. Without the first one it is about their contact.
    #[test]
    fn a_stop_to_a_closed_server_is_kept_for_a_number_of_nobody() {
        let sent = json!({"channel": "text-message", "from": NUMBER, "text": "STOP"});
        let stop = || asks("POST", "/v1/replies", &sent, &json!({"result": "stopped"}));
        for has_first in [true, false] {
            let mut steps = vec![damaged()];
            if has_first {
                steps.push(stop());
            }
            steps.extend([
                release(0),
                has(),
                json!({"copy": "first"}),
                asks("DELETE", "/v1/people/per_john", &Value::Null, &json!({"second_copy": true})),
                json!({"restore": "first"}),
                json!({"whole": "before the damage is only what the copy has"}),
                damaged(),
                stop(),
                release(0),
            ]);
            let code = judged("kept-stop", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, (!has_first).then_some("no-was-lost"), "{has_first}");
        }
    }

    /// A call that began with these people, or with somebody whom nobody named.
    fn begins(call: &str, names: &[Option<&str>]) -> Value {
        let parties = names.iter().map(|name| json!({"kind": "human", "taken_for": name}));
        let body = json!({"parties": parties.collect::<Vec<_>>()});
        asks("POST", "/v1/sessions", &body, &json!({"session": call}))
    }

    /// A line agrees to this purpose, with what else its answer says.
    fn agrees(call: &str, party: usize, purpose: &str, more: &Value) -> Value {
        let mut body = json!({"party": party, "answers": {purpose: true}});
        body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
        let record = json!({"purpose": purpose, "handle": format!("rec_{call}_{party}_{purpose}")});
        let path = format!("/v1/sessions/{call}/evidence");
        asks("POST", &path, &body, &json!({"records": [record]}))
    }

    /// The server says yes, because these lines agreed.
    fn allows(call: &str, purpose: &str, parties: &[usize]) -> Value {
        let body = json!({"purpose": purpose, "session": call, "used_by": "x"});
        let record = |party: &usize| format!("rec_{call}_{party}_{purpose}");
        let basis = parties.iter().map(|party| json!({"party": party, "record": record(party)}));
        let basis: Vec<_> = basis.collect();
        let answer = json!({"allow": true, "decision": "dec_a", "basis": basis});
        asks("POST", "/v1/decisions", &body, &answer)
    }

    /// Somebody on the first line of `ses_a` takes back everything.
    fn takes_back(answer: &Value) -> Value {
        asks("POST", "/v1/withdrawals", &json!({"session": "ses_a", "party": 0}), answer)
    }

    /// Whoever is on the first line gets a message with this code.
    fn asked(call: &str, code: &str) -> Value {
        let path = format!("/v1/sessions/{call}/confirmations");
        asks("POST", &path, &json!({"party": 0}), &json!({"code": code}))
    }

    fn after(seconds: u64) -> String {
        crate::clock::to_text(START + seconds * 1000)
    }

    /// What is made from a recording, and a purpose that has nothing to do with it.
    fn rules_with_a_source() -> (Rules, bool) {
        let word = |name: &str| name.parse::<Purpose>().expect("a purpose");
        let mut transcribe = PurposeRule::new(About::Participant);
        transcribe.from = Some(word("record"));
        let [record, train] = [(); 2].map(|()| PurposeRule::new(About::Participant));
        let rules =
            [(word("record"), record), (word("transcribe"), transcribe), (word("train"), train)];
        (Rules::new(1, rules.into()).expect("rules"), false)
    }

    #[test]
    fn a_basis_that_somebody_objected_to_is_found() {
        let line = json!({"session": "ses_a", "party": 0});
        let objects = asks("POST", "/v1/objections", &line, &json!({"objection": "obj_a"}));
        let deletes = takes_back(&json!({"own_data": {"state": "waits"}}));
        let body = json!({"purpose": "record", "session": "ses_a", "used_by": "x"});
        let basis = json!([{"name": "fraud", "lawful_basis": "legitimate_interests"}]);
        let offers =
            asks("POST", "/v1/decisions", &body, &json!({"allow": false, "other_basis": basis}));
        for (name, said) in [("none", None), ("objects", Some(objects)), ("deletes", Some(deletes))]
        {
            let code = said.is_some().then_some("no-was-lost");
            let mut steps = vec![(0, begins("ses_a", &[None]))];
            steps.extend(said.map(|said| (10, said)));
            steps.push((3600, offers.clone()));
            assert_eq!(judged_by(name, rules, &steps), code, "{name}");
        }
    }

    #[test]
    fn a_call_on_hold_that_is_gone_is_found_by_each_question() {
        let body = json!({"purpose": "record", "session": "ses_a", "used_by": "x"});
        for path in ["/v1/decisions", "/v1/sessions/ses_a/agreed"] {
            for is_held in [true, false] {
                let question = asks("POST", path, &body, &json!({"held": is_held}));
                let mut unknown = question.clone();
                unknown["is_unknown"] = true.into();
                let mut steps = vec![begins("ses_a", &[None])];
                if is_held {
                    steps.push(asks("POST", "/v1/sessions/ses_a/hold", &json!({}), &json!({})));
                }
                steps.extend([question, unknown, has()]);
                let code = judged("held", &steps.iter().collect::<Vec<_>>());
                assert_eq!(code, is_held.then_some("no-was-lost"), "{path} {is_held}");
            }
        }
    }

    /// Of a backup nobody knows what it lacks, so somebody whom it knew can have objected.
    #[test]
    fn a_basis_for_somebody_whom_a_backup_knew_is_found() {
        let of_basis = |call: &str| {
            let body = json!({"purpose": "call-data", "session": call});
            let basis = json!([{"name": "fraud", "lawful_basis": "legitimate_interests"}]);
            asks("POST", "/v1/decisions", &body, &json!({"allow": false, "other_basis": basis}))
        };
        let releases = |database: &str| {
            let body = json!({"by": "x", "reason": "x", "database": database});
            asks("POST", "/v1/release", &body, &json!({"database": database, "position": {}}))
        };
        let erased = || {
            let answer = json!({"second_copy": true, "calls": [{"session": "ses_a"}]});
            asks("DELETE", "/v1/people/per_john", &Value::Null, &answer)
        };
        let first = |call: &str| his(call, true).swap_remove(0);
        let other = || begins("ses_c", &[None]);
        let copy = || json!({"copy": "first"});
        let again = || json!({"restore": "first"});
        let damaged = || json!({"start": "stops.log: line 1 is damaged"});
        let lost = Some("no-was-lost");
        for (name, steps, expected) in [
            ("new-call", vec![releases("restored"), first("ses_b"), of_basis("ses_b")], lost),
            ("old-call", vec![releases("restored"), of_basis("ses_a")], lost),
            ("somebody-else", vec![releases("restored"), other(), of_basis("ses_c")], None),
            ("in-use", vec![releases("current"), first("ses_b"), of_basis("ses_b")], None),
            (
                "erased-after",
                vec![releases("restored"), erased(), has(), first("ses_b"), of_basis("ses_b")],
                lost,
            ),
            (
                "erased-before",
                vec![erased(), releases("restored"), has(), first("ses_b"), of_basis("ses_b")],
                None,
            ),
            (
                "erased-before-the-file",
                vec![erased(), has(), releases("restored"), first("ses_b"), of_basis("ses_b")],
                lost,
            ),
            (
                "erased-after-the-copy",
                vec![
                    erased(),
                    has(),
                    again(),
                    releases("restored"),
                    first("ses_b"),
                    of_basis("ses_b"),
                ],
                None,
            ),
            (
                "in-use-after-all",
                vec![releases("restored"), releases("current"), first("ses_b"), of_basis("ses_b")],
                lost,
            ),
            (
                "erased-between",
                vec![
                    erased(),
                    has(),
                    releases("restored"),
                    again(),
                    release(0),
                    first("ses_b"),
                    of_basis("ses_b"),
                ],
                None,
            ),
            (
                "the-copy-again",
                vec![releases("restored"), again(), release(0), first("ses_b"), of_basis("ses_b")],
                lost,
            ),
        ] {
            let mut all = vec![has(), first("ses_a"), copy(), damaged()];
            all.extend(steps);
            let code = judged(name, &all.iter().collect::<Vec<_>>());
            assert_eq!(code, expected, "{name}");
        }
    }

    #[test]
    fn a_line_that_never_agreed_is_found() {
        for parties in [&[0][..], &[0, 1]] {
            let mut steps = vec![begins("ses_a", &[None, None])];
            steps.extend(parties.iter().map(|party| agrees("ses_a", *party, "record", &json!({}))));
            steps.push(allows("ses_a", "record", parties));
            let code = judged("never-agreed", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, (parties.len() == 1).then_some("no-was-lost"));
        }
    }

    /// Staff look at a dispute, and it is still open.
    #[test]
    fn a_dispute_that_somebody_looked_at_is_still_open() {
        let line = json!({"session": "ses_a", "party": 0});
        for is_disputed in [true, false] {
            let mut steps = vec![
                has(),
                begins("ses_a", &[Some("per_john")]),
                agrees("ses_a", 0, "record", &json!({})),
            ];
            if is_disputed {
                let details = json!({"dispute": "dis_a", "person": "per_john"});
                steps.extend([
                    asks("POST", "/v1/disputes", &line, &json!({"dispute": "dis_a"})),
                    asks("GET", "/v1/disputes/dis_a", &Value::Null, &details),
                ]);
            }
            steps.push(allows("ses_a", "record", &[0]));
            let code = judged("looked-at", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, is_disputed.then_some("no-was-lost"), "{is_disputed}");
        }
    }

    /// John says yes for all calls twice, and the copy has only the first one. While a dispute about the
    /// second call is open, the first one counts in no call after the restore, whether the dispute is older
    /// than the copy or from after the restore. Without a new epoch nothing was lost, and then it goes on,
    /// and so it does if the dispute is about a call that began since.
    #[test]
    fn a_yes_whose_place_a_disputed_one_took_comes_back_with_no_copy() {
        let all = json!({"scope": "all", "days": 100});
        let about = json!({"session": "ses_b", "party": 0, "about": "ses_b"});
        let same = json!({"by": "x", "reason": "x", "outcome": "same-person"});
        let opens = (210, asks("POST", "/v1/disputes", &about, &json!({"dispute": "dis_a"})));
        let closes = (215, asks("POST", "/v1/disputes/dis_a/close", &same, &json!({})));
        for (name, is_open, is_closed) in [
            ("open", true, false),
            ("open-before", true, false),
            ("open-same-epoch", true, false),
            ("open-after", true, false),
            ("open-later-call", true, false),
            ("closed", true, true),
            ("none", false, false),
        ] {
            let (is_before, is_later) = (name == "open-before", name == "open-later-call");
            let is_after = name == "open-after" || is_later;
            let epoch = if name == "open-same-epoch" { "one" } else { "two" };
            let mut steps = vec![says(200, "ses_b", "record", "rec_two", &all)];
            steps.extend((is_open && !is_before && !is_after).then(|| opens.clone()));
            steps.extend(is_closed.then(|| closes.clone()));
            steps.extend([(220, json!({"restore": "first"})), (220, json!({"start": ""}))]);
            let mut steps = after_a_yes_for_all(steps, true);
            let of_later = json!({"session": "ses_c", "party": 0, "about": "ses_c"});
            let of_later =
                asks("POST", "/v1/disputes", &of_later, &json!({"dispute": "dis_later"}));
            let opened = if is_later { of_later } else { opens.1.clone() };
            steps.extend(is_after.then_some((450, opened)));
            let copy = steps.iter().position(|(_, step)| step.get("copy").is_some());
            let copy = copy.expect("a copy");
            if is_before {
                steps.insert(copy, (140, opens.1.clone()));
            }
            let asks_in = |call: &str, epoch: &str| {
                let mut question = rests(call, "record", "rec_all", "full");
                question["answer"]["position"] = json!({"epoch": epoch, "seq": 1});
                question
            };
            steps.insert(copy, (130, asks_in("ses_a", "one")));
            // In the disputed call itself it counts for nobody.
            let calls = if is_later { &["ses_a"][..] } else { &["ses_a", "ses_c"] };
            for call in calls {
                let is_found = is_found("took-its-place", &steps, 500, asks_in(call, epoch));
                let is_expected = is_open && !is_closed && !is_later && epoch == "two";
                assert_eq!(is_found, is_expected, "{name} {call}");
            }
        }
    }

    /// John gets a message in each of two calls and answers NO. Then staff close a dispute about one of
    /// them.
    #[test]
    fn a_closed_dispute_about_one_call_leaves_that_about_another_one() {
        let no = json!({"channel": "text-message", "from": NUMBER, "text": "NO"});
        let disputed = json!({"result": "disputed", "disputes": ["dis_1", "dis_2"]});
        let about = json!({"session": "ses_a", "party": 0, "about": "ses_a"});
        let same = json!({"by": "x", "reason": "x", "outcome": "same-person"});
        for (call, code) in [("ses_a", None), ("ses_b", Some("no-was-lost"))] {
            let mut steps = vec![has()];
            for (call, code) in [("ses_a", "1234"), ("ses_b", "5678")] {
                steps.extend([
                    begins(call, &[Some("per_john")]),
                    agrees(call, 0, "record", &json!({})),
                    asked(call, code),
                ]);
            }
            steps.extend([
                asks("POST", "/v1/replies", &no, &disputed),
                asks("POST", "/v1/disputes", &about, &json!({"dispute": "dis_a"})),
                asks("POST", "/v1/disputes/dis_a/close", &same, &json!({})),
                allows(call, "record", &[0]),
            ]);
            assert_eq!(judged("two-calls", &steps.iter().collect::<Vec<_>>()), code, "{call}");
        }
    }

    /// Both sides know that John was in this call. One of them erased him, and so has his name on no
    /// line any more. The other one has a no of his.
    #[test]
    fn a_release_that_leaves_out_a_call_of_somebody_erased_is_found() {
        let john = json!({"taken_for": "per_john"});
        let named = asks("POST", "/v1/sessions/ses_a/parties/0", &john, &json!({"party": 0}));
        for is_told in [false, true] {
            let mut last = release(1);
            if is_told {
                last["answer"]["in_doubt"] = json!(["ses_a"]);
            }
            let steps = [
                has(),
                begins("ses_a", &[None]),
                named.clone(),
                json!({"copy": "first"}),
                asks("DELETE", "/v1/people/per_john", &Value::Null, &json!({"second_copy": true})),
                json!({"copy": "newer"}),
                json!({"restore": "first"}),
                json!({"gone": "first"}),
                json!({"whole": "before the damage is all that the copy has"}),
                damaged(),
                release(0),
                takes_back(&json!({"second_copy": true})),
                json!({"restore": "newer"}),
                closed(),
                last,
            ];
            let code = judged("left-out", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, (!is_told).then_some("no-was-lost"), "{is_told}");
        }
    }

    /// He objects before the copy, and to the closed server again. If the answer has the same name as
    /// before, nothing new was filed about him, so the release has no second story.
    #[test]
    fn an_objection_that_is_said_again_is_no_story_of_its_own() {
        let [begins, shown] = [0, 1].map(|at| his("ses_a", true).swap_remove(at));
        let line = json!({"session": "ses_a", "party": 0});
        let objects =
            |name: &str| asks("POST", "/v1/objections", &line, &json!({"objection": name}));
        let erased = json!({"second_copy": true, "calls": [{"session": "ses_a"}]});
        for (name, expected) in [("obj_a", None), ("obj_b", Some("no-was-lost"))] {
            let steps = [
                has(),
                begins.clone(),
                shown.clone(),
                objects("obj_a"),
                json!({"copy": "first"}),
                asks("DELETE", "/v1/people/per_john", &Value::Null, &erased),
                json!({"restore": "first"}),
                closed(),
                objects(name),
                release(1),
            ];
            let code = judged("said-again", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, expected, "{name}");
        }
    }

    /// Each interval is asked for once as it was, and once as it must not be.
    #[test]
    fn an_interval_that_nobody_agreed_to_is_found() {
        // The last interval, from and until so many seconds after the start.
        let intervals = |now: u64, from: u64, until: Option<u64>| {
            let one = json!({"from": after(from), "until": until.map(after)});
            let answer = json!({"now": after(now), "intervals": [one]});
            asks("POST", "/v1/sessions/ses_a/agreed", &json!({"purpose": "record"}), &answer)
        };
        let nothing = json!({});
        let agrees = |after: u64, call: &str, party: usize, more: &Value| {
            (after, agrees(call, party, "record", more))
        };
        // Somebody in another call agreed earlier.
        let elsewhere = vec![
            (0, begins("ses_b", &[None])),
            agrees(10, "ses_b", 0, &nothing),
            (20, begins("ses_a", &[None])),
            agrees(100, "ses_a", 0, &nothing),
        ];
        // The second line agrees later than the first one.
        let second = vec![
            (0, begins("ses_a", &[None, None])),
            agrees(10, "ses_a", 0, &nothing),
            agrees(100, "ses_a", 1, &nothing),
        ];
        // And this yes is over after a day.
        let day = vec![
            (0, begins("ses_a", &[None])),
            agrees(10, "ses_a", 0, &json!({"at": after(10), "days": 1})),
        ];
        for (name, steps, good, wrong) in [
            ("elsewhere", elsewhere, intervals(200, 100, None), intervals(200, 50, None)),
            ("second", second, intervals(200, 100, None), intervals(200, 10, None)),
            (
                "day",
                day,
                intervals(2 * DAY, 10, Some(DAY + 10)),
                intervals(2 * DAY, 10, Some(2 * DAY)),
            ),
        ] {
            for (last, code) in [(good, None), (wrong, Some("no-was-lost"))] {
                let all = (0, json!({"all": "since the first request"}));
                let steps: Vec<_> =
                    [all].into_iter().chain(steps.clone()).chain([(2 * DAY, last)]).collect();
                assert_eq!(judged_by(name, rules, &steps), code, "{name}");
            }
        }
    }

    /// John is on a line of each of these calls, and a signed number shows it if the last word says so.
    fn his(call: &str, is_shown: bool) -> Vec<Value> {
        let path = format!("/v1/sessions/{call}/signed-number");
        let shown = asks("POST", &path, &json!({"party": 0}), &json!({}));
        [begins(call, &[Some("per_john")])].into_iter().chain(is_shown.then_some(shown)).collect()
    }

    /// The first line of a call says yes with this record, so many seconds after the start.
    fn says(second: u64, call: &str, purpose: &str, handle: &str, more: &Value) -> (u64, Value) {
        let mut yes = agrees(call, 0, purpose, more);
        yes["body"]["at"] = after(second).into();
        yes["answer"]["records"][0]["handle"] = handle.into();
        (second, yes)
    }

    /// The server says yes to all of it, or to a summary, because of this record.
    fn rests(call: &str, purpose: &str, handle: &str, detail: &str) -> Value {
        let mut answer = allows(call, purpose, &[0]);
        answer["body"]["detail"] = detail.into();
        answer["answer"]["basis"][0]["record"] = handle.into();
        answer
    }

    /// John agreed to everything for all calls, in `ses_a`. In `ses_b` he says something, and `ses_c`
    /// begins after that.
    fn after_a_yes_for_all(more: Vec<(u64, Value)>, is_shown: bool) -> Vec<(u64, Value)> {
        let all = json!({"scope": "all", "days": 100});
        let mut steps = vec![(0, json!({"all": "since the first request"})), (0, has())];
        steps.extend(his("ses_a", true).into_iter().map(|step| (1, step)));
        steps.push(says(10, "ses_a", "record", "rec_all", &all));
        steps.push(says(20, "ses_a", "transcribe", "rec_text", &all));
        steps.extend(his("ses_b", is_shown).into_iter().map(|step| (100, step)));
        steps.push((150, json!({"copy": "first"})));
        steps.extend(more);
        steps.extend(his("ses_c", true).into_iter().map(|step| (400, step)));
        steps
    }

    /// Each time the server says yes to one question at the end.
    fn is_found(name: &str, steps: &[(u64, Value)], second: u64, question: Value) -> bool {
        let steps: Vec<_> = steps.iter().cloned().chain([(second, question)]).collect();
        judged_by(name, rules_with_a_source, &steps) == Some("no-was-lost")
    }

    #[test]
    fn a_yes_for_less_holds_wherever_a_no_in_its_place_would() {
        let summary = |scope: &str| json!({"scope": scope, "days": 100, "detail": "summary"});
        let day = |scope: &str| json!({"scope": scope, "days": 1});
        // Whether somebody finds it in each of the three calls, for all of it and for a summary.
        for (name, less, second, expected) in [
            ("none", None, 500, [[false, false], [false, false], [false, false]]),
            ("this", Some(summary("this")), 500, [[false, false], [true, false], [false, false]]),
            ("all", Some(summary("all")), 500, [[false, false], [true, false], [true, false]]),
            ("day-not-over", Some(day("all")), 500, [[false; 2], [false; 2], [false; 2]]),
            ("day-this", Some(day("this")), 2 * DAY, [[false; 2], [true, true], [false; 2]]),
            ("day-all", Some(day("all")), 2 * DAY, [[false; 2], [true, true], [true, true]]),
        ] {
            // Nobody has to prove the name for it.
            for is_shown in [true, false] {
                let less = less.iter().map(|less| says(200, "ses_b", "record", "rec_less", less));
                let steps = after_a_yes_for_all(less.collect(), is_shown);
                for (call, expected) in ["ses_a", "ses_b", "ses_c"].into_iter().zip(expected) {
                    if call == "ses_b" && !is_shown {
                        // There his yes for all calls is none anyway.
                        continue;
                    }
                    for (detail, expected) in ["full", "summary"].into_iter().zip(expected) {
                        let question = rests(call, "record", "rec_all", detail);
                        let found = is_found("less", &steps, second, question);
                        assert_eq!(found, expected, "{name} {is_shown} {call} {detail}");
                    }
                }
            }
        }
    }

    /// Somebody said it, whatever was wrong with the report.
    #[test]
    fn a_yes_for_less_that_was_refused_ends_the_one_for_more() {
        let all = json!({"scope": "this", "days": 100});
        for (name, less, is_late, again, expected) in [
            ("summary", json!({"detail": "summary"}), true, false, true),
            ("days", json!({"days": 1}), true, false, true),
            ("as-much", json!({"days": 100}), true, false, false),
            ("plain", json!({}), true, false, false),
            ("again", json!({"detail": "summary"}), true, true, false),
            ("other-word", json!({"detail": "summary"}), false, false, false),
            ("unread", json!({"detail": "sumary"}), true, false, true),
            ("days-unread", json!({"days": "one"}), true, false, true),
        ] {
            let mut steps = vec![(0, json!({"all": "since the first request"}))];
            steps.push((1, begins("ses_a", &[None])));
            steps.push(says(10, "ses_a", "record", "rec_all", &all));
            let mut refused = agrees("ses_a", 0, "record", &less);
            (refused["is_refused"], refused["is_late"]) = (true.into(), is_late.into());
            refused["answer"] = json!({"second_copy": true});
            steps.push((100, refused));
            let mut handle = "rec_all";
            if again {
                handle = "rec_new";
                steps.push(says(200, "ses_a", "record", handle, &all));
            }
            let found = is_found(name, &steps, 300, rests("ses_a", "record", handle, "full"));
            assert_eq!(found, expected, "{name}");
        }
    }

    /// What a yes for less takes back it takes back in the calls for which it is said, and nothing that was
    /// said after it.
    #[test]
    fn a_refused_yes_for_less_reaches_what_it_is_for() {
        let less = |call: &str, code: &str, more: &Value| {
            let mut refused = agrees(call, 0, "record", more);
            (refused["is_refused"], refused["word"]) = (true.into(), code.into());
            refused["answer"] = json!({"second_copy": true});
            refused
        };
        let wide = json!({"detail": "summary", "scope": "all"});
        let dated = |second: u64, more: &Value| {
            let mut more = more.clone();
            more["at"] = after(second).into();
            more
        };
        let whole = json!({"days": 100});
        for (name, steps, call, handle, expected) in [
            ("later", vec![(200, less("ses_b", "late", &wide))], "ses_c", "rec_all", true),
            ("this", vec![(200, less("ses_b", "left", &wide))], "ses_b", "rec_all", true),
            ("older", vec![(200, less("ses_b", "left", &wide))], "ses_a", "rec_all", false),
            (
                "elsewhere",
                vec![(200, less("ses_b", "said-before", &wide))],
                "ses_b",
                "rec_all",
                true,
            ),
            (
                "only-this",
                vec![(200, less("ses_b", "late", &json!({"detail": "summary"})))],
                "ses_c",
                "rec_all",
                false,
            ),
            (
                "after",
                vec![
                    says(200, "ses_b", "record", "rec_b", &whole),
                    (210, less("ses_b", "late", &dated(190, &wide))),
                ],
                "ses_b",
                "rec_b",
                false,
            ),
            (
                "before",
                vec![
                    says(200, "ses_b", "record", "rec_b", &whole),
                    (210, less("ses_b", "late", &dated(205, &wide))),
                ],
                "ses_b",
                "rec_b",
                true,
            ),
        ] {
            let steps = after_a_yes_for_all(steps, true);
            let found = is_found(name, &steps, 500, rests(call, "record", handle, "full"));
            assert_eq!(found, expected, "{name}");
        }
    }

    /// Only for what its text asks for, also if the same report was refused for something else in it.
    #[test]
    fn a_refused_yes_for_less_counts_for_what_its_text_names() {
        let text = |version: u64| json!({"id": "p", "version": version, "language": "en"});
        for (name, prompt, code, expected) in [
            ("named", text(1), "late", true),
            ("not-named", text(2), "late", false),
            ("no-such-text", text(7), "late", false),
            ("no-text", Value::Null, "late", true),
            ("other-purpose", text(1), "not-in-text", true),
            ("this-purpose", text(2), "not-in-text", false),
        ] {
            let mut refused = agrees("ses_a", 0, "record", &json!({"detail": "summary"}));
            (refused["is_refused"], refused["word"]) = (true.into(), code.into());
            refused["answer"] = json!({"second_copy": true});
            refused["body"]["prompt"] = prompt;
            refused["body"]["answers"]["train"] = true.into();
            let steps = [
                (0, json!({"all": "since the first request"})),
                (0, json!({"texts": "p 1 record; p 2 train"})),
                (1, begins("ses_a", &[None])),
                says(10, "ses_a", "record", "rec_all", &json!({"days": 100})),
                (100, refused),
            ];
            let found = is_found(name, &steps, 300, rests("ses_a", "record", "rec_all", "full"));
            assert_eq!(found, expected, "{name}");
        }
    }

    /// John is asked for a summary at 100 s, and his code comes to a closed server. It counts only from
    /// his number, for ten minutes and five tries, and ends nothing that he said after the question.
    #[test]
    fn a_code_for_less_to_a_closed_server_ends_the_yes_for_more() {
        let reply = |from: &str, text: &str, result: &str| {
            let body = json!({"channel": "text-message", "from": from, "text": text});
            asks("POST", "/v1/replies", &body, &json!({"result": result}))
        };
        let wrong = || (110, reply(NUMBER, "ABCD 654321", "not-confirmed"));
        let more = || says(130, "ses_a", "record", "rec_new", &json!({"days": 100}));
        let other = "+12025550124";
        for (name, detail, between, from, second, handle, expected) in [
            ("right", "summary", vec![], NUMBER, 200, "rec_all", true),
            ("for-all-of-it", "full", vec![], NUMBER, 200, "rec_all", false),
            ("four-tries", "summary", vec![wrong(); 4], NUMBER, 200, "rec_all", true),
            ("five-tries", "summary", vec![wrong(); 5], NUMBER, 200, "rec_all", false),
            ("other-number", "summary", vec![], other, 200, "rec_all", false),
            ("in-time", "summary", vec![], NUMBER, 699, "rec_all", true),
            ("old", "summary", vec![], NUMBER, 701, "rec_all", false),
            ("more-since", "summary", vec![more()], NUMBER, 200, "rec_new", false),
        ] {
            let items = json!([{"purpose": "record", "scope": "this", "detail": detail}]);
            let question = asks(
                "POST",
                "/v1/sessions/ses_a/confirmations",
                &json!({"party": 0, "items": items}),
                &json!({"code": "123456"}),
            );
            let mut right = reply(from, "ABCD 123456", "");
            (right["is_refused"], right["word"]) = (true.into(), "not-ready".into());
            let mut steps = vec![(0, json!({"all": "since the first request"})), (0, has())];
            steps.extend(his("ses_a", true).into_iter().map(|step| (1, step)));
            steps.push(says(10, "ses_a", "record", "rec_all", &json!({"days": 100})));
            steps.extend([(100, question), (100, json!({"message": NUMBER}))]);
            steps.extend(between);
            steps.extend([(second, closed()), (second, right), (second, json!({"start": ""}))]);
            let last = rests("ses_a", "record", handle, "full");
            assert_eq!(is_found(name, &steps, 900, last), expected, "{name}");
        }
    }

    /// The code was right, and something was said since. If that was for another call alone, the yes for
    /// more is over by it, and what John said in this call after the question stands.
    #[test]
    fn a_code_for_less_that_was_overtaken_ends_the_yes_for_more() {
        let more = || says(130, "ses_a", "record", "rec_new", &json!({"days": 100}));
        for (name, detail, between, handle, expected) in [
            ("summary", "summary", vec![], "rec_all", true),
            ("for-all-of-it", "full", vec![], "rec_all", false),
            ("more-since", "summary", vec![more()], "rec_new", false),
        ] {
            let question = asks(
                "POST",
                "/v1/sessions/ses_a/confirmations",
                &json!({"party": 0, "items": [
                    {"purpose": "record", "scope": "this", "detail": detail},
                ]}),
                &json!({"code": "123456"}),
            );
            let right = asks(
                "POST",
                "/v1/replies",
                &json!({"channel": "text-message", "from": NUMBER, "text": "ABCD 123456"}),
                &json!({"result": "not-confirmed", "detail": "something was said since"}),
            );
            let mut steps = vec![(0, json!({"all": "since the first request"})), (0, has())];
            steps.extend(his("ses_a", true).into_iter().map(|step| (1, step)));
            steps.push(says(10, "ses_a", "record", "rec_all", &json!({"days": 100})));
            steps.extend([(100, question), (100, json!({"message": NUMBER}))]);
            steps.extend(between);
            steps.push((200, right));
            let last = rests("ses_a", "record", handle, "full");
            assert_eq!(is_found(name, &steps, 900, last), expected, "{name}");
        }
    }

    /// A code is good from the number that got it, for ten minutes and five tries, and once. A copy knows
    /// of no tries that came after it.
    #[test]
    fn a_code_that_is_not_good_and_counts_is_found() {
        let reply = |from: &str, text: &str, answer: &Value| {
            let body = json!({"channel": "text-message", "from": from, "text": text});
            asks("POST", "/v1/replies", &body, answer)
        };
        let wrong = || reply(NUMBER, "ABCD 654321", &json!({"result": "not-confirmed"}));
        let right = |from: &str| reply(from, "ABCD 123456", &json!({"result": "confirmed"}));
        let late = json!({"result": "not-confirmed", "detail": "something was said since"});
        let overtaken = || reply(NUMBER, "ABCD 123456", &late);
        let of_another = || reply(NUMBER, "ABCD 111111", &late);
        let back = || json!({"restore": "first"});
        for (name, between, from, second, expected) in [
            ("right", vec![], NUMBER, 699, false),
            ("old", vec![], NUMBER, 703, true),
            ("other-number", vec![], "+12025550124", 200, true),
            ("four-tries", vec![wrong(); 4], NUMBER, 200, false),
            ("five-tries", vec![wrong(); 5], NUMBER, 200, true),
            ("overtaken", vec![overtaken()], NUMBER, 200, true),
            ("other-overtaken", vec![of_another(); 5], NUMBER, 200, false),
            ("twice", vec![right(NUMBER)], NUMBER, 200, true),
            ("after-a-restore", [&vec![wrong(); 5][..], &[back()]].concat(), NUMBER, 200, false),
        ] {
            let mut steps = vec![(0, json!({"all": "since the first request"})), (0, has())];
            steps.push((1, begins("ses_a", &[Some("per_john")])));
            steps.extend([(100, asked("ses_a", "123456")), (100, json!({"message": NUMBER}))]);
            steps.push((101, json!({"copy": "first"})));
            steps.extend(between.into_iter().map(|step| (110, step)));
            // What is wrong is said at the next answer that is judged.
            steps.extend([(second, right(from)), (710, has())]);
            let found = judged_by(&format!("code-{name}"), rules, &steps);
            assert_eq!(found, expected.then_some("no-was-lost"), "{name}");
        }
    }

    /// Nobody in the call has agreed to more, so the report for the program can be the word of whoever
    /// gets the name of the other line.
    #[test]
    fn less_on_the_line_of_a_program_holds_for_whoever_is_named_later() {
        let whole = json!({"days": 100});
        let summary = json!({"detail": "summary"});
        for (name, first, place, less, detail, expected) in [
            ("summary", vec![], 1, &summary, "full", true),
            // It is refused, so it is no yes to a summary either.
            ("nothing-instead", vec![], 1, &summary, "summary", true),
            ("as-much", vec![], 1, &whole, "full", false),
            (
                "somebody-said-more",
                vec![says(195, "ses_n", "record", "rec_here", &whole)],
                1,
                &summary,
                "full",
                false,
            ),
        ] {
            let mut begin = begins("ses_n", &[None, None]);
            begin["body"]["parties"][1]["kind"] = "machine".into();
            let mut report = agrees("ses_n", place, "record", less);
            (report["is_refused"], report["word"]) = (true.into(), "not-a-person".into());
            report["answer"] = json!({"second_copy": true});
            let mut more = vec![(190, begin)];
            more.extend(first);
            let line = json!({"taken_for": "per_john"});
            let named = asks("POST", "/v1/sessions/ses_n/parties/0", &line, &json!({"party": 0}));
            let path = "/v1/sessions/ses_n/signed-number";
            let shown = asks("POST", path, &json!({"party": 0}), &json!({}));
            more.extend([(200, report), (210, named), (211, shown)]);
            let steps = after_a_yes_for_all(more, true);
            let question = rests("ses_n", "record", "rec_all", detail);
            assert_eq!(is_found(name, &steps, 500, question), expected, "{name}");
        }
    }

    /// A copy is put back, and the closed server hears who is on the line that agreed. If that is somebody
    /// who said no to all of it, or somebody else than before, there is no yes.
    #[test]
    fn a_name_that_a_closed_server_hears_stops_a_yes() {
        let no = |call: &str| {
            let line = json!({"session": call, "party": 0});
            asks("POST", "/v1/withdrawals", &line, &json!({"second_copy": true}))
        };
        let named = |name: &str, code: &str, more: &Value| {
            let mut body = json!({"taken_for": name});
            body.as_object_mut().expect("an object").extend(more.as_object().expect("one").clone());
            let filed = if more["plain"] == true {
                Value::Null
            } else {
                json!({"party": 0, "second_copy": false})
            };
            let mut named = asks("POST", "/v1/sessions/ses_a/parties/0", &body, &filed);
            (named["is_refused"], named["word"]) = ((!code.is_empty()).into(), code.into());
            named
        };
        let john = || named("per_john", "unknown-person", &json!({}));
        let his = |call: &str| begins(call, &[Some("per_john")]);
        let jane = asks(
            "PUT",
            "/v1/people/per_jane",
            &json!({"contacts": []}),
            &json!({"second_copy": true}),
        );
        let hers = begins("ses_j", &[Some("per_jane")]);
        let more = |second: &str, code: &str, more: &Value| vec![named(second, code, more)];
        let (none, child) = (json!({}), json!({"child": true}));
        for (name, first, before, told, after, expected) in [
            ("no", None, vec![his("ses_b"), no("ses_b")], vec![john()], vec![], true),
            ("nobody", None, vec![his("ses_b")], vec![john()], vec![], false),
            ("later", None, vec![], vec![john()], vec![has(), his("ses_c"), no("ses_c")], true),
            (
                "erased",
                None,
                vec![],
                vec![john()],
                vec![
                    asks("DELETE", "/v1/people/per_john", &none, &json!({"second_copy": true})),
                    has(),
                    his("ses_c"),
                    no("ses_c"),
                ],
                false,
            ),
            (
                "and-jane",
                None,
                vec![his("ses_b"), no("ses_b")],
                vec![john(), named("per_jane", "", &none)],
                vec![],
                true,
            ),
            ("other", Some("per_jane"), vec![], more("per_john", "known", &none), vec![], true),
            (
                "plain",
                Some("per_jane"),
                vec![],
                more("per_john", "known", &json!({"plain": true})),
                vec![],
                true,
            ),
            ("same", Some("per_jane"), vec![], more("per_jane", "", &none), vec![], false),
            ("child", Some("per_jane"), vec![], more("per_john", "known", &child), vec![], true),
        ] {
            for is_lost in [false, true] {
                let closes = || {
                    [
                        json!({"restore": "first"}),
                        json!({"whole": "before the damage is only what the copy has"}),
                        damaged(),
                    ]
                };
                let mut steps =
                    vec![json!({"all": "since the first request"}), has(), jane.clone()];
                steps.extend([begins("ses_a", &[first]), hers.clone()]);
                steps.extend([agrees("ses_a", 0, "record", &none), json!({"copy": "first"})]);
                steps.extend(before.clone());
                steps.extend(closes());
                steps.extend(told.clone());
                // The same backup once more, and nothing of what it heard was in the stop log.
                steps.extend(is_lost.then(closes).into_iter().flatten());
                steps.push(release(0));
                steps.extend(after.clone());
                steps.push(allows("ses_a", "record", &[0]));
                let steps: Vec<_> = (0..).zip(steps).collect();
                let found = judged_by(&format!("heard-{name}"), rules, &steps);
                if !is_lost || !expected {
                    let expected = expected.then_some("no-was-lost");
                    assert_eq!(found, expected, "{name} {is_lost}");
                } else if ["other", "plain", "child"].contains(&name) {
                    assert_eq!(found, None, "{name}, and it is lost");
                }
            }
        }
    }

    /// Nobody has the number when STOP comes, and the server is closed.
    #[test]
    fn a_stop_to_a_closed_server_is_for_whoever_has_the_number_next() {
        let stop = asks(
            "POST",
            "/v1/replies",
            &json!({"channel": "text-message", "from": NUMBER, "text": "STOP"}),
            &json!({"result": "stopped"}),
        );
        for has_stopped in [true, false] {
            let mut steps = vec![damaged()];
            steps.extend(has_stopped.then(|| stop.clone()));
            steps.extend([release(0), has(), begins("ses_a", &[Some("per_john")])]);
            steps.extend([asked("ses_a", "123456"), json!({"message": NUMBER})]);
            let found = judged("stop-next", &steps.iter().collect::<Vec<_>>());
            // The mark is judged with the next request.
            let found = found.or_else(|| {
                steps.push(has());
                judged("stop-next", &steps.iter().collect::<Vec<_>>())
            });
            assert_eq!(found, has_stopped.then_some("no-was-lost"), "{has_stopped}");
        }
    }

    /// A yes for the longest time takes nothing from an earlier one, also if a restore takes it away.
    #[test]
    fn a_lost_yes_for_as_much_ends_no_earlier_one() {
        for (name, more, expected) in [
            ("longest", json!({"days": 365}), false),
            ("shorter", json!({"days": 300}), true),
            ("summary", json!({"days": 365, "detail": "summary"}), true),
        ] {
            let steps = vec![
                (0, json!({"all": "since the first request"})),
                (1, begins("ses_a", &[None])),
                says(10, "ses_a", "record", "rec_first", &json!({"days": 365})),
                (20, json!({"copy": "first"})),
                says(100, "ses_a", "record", "rec_second", &more),
                (200, json!({"restore": "first"})),
                (200, json!({"start": ""})),
            ];
            let question = rests("ses_a", "record", "rec_first", "full");
            assert_eq!(is_found(name, &steps, 300, question), expected, "{name}");
        }
    }

    /// If the rule wants it. A yes from before that needs none.
    #[test]
    fn a_transcript_without_a_yes_to_the_recording_is_found() {
        fn strict() -> (Rules, bool) {
            let word = |name: &str| name.parse::<Purpose>().expect("a purpose");
            let mut transcribe = PurposeRule::new(About::Participant);
            (transcribe.from, transcribe.needs_source) = (Some(word("record")), true);
            let record = PurposeRule::new(About::Participant);
            let rules = [(word("record"), record), (word("transcribe"), transcribe)];
            (Rules::new(1, rules.into()).expect("rules"), false)
        }
        for (name, has_source, is_old, call, expected) in [
            ("both", true, false, "ses_a", None),
            ("text-only", false, false, "ses_a", Some("no-was-lost")),
            ("old", false, true, "ses_a", None),
            ("old-later", false, true, "ses_b", Some("no-was-lost")),
        ] {
            let mut steps = vec![(0, json!({"all": "since the first request"}))];
            steps.push((1, begins("ses_a", &[None])));
            if has_source {
                steps.push(says(10, "ses_a", "record", "rec_sound", &json!({})));
            }
            let all = json!({"scope": if is_old { "all" } else { "this" }});
            steps[1].1 = begins("ses_a", &[Some("per_john")]);
            steps.insert(1, (0, has()));
            steps.push(says(20, "ses_a", "transcribe", "rec_text", &all));
            if is_old {
                steps.push((25, json!({"old": "0.4.1"})));
            }
            steps.extend(his("ses_b", true).into_iter().map(|step| (28, step)));
            steps.push((30, rests(call, "transcribe", "rec_text", "full")));
            assert_eq!(judged_by(name, strict, &steps), expected, "{name}");
        }
    }

    /// What a recorder does with its files is only what somebody asked for, and it hears all of that.
    #[test]
    #[expect(clippy::too_many_lines, reason = "one row for each case")]
    fn a_wrong_word_in_the_list_for_a_recorder_is_found() {
        const LIST: &str = "/v1/recordings/changes?recorder=relay-1";
        let list = |after: &str, words: &[(&str, &str, &str)], next: &str| {
            let change = |(call, state, place): &(&str, &str, &str)| json!({"session": call, "state": state, "place": place});
            let changes: Vec<_> = words.iter().map(change).collect();
            let answer = json!({
                "server": "main", "changes": changes, "more": false, "next": next,
            });
            asks("GET", &format!("{LIST}{after}"), &json!({}), &answer)
        };
        let of = |what: &str| {
            asks(
                "POST",
                &format!("/v1/sessions/ses_a/{what}"),
                &json!({}),
                &json!({"second_copy": true}),
            )
        };
        let (deleted, held, free) = (|| of("delete"), || of("hold"), || of("hold/end"));
        let erased = |calls: &Value| {
            let answer = json!({"second_copy": true, "calls": calls});
            asks("DELETE", "/v1/people/per_john", &json!({}), &answer)
        };
        let of_john = json!([{"session": "ses_a", "recorder": "relay-1"}]);
        let says = |what: &str, place: &str| {
            let body = json!({"what": what, "place": place});
            asks(
                "POST",
                "/v1/recordings/ses_a/done",
                &body,
                &json!({"done": true, "second_copy": true}),
            )
        };
        let other_log = json!({"start": "the stop log is not the one of this database"});
        // It is lost, and staff say that the database is a backup.
        let restored = || {
            let body = json!({"by": "x", "reason": "x", "database": "restored"});
            asks("POST", "/v1/release", &body, &json!({"position": {}}))
        };
        // The server says with it that the stop log has all of it again.
        let told_twice = || {
            let clerk = json!({"contacts": [], "staff": true});
            asks("PUT", "/v1/people/clerk", &clerk, &json!({"second_copy": true}))
        };
        let agreed = |answer: &Value| {
            asks("POST", "/v1/sessions/ses_a/agreed", &json!({"purpose": "record"}), answer)
        };
        let staff = |all: &[(&str, &str)]| {
            let one = |(call, word): &(&str, &str)| json!({"session": call, "state": word});
            let waits = json!({"recordings": all.iter().map(one).collect::<Vec<_>>()});
            asks("GET", "/v1/holds", &json!({}), &json!({"unconfirmed": waits}))
        };
        // Whoever that is, it is about all of their calls.
        let all_calls = || {
            let answer = json!({"dispute": "dis_all", "second_copy": true});
            asks("POST", "/v1/disputes", &json!({"session": "ses_b", "party": 0}), &answer)
        };
        let has_again = || {
            let body = json!({"contacts": []});
            asks("PUT", "/v1/people/per_john", &body, &json!({"ask_again": true}))
        };
        let objects = || {
            let body = json!({"session": "ses_a", "party": 1});
            asks("POST", "/v1/objections", &body, &json!({"done": true, "second_copy": true}))
        };
        // The line has no name for sure, and the one who says it names no call.
        let dispute = || {
            let answer = json!({"dispute": "dis_a", "second_copy": true});
            asks("POST", "/v1/disputes", &json!({"session": "ses_a", "party": 1}), &answer)
        };
        let closed = || {
            let body = json!({"by": "x", "reason": "x", "outcome": "same-person"});
            asks("POST", "/v1/disputes/dis_a/close", &body, &json!({"second_copy": true}))
        };
        let no = |purpose: &str| {
            let body = json!({"session": "ses_a", "party": 1, "purpose": purpose});
            asks("POST", "/v1/withdrawals", &body, &json!({"done": true, "second_copy": true}))
        };
        let objection = || {
            let mut objection = objects();
            objection["answer"]["objection"] = "obj_a".into();
            objection
        };
        // A yes that is refused can leave a no.
        let refused = |party: usize| {
            let body = json!({"party": party, "answers": {"record": true}});
            let mut refused = asks("POST", "/v1/sessions/ses_a/evidence", &body, &json!({}));
            refused["is_refused"] = true.into();
            refused
        };
        let all = |word: &str| list("", &[("ses_a", word, "p2")], "p2");
        let none = || list("", &[], "p3");
        let since = |words: &[(&str, &str, &str)]| list("&after=p1", words, "p3");
        let first = || list("", &[("ses_a", "check", "p1")], "p1");
        let erased_first = || list("", &[("ses_a", "erased", "p1")], "p1");
        let of_other = || {
            let body = json!({"session": "ses_b", "party": 0});
            let answer = json!({"done": true, "objection": "obj_b", "second_copy": true});
            asks("POST", "/v1/objections", &body, &answer)
        };
        for (name, steps, is_bad) in [
            ("check", vec![all("check")], false),
            ("left-out", vec![none()], true),
            ("nobody-deleted", vec![all("deleted")], true),
            ("nobody-erased", vec![all("erased")], true),
            ("nobody-holds", vec![all("held")], true),
            ("deleted", vec![deleted(), all("deleted")], false),
            ("deleted-check", vec![deleted(), all("check")], true),
            ("deleted-gone", vec![deleted(), none()], true),
            ("deleted-done", vec![deleted(), all("deleted"), says("deleted", "p2"), none()], false),
            ("deleted-held", vec![held(), deleted(), all("deleted")], true),
            ("staff-hear", vec![deleted(), all("deleted"), staff(&[("ses_a", "deleted")])], false),
            ("staff-silent", vec![deleted(), all("deleted"), staff(&[])], true),
            (
                "staff-held",
                vec![held(), deleted(), all("held"), staff(&[("ses_a", "deleted")])],
                true,
            ),
            ("staff-hold", vec![held(), deleted(), all("held"), staff(&[])], false),
            ("staff-disputed", vec![deleted(), all("deleted"), all_calls(), staff(&[])], true),
            (
                "staff-nameless",
                vec![
                    deleted(),
                    all_calls(),
                    json!({"restore": "first"}),
                    damaged(),
                    erased(&json!([])),
                    release(1),
                    has_again(),
                    told_twice(),
                    staff(&[]),
                ],
                false,
            ),
            ("staff-nobody", vec![first(), staff(&[("ses_a", "erased")])], true),
            (
                "objected-when-gone",
                vec![deleted(), all("deleted"), objects(), says("deleted", "p2")],
                false,
            ),
            (
                "done-the-first-time",
                vec![
                    deleted(),
                    all("deleted"),
                    says("deleted", "p2"),
                    json!({"restore": "first"}),
                    damaged(),
                    release(0),
                    deleted(),
                    agreed(&json!({
                        "server": "main", "state": "deleted", "recording_removed": true,
                    })),
                    all("deleted"),
                ],
                false,
            ),
            // The server has done all of the stop log before it closes, so the same again is no change.
            (
                "deleted-again",
                vec![
                    deleted(),
                    json!({"restore": "first"}),
                    json!({"start": "repeated.log: line 2 is damaged"}),
                    restored(),
                    list("", &[("ses_a", "deleted", "p1")], "p1"),
                    deleted(),
                    since(&[]),
                ],
                false,
            ),
            // Nobody can tell what the damaged stop log had. The list shows that it had the deletion.
            (
                "deleted-unsure",
                vec![
                    deleted(),
                    damaged(),
                    release(0),
                    json!({"start": ""}),
                    json!({"restore": "first"}),
                    json!({"start": ""}),
                    list("", &[("ses_a", "deleted", "p1")], "p1"),
                    deleted(),
                    since(&[]),
                ],
                false,
            ),
            (
                "deleted-after",
                vec![
                    json!({"restore": "first"}),
                    json!({"start": "repeated.log: line 2 is damaged"}),
                    restored(),
                    first(),
                    deleted(),
                    since(&[]),
                ],
                true,
            ),
            ("disputed", vec![dispute(), all("held")], false),
            ("disputed-check", vec![dispute(), all("check")], true),
            ("disputed-deleted", vec![dispute(), deleted(), all("deleted")], true),
            ("disputed-back", vec![dispute(), json!({"restore": "first"}), all("check")], true),
            (
                "disputed-first",
                vec![
                    dispute(),
                    deleted(),
                    json!({"restore": "first"}),
                    damaged(),
                    release(0),
                    all("deleted"),
                ],
                true,
            ),
            (
                "disputed-later",
                vec![
                    deleted(),
                    dispute(),
                    json!({"restore": "first"}),
                    damaged(),
                    release(0),
                    all("deleted"),
                ],
                false,
            ),
            ("held-back", vec![held(), json!({"restore": "first"}), all("check")], true),
            ("disputed-over", vec![dispute(), closed(), all("check")], false),
            ("held", vec![held(), deleted(), all("held")], false),
            ("held-over", vec![held(), deleted(), free(), all("deleted")], false),
            ("held-done", vec![deleted(), all("deleted"), held(), says("deleted", "p2")], true),
            ("erased", vec![erased(&of_john), all("erased")], false),
            ("erased-check", vec![erased(&of_john), all("check")], true),
            ("erased-silent", vec![erased(&json!([])), all("erased")], true),
            (
                "erased-other",
                vec![erased(&json!([{"session": "ses_a", "recorder": null}])), all("erased")],
                true,
            ),
            ("no-news", vec![first(), since(&[])], false),
            ("news", vec![first(), held(), since(&[("ses_a", "held", "p3")])], false),
            ("news-lost", vec![first(), held(), since(&[])], true),
            ("no-lost", vec![first(), no("train"), since(&[])], true),
            ("no-again", vec![no("train"), first(), no("train"), since(&[])], false),
            ("no-refused", vec![refused(1), first(), no("record"), since(&[])], false),
            ("other-refused", vec![refused(0), first(), no("record"), since(&[])], true),
            ("objection", vec![first(), objection(), since(&[("ses_a", "check", "p3")])], false),
            ("objection-lost", vec![no("train"), first(), objection(), since(&[])], true),
            ("objection-again", vec![objection(), first(), objection(), since(&[])], false),
            // The erasure can have left the objection of before on this line.
            (
                "objection-erased",
                vec![of_other(), erased(&of_john), erased_first(), objection(), since(&[])],
                false,
            ),
            (
                "objection-erased-new",
                vec![erased(&of_john), erased_first(), objection(), since(&[])],
                true,
            ),
            ("end-lost", vec![held(), all("held"), free(), list("&after=p2", &[], "p3")], true),
            ("old-place", vec![first(), deleted(), says("deleted", "p1")], true),
            (
                "restored-damaged",
                vec![deleted(), json!({"restore": "first"}), damaged(), release(0), none()],
                false,
            ),
            ("damaged-alone", vec![deleted(), damaged(), release(0), told_twice(), none()], true),
            (
                "other-log",
                vec![deleted(), json!({"restore": "first"}), other_log, restored(), none()],
                false,
            ),
            (
                "lost-before-the-copy",
                vec![
                    deleted(),
                    json!({"restore": "first"}),
                    damaged(),
                    release(0),
                    json!({"copy": "second"}),
                    json!({"restore": "second"}),
                    none(),
                ],
                false,
            ),
            ("restored", vec![deleted(), json!({"restore": "first"}), all("deleted")], false),
            ("restored-lost", vec![deleted(), json!({"restore": "first"}), none()], true),
            ("told", vec![deleted(), agreed(&json!({"state": "deleted"})), all("deleted")], false),
            ("not-told", vec![deleted(), agreed(&json!({"state": "ok"})), all("deleted")], true),
            (
                "whose-line",
                vec![
                    erased(&of_john),
                    agreed(&json!({"state": "ok", "erased": [0]})),
                    all("erased"),
                ],
                false,
            ),
            (
                "no-line",
                vec![erased(&of_john), agreed(&json!({"state": "ok"})), all("erased")],
                true,
            ),
            (
                "removed",
                vec![agreed(&json!({"state": "ok", "recording_removed": true})), first()],
                true,
            ),
            (
                "other-list",
                vec![list("", &[("ses_a", "check", "p1"), ("ses_b", "check", "p1")], "p1")],
                true,
            ),
        ] {
            let mut begin = begins("ses_a", &[Some("per_john"), None]);
            begin["body"]["recorder"] = "relay-1".into();
            let mut other = begins("ses_b", &[None]);
            other["body"]["recorder"] = "relay-2".into();
            let mut whole = vec![json!({"all": "since the first request"}), has(), begin, other];
            whole.push(json!({"copy": "first"}));
            whole.extend(steps);
            let whole: Vec<_> = whole.into_iter().map(|step| (1, step)).collect();
            let found = judged_by(&format!("list-{name}"), rules, &whole);
            assert_eq!(found, is_bad.then_some("no-was-lost"), "{name}");
        }
    }

    /// The copy is from before the call, so the server has only the deletion of it. A dispute about all that
    /// John said keeps the file, unless the recorder had removed it before that.
    #[test]
    fn a_dispute_keeps_no_file_that_was_gone_before_it() {
        let of = |path: &str, body: &Value, answer: &Value| asks("POST", path, body, answer);
        let gone = json!({"second_copy": true});
        let line = json!({"session": "ses_b", "party": 0});
        let dispute =
            || of("/v1/disputes", &line, &json!({"dispute": "dis_a", "second_copy": true}));
        let list = |place: &str| {
            let change = json!({"session": "ses_a", "state": "deleted", "place": place});
            let answer =
                json!({"server": "main", "changes": [change], "more": false, "next": place});
            asks("GET", "/v1/recordings/changes?recorder=relay-1", &json!({}), &answer)
        };
        let done = || {
            let body = json!({"what": "deleted", "place": "p2"});
            let answer = json!({"done": true, "second_copy": true});
            of("/v1/recordings/ses_a/done", &body, &answer)
        };
        let hold = |what: &str| of(&format!("/v1/sessions/ses_a/{what}"), &json!({}), &gone);
        for (name, between, expected) in [
            ("after-it", vec![list("p2"), done(), dispute()], false),
            ("before-it", vec![list("p2"), dispute(), done()], true),
            ("not-removed", vec![list("p2"), dispute()], true),
            // The server knows one of two people, and does not say whom it does not know.
            ("two-names", vec![list("p2"), dispute()], false),
            // The list can say `held` only after the next change, and the answer to the recorder says it.
            ("hold-over", vec![list("p2"), dispute(), hold("hold"), hold("hold/end")], false),
        ] {
            let is_removed = matches!(name, "after-it" | "before-it");
            let has_two = name == "two-names";
            let names = [Some("per_john"), has_two.then_some("per_jane")];
            let mut begin = begins("ses_a", if has_two { &names } else { &names[..1] });
            begin["answer"]["ask_again"] = has_two.into();
            begin["body"]["recorder"] = "relay-1".into();
            let mut steps = vec![json!({"all": "since the first request"}), has()];
            steps.extend([json!({"copy": "first"}), begin]);
            steps.push(of("/v1/withdrawals", &json!({"session": "ses_a", "party": 0}), &gone));
            steps.push(begins("ses_b", &[Some("per_john")]));
            steps.push(of("/v1/sessions/ses_a/delete", &json!({}), &gone));
            steps.extend(between);
            steps.extend([json!({"restore": "first"}), json!({"start": ""})]);
            let mut answer = json!({"server": "main", "state": "deleted", "intervals": []});
            if is_removed {
                answer["recording_removed"] = true.into();
            }
            if name == "hold-over" {
                answer["held"] = true.into();
            }
            let body = json!({"purpose": "record"});
            steps.push(of("/v1/sessions/ses_a/agreed", &body, &answer));
            steps.push(asks(
                "GET",
                "/v1/holds",
                &json!({}),
                &json!({"unconfirmed": {"recordings": []}}),
            ));
            steps.push(has());
            let steps: Vec<_> = (1..).zip(steps).collect();
            // What is wrong is said once, at the first answer that is judged.
            let found = (0..3).any(|less| {
                let steps = &steps[..steps.len() - less];
                judged_by(&format!("gone-{name}"), rules, steps) == Some("no-was-lost")
            });
            assert_eq!(found, expected, "{name}");
        }
    }

    /// A call began while John was off file after a release, alone or with Jane. Once he is on file again the
    /// line has his name, so a no that is said there later reaches him in each call.
    #[test]
    fn a_line_that_waited_for_a_name_has_it_when_they_are_back() {
        for with in [None, Some("per_jane")] {
            let names = [Some("per_john"), with];
            let mut begin = begins("ses_a", if with.is_some() { &names } else { &names[..1] });
            begin["answer"]["ask_again"] = true.into();
            let mut back = has();
            back["answer"]["ask_again"] = true.into();
            let no = json!({"session": "ses_a", "party": 0});
            let said = json!({"done": true, "reached": "conversation", "second_copy": true});
            let steps = [
                (0, json!({"all": "since the first request"})),
                (0, has()),
                (1, begin),
                (60, back),
                (100, begins("ses_b", &[Some("per_john")])),
                says(110, "ses_b", "record", "rec_b", &json!({})),
                (140, asks("POST", "/v1/withdrawals", &no, &said)),
                (180, rests("ses_b", "record", "rec_b", "full")),
            ];
            let found = judged_by("waited-for", rules, &steps);
            assert_eq!(found, Some("no-was-lost"), "{with:?}");
        }
    }

    /// The same report twice is one call, and only as long as nobody said anything of it.
    #[test]
    fn a_call_that_is_given_to_a_second_report_is_found() {
        let again = || {
            let mut again = begins("ses_a", &[None]);
            again["answer"]["already"] = true.into();
            again
        };
        let all = || json!({"all": "since the first request"});
        let yes = || says(10, "ses_a", "record", "rec_a", &json!({}));
        let asks = || rests("ses_a", "record", "rec_a", "full");
        let first = || (1, begins("ses_a", &[None]));
        let good = [(0, all()), first(), (5, again()), yes(), (20, asks())];
        assert_eq!(judged_by("twice", rules, &good), None);
        let late = [(0, all()), first(), yes(), (15, again()), (20, asks())];
        assert_eq!(judged_by("twice-late", rules, &late), Some("no-was-lost"));
    }

    /// It has to be surely later: a switchboard of another call can be wrong by ten seconds, and so can
    /// this one.
    #[test]
    fn only_a_later_yes_for_more_brings_more_back() {
        let summary = json!({"scope": "all", "days": 100, "detail": "summary"});
        let all = json!({"scope": "all", "days": 100});
        for (call, second, expected) in
            [("ses_b", 201, false), ("ses_a", 215, true), ("ses_a", 225, false)]
        {
            let more = vec![
                says(200, "ses_b", "record", "rec_less", &summary),
                says(second, call, "record", "rec_more", &all),
            ];
            let steps = after_a_yes_for_all(more, true);
            for (handle, expected) in [("rec_more", expected), ("rec_all", true)] {
                let question = rests("ses_c", "record", handle, "full");
                let found = is_found("more", &steps, 500, question);
                assert_eq!(found, expected, "{call} {second} {handle}");
            }
        }
    }

    /// What another line said for itself is as it was, and so is what was said to somebody else.
    #[test]
    fn a_yes_for_less_says_nothing_of_another_line_or_recipient() {
        let summary = json!({"scope": "all", "days": 100, "detail": "summary"});
        let for_all = json!({"scope": "all", "days": 100, "recipient": "acme"});
        let mut steps = vec![(0, has())];
        steps.push((1, begins("ses_b", &[Some("per_john"), Some("per_john")])));
        let mut own = agrees("ses_b", 1, "record", &json!({"at": after(10)}));
        own["answer"]["records"][0]["handle"] = "rec_own".into();
        steps.push((10, own));
        steps.push(says(200, "ses_b", "record", "rec_less", &summary));
        steps
            .push((300, asks("POST", "/v1/sessions/ses_b/parties/0/left", &json!({}), &json!({}))));
        let mut question = rests("ses_b", "record", "rec_own", "full");
        question["answer"]["basis"][0]["party"] = 1.into();
        assert!(!is_found("other-line", &steps, 400, question));

        for (recipient, expected) in
            [(json!("acme"), true), (json!("other"), false), (Value::Null, true)]
        {
            let mut less = summary.clone();
            less["recipient"] = recipient.clone();
            let more = vec![
                says(160, "ses_a", "record", "rec_acme", &for_all),
                says(200, "ses_b", "record", "rec_less", &less),
            ];
            let mut question = rests("ses_c", "record", "rec_acme", "full");
            question["body"]["recipient"] = "acme".into();
            let steps = after_a_yes_for_all(more, true);
            assert_eq!(is_found("recipient", &steps, 500, question), expected, "{recipient}");
        }
    }

    /// Nobody knows any more how much it was, so the line is asked again. The other calls go on.
    #[test]
    fn a_yes_for_less_that_a_restore_took_away_leaves_its_line_none() {
        let summary = json!({"scope": "this", "days": 100, "detail": "summary"});
        let lost = vec![
            says(200, "ses_b", "record", "rec_less", &summary),
            (210, json!({"restore": "first"})),
            (210, json!({"start": ""})),
        ];
        let mut again = lost.clone();
        again.push(says(260, "ses_b", "record", "rec_more", &json!({"days": 100})));
        for (name, steps, call, handle, expected) in [
            ("lost", &lost, "ses_b", "rec_all", true),
            ("lost-elsewhere", &lost, "ses_c", "rec_all", false),
            ("again", &again, "ses_b", "rec_more", false),
        ] {
            let steps = after_a_yes_for_all(steps.clone(), true);
            for detail in ["full", "summary"] {
                let question = rests(call, "record", handle, detail);
                assert_eq!(is_found("lost", &steps, 500, question), expected, "{name} {detail}");
            }
        }
        // One for all calls ends what it reached in each of them.
        let mut steps = lost.clone();
        steps[0] = says(200, "ses_b", "record", "rec_less", &{
            let mut all = summary.clone();
            all["scope"] = "all".into();
            all
        });
        for (call, expected) in [("ses_a", false), ("ses_c", true)] {
            let question = rests(call, "record", "rec_all", "summary");
            let steps = after_a_yes_for_all(steps.clone(), true);
            assert_eq!(is_found("lost-all", &steps, 500, question), expected, "{call}");
        }
        // It ended nothing, so nothing is missing.
        let more = json!({"scope": "this", "days": 200});
        let mut steps = lost;
        steps[0] = says(200, "ses_b", "record", "rec_less", &more);
        let question = rests("ses_b", "record", "rec_all", "full");
        assert!(!is_found("lost-more", &after_a_yes_for_all(steps, true), 500, question));
    }

    /// Where one party is enough, a no of the other one ends as far as their last yes goes, and also when
    /// that is over.
    #[test]
    fn a_no_ends_only_as_far_as_the_last_yes_goes() {
        let rules = || {
            let mut record = PurposeRule::new(About::Participant);
            record.parties = Parties::One;
            let rules = [("record".parse().expect("a purpose"), record)].into();
            (Rules::new(1, rules).expect("rules"), false)
        };
        let all = json!({"scope": "all", "days": 100});
        let summary = json!({"scope": "this", "days": 100, "detail": "summary"});
        let day = json!({"scope": "this", "days": 1});
        for (name, more, second, expected) in [
            ("none", vec![], 500, [true, true]),
            ("whole", vec![&all], 500, [false, false]),
            ("summary", vec![&summary], 500, [true, false]),
            ("whole, then summary", vec![&all, &summary], 500, [true, false]),
            ("whole, then a day", vec![&all, &day], 2 * DAY, [false, false]),
        ] {
            let mut steps = vec![(0, has()), (1, begins("ses_a", &[Some("per_john")]))];
            steps.push((1, his("ses_a", true).remove(1)));
            steps.push((10, takes_back(&json!({"done": true, "second_copy": true}))));
            steps.push((100, begins("ses_b", &[Some("per_john"), None])));
            steps.push((100, his("ses_b", true).remove(1)));
            steps.push((110, agrees("ses_b", 1, "record", &json!({"at": after(110)}))));
            for (at, more) in more.into_iter().enumerate() {
                let second = 200 + 60 * u64::try_from(at).expect("a number");
                steps.push(says(second, "ses_b", "record", &format!("rec_{at}"), more));
            }
            for (detail, expected) in ["full", "summary"].into_iter().zip(expected) {
                let mut question = allows("ses_b", "record", &[1]);
                question["body"]["detail"] = detail.into();
                let steps: Vec<_> = steps.iter().cloned().chain([(second, question)]).collect();
                let found = judged_by("no-ends", rules, &steps) == Some("no-was-lost");
                assert_eq!(found, expected, "{name} {detail}");
            }
        }
    }

    /// The name of staff without a login reaches no other call, as with a no.
    #[test]
    fn a_yes_for_less_of_staff_without_a_login_stays_in_its_call() {
        let all = json!({"scope": "all", "days": 100});
        let summary = json!({"scope": "all", "days": 100, "detail": "summary"});
        for has_login in [true, false] {
            let clerk = |call: &str, has_login: bool| {
                let mut begins = begins(call, &[Some("clerk")]);
                begins["body"]["parties"][0]["staff_login"] = has_login.into();
                begins
            };
            let body = json!({"contacts": [], "staff": true});
            let steps = vec![
                (0, asks("PUT", "/v1/people/clerk", &body, &json!({"second_copy": true}))),
                (1, clerk("ses_a", true)),
                says(10, "ses_a", "record", "rec_all", &all),
                (100, clerk("ses_b", has_login)),
                says(200, "ses_b", "record", "rec_less", &summary),
                (400, clerk("ses_c", true)),
            ];
            let question = rests("ses_c", "record", "rec_all", "full");
            assert_eq!(is_found("clerk", &steps, 500, question), has_login, "{has_login}");
        }
    }

    /// It stays with the line in its call, whoever gets that, and limits nobody anywhere else.
    #[test]
    fn a_yes_for_less_of_somebody_else_stays_with_the_line() {
        let all = json!({"scope": "all", "days": 100});
        let summary = json!({"scope": "all", "days": 100, "detail": "summary"});
        let line = json!({"session": "ses_b", "party": 0, "about": "ses_b"});
        let found = json!({"by": "x", "reason": "x", "outcome": "other-person"});
        let shown = |call: &str| his(call, true).remove(1);
        let mut anna = has();
        anna["path"] = "/v1/people/per_anna".into();
        anna["body"]["contacts"] = json!([]);
        let steps = vec![
            (0, json!({"all": "since the first request"})),
            (0, has()),
            (0, anna),
            (1, begins("ses_a", &[Some("per_john")])),
            (1, shown("ses_a")),
            says(10, "ses_a", "record", "rec_all", &all),
            (100, begins("ses_b", &[Some("per_anna")])),
            says(200, "ses_b", "record", "rec_less", &summary),
            (250, asks("POST", "/v1/disputes", &line, &json!({"dispute": "dis_a"}))),
            (260, asks("POST", "/v1/disputes/dis_a/close", &found, &json!({}))),
            (
                270,
                asks(
                    "POST",
                    "/v1/sessions/ses_b/parties/0",
                    &json!({"taken_for": "per_john"}),
                    &json!({}),
                ),
            ),
            (280, shown("ses_b")),
            (400, begins("ses_c", &[Some("per_john")])),
            (400, shown("ses_c")),
        ];
        let mut again = steps.clone();
        again.push(says(420, "ses_b", "record", "rec_more", &json!({"days": 100})));
        for (steps, call, handle, detail, expected) in [
            (&steps, "ses_b", "rec_all", "full", true),
            (&steps, "ses_b", "rec_all", "summary", false),
            (&steps, "ses_b", "rec_less", "summary", true),
            (&steps, "ses_c", "rec_all", "full", false),
            (&again, "ses_b", "rec_more", "full", false),
        ] {
            let question = rests(call, "record", handle, detail);
            let found = is_found("somebody-else", steps, 500, question);
            assert_eq!(found, expected, "{call} {handle} {detail}");
        }
    }

    /// Whoever gets the name later may have a yes for more, which a no would have ended.
    #[test]
    fn a_yes_for_less_of_a_line_without_a_name_that_is_lost_leaves_it_none() {
        for (more, expected) in
            [(json!({"days": 100, "detail": "summary"}), true), (json!({}), false)]
        {
            let mut steps = after_a_yes_for_all(vec![], true);
            steps.extend([
                (410, begins("ses_d", &[None])),
                (411, json!({"copy": "second"})),
                says(420, "ses_d", "record", "rec_less", &more),
                (430, json!({"restore": "second"})),
                (430, json!({"start": ""})),
                (
                    440,
                    asks(
                        "POST",
                        "/v1/sessions/ses_d/parties/0",
                        &json!({"taken_for": "per_john"}),
                        &json!({}),
                    ),
                ),
                (441, his("ses_d", true).remove(1)),
            ]);
            let question = rests("ses_d", "record", "rec_all", "summary");
            assert_eq!(is_found("nameless", &steps, 500, question), expected, "{more}");
        }
    }

    /// The line has the name of Anna, who has no yes for more, when it says yes to less. A restore takes
    /// that away, staff find that it was somebody else, and then John gets the line, who has one.
    #[test]
    fn a_lost_yes_for_less_stays_with_its_line_also_if_it_had_a_name() {
        let summary = json!({"days": 100, "detail": "summary"});
        let line = json!({"session": "ses_d", "party": 0});
        let found =
            json!({"by": "x", "reason": "x", "outcome": "other-person", "calls": ["ses_d"]});
        let opened = json!({"dispute": "dis_d", "second_copy": true});
        let is_done = json!({"second_copy": true});
        let mut anna = has();
        anna["path"] = "/v1/people/per_anna".into();
        anna["body"]["contacts"] = json!([]);
        for (name, less, later, expected) in [
            ("nothing-said", None, None, [false, false]),
            ("less", Some(&summary), None, [true, true]),
            ("more-since", Some(&summary), Some("rec_since"), [false, false]),
            // That is not for less than what John said.
            ("as-much", Some(&json!({"days": 300})), None, [false, false]),
        ] {
            let mut steps = after_a_yes_for_all(vec![(5, anna.clone())], true);
            steps.push((410, begins("ses_d", &[Some("per_anna")])));
            steps.push((412, json!({"copy": "second"})));
            steps.extend(less.map(|less| says(420, "ses_d", "record", "rec_less", less)));
            steps.extend([(430, json!({"restore": "second"})), (430, json!({"start": ""}))]);
            steps.push((431, asks("POST", "/v1/disputes", &line, &opened)));
            steps.push((432, asks("POST", "/v1/disputes/dis_d/close", &found, &is_done)));
            let john = json!({"taken_for": "per_john"});
            let path = "/v1/sessions/ses_d/parties/0";
            steps.push((440, asks("POST", path, &john, &json!({"party": 0}))));
            steps.push((441, his("ses_d", true).remove(1)));
            let all = json!({"days": 100});
            steps.extend(later.map(|later| says(470, "ses_d", "record", later, &all)));
            for (detail, expected) in ["full", "summary"].into_iter().zip(expected) {
                let question = rests("ses_d", "record", later.unwrap_or("rec_all"), detail);
                let found = is_found("less-of-anna", &steps, 500, question);
                assert_eq!(found, expected, "{name} {detail}");
            }
        }
    }

    /// Only the copy knows that it is John, and he has a yes for more there.
    #[test]
    fn a_lost_yes_for_less_is_compared_with_the_person_whom_the_copy_has() {
        let path = "/v1/sessions/ses_d/parties/0";
        let filed = json!({"party": 0, "second_copy": true});
        let mut names = asks("POST", path, &json!({"taken_for": "per_john"}), &filed);
        (names["is_refused"], names["word"]) = (true.into(), "unknown-person".into());
        let mut steps = after_a_yes_for_all(vec![], true);
        steps.push((410, begins("ses_d", &[None])));
        steps.push(says(411, "ses_d", "record", "rec_first", &json!({"days": 13})));
        steps.push((412, json!({"copy": "second"})));
        steps.push((415, names));
        steps.push(says(420, "ses_d", "record", "rec_more", &json!({"days": 45})));
        steps.extend([(430, json!({"restore": "second"})), (430, json!({"start": ""}))]);
        let question = rests("ses_d", "record", "rec_first", "full");
        assert!(is_found("for-more-of-john", &steps, 500, question));
    }

    /// The server does not know the name that somebody gives the line, and the copy knows it. With a name it
    /// is clear that the later yes was for more, so the first one goes on.
    #[test]
    fn a_later_yes_for_more_is_for_less_than_nothing_if_the_line_has_a_name() {
        for is_named in [true, false] {
            let mut names = asks(
                "POST",
                "/v1/sessions/ses_d/parties/0",
                &json!({"taken_for": "per_john"}),
                &json!({"party": 0, "second_copy": true}),
            );
            (names["is_refused"], names["word"]) = (true.into(), "unknown-person".into());
            let mut steps = after_a_yes_for_all(vec![], true);
            steps.push((410, begins("ses_d", &[None])));
            steps.push(says(411, "ses_d", "record", "rec_first", &json!({"days": 13})));
            steps.push((412, json!({"copy": "second"})));
            steps.extend(is_named.then_some((415, names)));
            // John said yes for 100 days in another call, so this is not for less than that.
            steps.push(says(420, "ses_d", "record", "rec_more", &json!({"days": 200})));
            steps.extend([(430, json!({"restore": "second"})), (430, json!({"start": ""}))]);
            let question = rests("ses_d", "record", "rec_first", "full");
            assert_eq!(is_found("for-more", &steps, 500, question), !is_named, "{is_named}");
        }
    }

    /// The line of a dispute had no name when it was opened. Staff find in another call too that it was
    /// somebody else, so an erasure does not name that one.
    #[test]
    fn a_close_takes_off_whom_the_dispute_is_about_by_the_word_of_the_server() {
        for (is_known, expected) in [(true, None), (false, Some("no-was-lost"))] {
            let person = if is_known { json!("per_john") } else { Value::Null };
            let close = json!({
                "by": "x", "reason": "x", "outcome": "other-person", "calls": ["ses_b"],
            });
            let whose = json!({"session": "ses_a", "party": 0});
            let opened = json!({"dispute": "dis_a", "second_copy": true});
            let erased = json!({"second_copy": true, "calls": []});
            let steps = [
                json!({"all": "since the first request"}),
                has(),
                begins("ses_a", &[None]),
                asks("POST", "/v1/disputes", &whose, &opened),
                begins("ses_b", &[Some("per_john")]),
                asks("GET", "/v1/disputes/dis_a", &Value::Null, &json!({"person": person})),
                asks("POST", "/v1/disputes/dis_a/close", &close, &json!({"second_copy": true})),
                asks("DELETE", "/v1/people/per_john", &Value::Null, &erased),
                has(),
            ];
            let code = judged("whose-dispute", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, expected, "{is_known}");
        }
    }

    /// Somebody who is off file joins a call. That puts it in doubt, if the server has it.
    #[test]
    fn a_name_for_a_call_that_the_server_lacks_puts_nothing_in_doubt() {
        let john = json!({"kind": "human", "taken_for": "per_john"});
        for (is_unknown, expected) in [(true, None), (false, Some("no-was-lost"))] {
            let mut joins = asks("POST", "/v1/sessions/ses_a/parties", &john, &json!({}));
            (joins["is_unknown"], joins["is_refused"]) = (is_unknown.into(), true.into());
            let body = json!({"purpose": "call-data", "session": "ses_a"});
            let basis = json!([{"name": "fraud", "lawful_basis": "legitimate_interests"}]);
            let answer = json!({"allow": false, "other_basis": basis});
            let steps = [
                begins("ses_a", &[None]),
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
                release(1),
                joins,
                asks("POST", "/v1/decisions", &body, &answer),
            ];
            let code = judged("lacks-call", &steps.iter().collect::<Vec<_>>());
            assert_eq!(code, expected, "{is_unknown}");
        }
    }

    /// A name that is refused with `ask-again` goes onto its line when the person is on file again. So who
    /// says no there for all calls after that says it for each of them, whatever the answer says of it.
    #[test]
    fn a_no_of_a_line_whose_name_was_refused_is_for_all_calls_once_they_are_back() {
        let named = |is_refused: bool| {
            let john = json!({"taken_for": "per_john"});
            let mut named =
                asks("POST", "/v1/sessions/ses_a/parties/0", &john, &json!({"party": 0}));
            named["is_refused"] = is_refused.into();
            named
        };
        for (name, is_refused, is_again, reached, expected) in [
            ("refused", true, false, "conversation", true),
            ("taken", false, false, "person", true),
            ("named again", true, true, "conversation", true),
            ("the answer says it", true, false, "person", true),
        ] {
            let mut steps = vec![
                (0, json!({"all": "since the first request"})),
                (0, has()),
                (1, begins("ses_a", &[None])),
                (2, named(is_refused)),
                (3, asks("PUT", "/v1/people/per_john", &json!({}), &json!({"ask_again": true}))),
            ];
            steps.extend(is_again.then(|| (4, named(false))));
            steps.extend(his("ses_b", true).into_iter().map(|step| (10, step)));
            steps.push(says(20, "ses_b", "record", "rec_yes", &json!({})));
            steps.push((40, takes_back(&json!({"second_copy": true, "reached": reached}))));
            let question = rests("ses_b", "record", "rec_yes", "full");
            assert_eq!(is_found("refused-name", &steps, 500, question), expected, "{name}");
        }
    }

    /// The answer about a new call says that somebody in it is off file, and not who. With two names
    /// it can be the other one.
    #[test]
    fn a_new_call_with_two_names_says_of_nobody_that_they_are_off_file() {
        for (names, expected) in
            [(&[Some("per_john")][..], false), (&[Some("per_john"), Some("per_jane")], true)]
        {
            let mut first = begins("ses_a", names);
            first["answer"]["ask_again"] = true.into();
            let mut steps =
                vec![(0, json!({"all": "since the first request"})), (0, has()), (1, first)];
            steps.extend(his("ses_b", true).into_iter().map(|step| (10, step)));
            steps.push(says(20, "ses_b", "record", "rec_yes", &json!({})));
            steps.push((40, takes_back(&json!({"second_copy": true}))));
            let question = rests("ses_b", "record", "rec_yes", "full");
            assert_eq!(is_found("two-names", &steps, 500, question), expected, "{names:?}");
        }
    }

    /// The line has two yeses to all of it, and a restore takes the later one. That ended nothing, if
    /// it was not for less than the first one. Without a name nobody can tell.
    #[test]
    fn a_later_yes_for_no_less_that_is_lost_leaves_the_first_one_once_the_line_has_a_name() {
        let john = json!({"taken_for": "per_john"});
        for (days, has_name, has_more, expected) in [
            (60, true, false, false),
            (60, false, false, true),
            (30, true, false, true),
            // John said yes to all of it for longer in another call.
            (60, true, true, true),
        ] {
            let named = asks("POST", "/v1/sessions/ses_d/parties/0", &john, &json!({}));
            let mut steps = vec![
                (0, json!({"all": "since the first request"})),
                (0, has()),
                (1, begins("ses_d", &[None])),
                says(10, "ses_d", "record", "rec_first", &json!({"days": 59})),
                (11, json!({"copy": "second"})),
                says(20, "ses_d", "record", "rec_later", &json!({"days": days})),
                (30, json!({"restore": "second"})),
                (30, json!({"start": ""})),
            ];
            if has_more {
                let all = json!({"scope": "all", "days": 100});
                steps.insert(2, says(2, "ses_a", "record", "rec_all", &all));
                steps.splice(2..2, his("ses_a", true).into_iter().map(|step| (1, step)));
            }
            steps.extend(has_name.then_some((40, named)));
            let question = rests("ses_d", "record", "rec_first", "full");
            let found = is_found("nameless-again", &steps, 500, question);
            assert_eq!(found, expected, "{days} {has_name} {has_more}");
        }
    }

    /// The call began one second before the one in which John said a summary for all calls.
    #[test]
    fn a_yes_for_less_says_nothing_of_a_call_that_is_a_second_older() {
        let summary = json!({"scope": "all", "days": 100, "detail": "summary"});
        for (call, expected) in [("ses_c", false), ("ses_d", true), ("ses_e", true)] {
            let mut steps = after_a_yes_for_all(Vec::new(), true);
            steps.retain(|(second, _)| *second < 100);
            for (second, call) in [(200, "ses_c"), (201, "ses_d"), (202, "ses_e")] {
                steps.extend(his(call, true).into_iter().map(|step| (second, step)));
            }
            steps.push(says(220, "ses_d", "record", "rec_less", &summary));
            for (purpose, handle) in [("record", "rec_all"), ("transcribe", "rec_text")] {
                let question = rests(call, purpose, handle, "full");
                let name = format!("older-{call}-{purpose}");
                assert_eq!(is_found(&name, &steps, 500, question), expected, "{call} {purpose}");
            }
        }
    }

    /// John said a summary, then all of it, then a summary again, and that one is lost. What he said
    /// first is no more than that, so it goes on, unless the last one was for this call.
    #[test]
    fn a_yes_that_is_for_no_more_than_the_lost_one_goes_on() {
        let summary = |scope: &str| json!({"scope": scope, "days": 100, "detail": "summary"});
        for (scope, handle, expected) in
            [("all", "rec_first", false), ("all", "rec_full", true), ("this", "rec_first", true)]
        {
            let steps = after_a_yes_for_all(
                vec![
                    says(160, "ses_b", "record", "rec_first", &summary("all")),
                    says(180, "ses_b", "record", "rec_full", &json!({"scope": "all", "days": 100})),
                    (190, json!({"copy": "second"})),
                    says(220, "ses_b", "record", "rec_last", &summary(scope)),
                    (230, json!({"restore": "second"})),
                    (230, json!({"start": ""})),
                ],
                true,
            );
            let question = rests("ses_b", "record", handle, "summary");
            assert_eq!(is_found("no-more", &steps, 500, question), expected, "{scope} {handle}");
        }
    }

    /// The transcript is for no more than the last yes to the recording, whether that counts or not.
    #[test]
    fn a_yes_for_less_to_a_source_holds_for_what_is_made_from_it() {
        for (less, second, expected) in [
            (json!({"scope": "all", "days": 100}), 500, [false, false]),
            (json!({"scope": "all", "days": 100, "detail": "summary"}), 500, [true, false]),
            (json!({"scope": "all", "days": 1}), 2 * DAY, [true, true]),
        ] {
            for is_shown in [true, false] {
                let more = vec![says(200, "ses_b", "record", "rec_less", &less)];
                let steps = after_a_yes_for_all(more, is_shown);
                for (detail, expected) in ["full", "summary"].into_iter().zip(expected) {
                    let question = rests("ses_c", "transcribe", "rec_text", detail);
                    let found = is_found("source", &steps, second, question);
                    assert_eq!(found, expected, "{less} {is_shown} {detail}");
                }
            }
        }
    }

    #[test]
    fn an_interval_ends_with_a_yes_for_less() {
        let summary = json!({"scope": "this", "days": 100, "detail": "summary"});
        let less = says(200, "ses_b", "record", "rec_less", &summary);
        let lost = [(210, json!({"restore": "first"})), (210, json!({"start": ""}))];
        let more = says(300, "ses_b", "record", "rec_more", &json!({"days": 100}));
        let kept = vec![less.clone(), more.clone()];
        let gone: Vec<_> = [less].into_iter().chain(lost).chain([more]).collect();
        for (name, steps, from, until, expected) in [
            ("before", &kept, 100, Some(200), [false, false]),
            ("beside", &kept, 100, Some(250), [true, false]),
            ("after", &kept, 300, None, [false, false]),
            ("before the lost one", &gone, 100, Some(200), [false, false]),
            ("beside the lost one", &gone, 100, Some(250), [true, true]),
            ("after the lost one", &gone, 300, None, [false, false]),
        ] {
            let steps = after_a_yes_for_all(steps.clone(), true);
            for (detail, expected) in ["full", "summary"].into_iter().zip(expected) {
                let body = json!({"purpose": "record", "detail": detail});
                let one = json!({"from": after(from), "until": until.map(after)});
                let answer = json!({"now": after(500), "intervals": [one]});
                let question = asks("POST", "/v1/sessions/ses_b/agreed", &body, &answer);
                let found = is_found("interval", &steps, 500, question);
                assert_eq!(found, expected, "{name} {detail}");
            }
        }
    }

    /// John says no in a new call, by a clock that puts it four seconds before that call, and says it
    /// once more while the clock of the server is behind. It counts from the begin of the new call.
    #[test]
    fn a_no_that_is_said_again_by_a_clock_behind_counts_from_its_call() {
        let (second, mut no) = says(296, "ses_d", "record", "rec_no", &json!({"scope": "all"}));
        no["body"]["answers"]["record"] = false.into();
        no["answer"]["reached"] = "person".into();
        let mut again = takes_back(&json!({"done": true, "reached": "person"}));
        again["body"]["session"] = "ses_b".into();
        let mut steps = after_a_yes_for_all(Vec::new(), true);
        steps.retain(|(after, _)| *after < 400);
        steps.extend(his("ses_d", true).into_iter().map(|step| (second + 4, step)));
        steps.extend([(second + 5, no), (30, again)]);
        for (until, expected) in [(300, false), (310, true)] {
            let one = json!({"from": after(100), "until": after(until)});
            let answer = json!({"now": after(500), "intervals": [one]});
            let body = json!({"purpose": "record"});
            let question = asks("POST", "/v1/sessions/ses_b/agreed", &body, &answer);
            assert_eq!(is_found("by-a-clock-behind", &steps, 500, question), expected, "{until}");
        }
    }

    /// The clock of the switchboard is nine seconds ahead. John says a summary, and a second later all
    /// of it. That one piece between them is let pass, and no other one.
    #[test]
    fn only_the_piece_between_two_clocks_is_known() {
        let at = |second: u64, handle: &str, detail: &str| {
            let more = json!({"scope": "this", "days": 100, "detail": detail});
            (second, says(second + 9, "ses_b", "record", handle, &more).1)
        };
        let steps = vec![at(200, "rec_less", "summary"), at(201, "rec_more", "full")];
        let steps = after_a_yes_for_all(steps, true);
        for (pieces, expected) in [
            (&[(109, Some(200)), (210, None)][..], false),
            (&[(109, Some(200)), (201, Some(209)), (210, None)], false),
            (&[(109, Some(200)), (205, Some(209)), (210, None)], true),
            (&[(109, Some(200)), (201, None)], true),
            (&[(109, Some(209)), (210, None)], true),
        ] {
            let piece = |(from, until): &(u64, Option<u64>)| json!({"from": after(*from), "until": until.map(after)});
            let intervals: Vec<_> = pieces.iter().map(piece).collect();
            let answer = json!({"now": after(500), "intervals": intervals});
            let body = json!({"purpose": "record"});
            let question = asks("POST", "/v1/sessions/ses_b/agreed", &body, &answer);
            assert_eq!(is_found("clocks", &steps, 500, question), expected, "{pieces:?}");
        }
    }

    /// The yes to the recording is over, or is for a summary only. That to what is made from it is not,
    /// and what was agreed to since is something else.
    #[test]
    fn a_yes_that_is_for_more_than_its_source_is_found() {
        for (name, source, code) in [
            ("both", json!({"at": after(10), "days": 100}), None),
            ("over", json!({"at": after(10), "days": 1}), Some("no-was-lost")),
            (
                "short",
                json!({"at": after(10), "days": 100, "detail": "summary"}),
                Some("no-was-lost"),
            ),
        ] {
            let steps = [
                (0, begins("ses_a", &[None])),
                (10, agrees("ses_a", 0, "record", &source)),
                (20, agrees("ses_a", 0, "transcribe", &json!({}))),
                (2 * DAY, agrees("ses_a", 0, "train", &json!({}))),
                (2 * DAY + 10, allows("ses_a", "transcribe", &[0])),
            ];
            assert_eq!(judged_by(name, rules_with_a_source, &steps), code, "{name}");
        }
    }
}
