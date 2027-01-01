// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The release of a server that took acts while it was closed, when the stop log has other ones.
//!
//! Nobody can tell from the acts who was meant after an erasure, or who is on a line that both name.
//! So nothing is guessed, and no order or time is asked for. A person whom one side erased, and of whom
//! the other one has any act, is taken off file, and each no of theirs waits for them in a mark. A call
//! with such a person, or with a line of which both say who it is, is in doubt for good.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use rusqlite::{OptionalExtension as _, Row, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::names::{less_in, noes_in};
use super::{Store, person_code};
use crate::Error;
use crate::clock::to_text;
use crate::crypto::{StoreKeys, base64url, random_name, unseal};
use crate::error::Refusal;
use crate::model::{
    About, Act, AnswerWord, Found, Hearings, HoldWord, Mark, NO_MS, TheirCall, TheirNo, word,
};
use crate::place::Place;
use crate::stop_log::Line;

/// An act with its name.
pub(super) struct Named {
    pub(super) name: String,
    /// Its place in the journal in which it was filed first, if it says it.
    pub(super) filed: Option<Place>,
    pub(super) act: Act,
    pub(super) sealed: Vec<u8>,
}

/// An act to file. What is `sealed` already keeps its name, and one that had to be written anew says
/// what its `first` one was.
pub(super) struct ToFile {
    pub(super) act: Act,
    pub(super) sealed: Option<Vec<u8>>,
    pub(super) first: Option<First>,
}

/// What an act keeps when it is filed again: its name, and its place in the journal in which it was
/// filed first. An act of before format 5 has no place.
pub(super) struct First {
    pub(super) name: String,
    pub(super) filed: Option<Place>,
}

impl From<Act> for ToFile {
    fn from(act: Act) -> Self {
        Self { act, sealed: None, first: None }
    }
}

/// The name of an act: the hash of its first sealed form. Each sealing takes new random bytes, so no
/// two acts have the same one, and it stays when the act is blank.
pub(super) fn name_of(keys: &StoreKeys, line: &Line) -> String {
    let first = line.act.as_ref().and_then(|act| added(keys, act).first);
    first.unwrap_or_else(|| base64url(&line.hash))
}

/// The place in the journal in which a sealed act was filed first. One of before format 5 has none.
pub(super) fn filed_of(keys: &StoreKeys, act: &[u8]) -> Option<Place> {
    added(keys, act).filed
}

/// What the store adds to an act when it seals it.
#[derive(Default, Deserialize)]
struct Added {
    first: Option<String>,
    filed: Option<Place>,
}

fn added(keys: &StoreKeys, act: &[u8]) -> Added {
    let text = unseal(&keys.fields, "stop", act).ok();
    text.and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
}

/// What staff have to know before a release that finds two stories.
#[derive(Debug, Default, Clone, PartialEq, Eq, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stories {
    /// The calls in which nobody can say yes any more. Those with data here are put on hold.
    calls: usize,
    /// Who goes off file.
    off_file: usize,
    /// Those of them with a call on hold or an open dispute.
    held: usize,
    /// Who stays on file and is asked again.
    asked_again: usize,
}

/// What a release has to do.
#[derive(Default)]
pub(super) struct Merge {
    /// What only the stop log has, as far as it is done.
    pub(super) acts: Vec<ToFile>,
    /// The codes of those who go off file.
    pub(super) torn: BTreeSet<String>,
    pub(super) calls: BTreeSet<String>,
    pub(super) marks: BTreeMap<String, Mark>,
    /// The holds and open disputes that are not taken over, as their call was deleted.
    pub(super) left_out: Vec<Value>,
    /// The calls of each of these whom the stop log erased, by their code. This copy can lack the call,
    /// or the name on its line.
    pub(super) erased: HashMap<String, Vec<TheirCall>>,
    /// What each of these said no to, by the acts that only the stop log has. Another copy can have a call
    /// that neither side has.
    pub(super) noes: HashMap<String, Vec<TheirNo>>,
    /// The same for each yes for less.
    pub(super) less: HashMap<String, Vec<Act>>,
}

type Spot = (String, usize);
/// Noes and yeses for less, by the code of the person.
type SaidBy = (HashMap<String, Vec<TheirNo>>, HashMap<String, Vec<Act>>);

/// What an act says about a line.
#[derive(PartialEq, Eq)]
enum Says {
    /// Something, and not who is there.
    Nothing,
    /// The name, as a code.
    Name(String),
    /// The name that it had already.
    Again(String),
    /// Who is there, or that it is not this one.
    Who(Option<String>),
}

impl Says {
    const fn name(&self) -> Option<&String> {
        if let Self::Name(name) | Self::Again(name) = self { Some(name) } else { None }
    }
}

/// All acts, and what a restore cannot have changed about them.
struct Sides<'a> {
    keys: &'a StoreKeys,
    common: &'a [Act],
    here: Vec<&'a Act>,
    there: Vec<&'a Act>,
    /// For each contact its person, as a code, and its number.
    contacts: HashMap<String, (String, String)>,
    /// How many lines each call can have.
    places: HashMap<String, usize>,
}

impl Sides<'_> {
    fn all(&self) -> impl Iterator<Item = &Act> {
        self.common.iter().chain(self.here.iter().copied()).chain(self.there.iter().copied())
    }

    fn code(&self, person: &str) -> String {
        person_code(self.keys, person)
    }

    /// The persons whom it is about, as codes. `erased` are those whom the other side erased: a STOP of
    /// a contact that nobody can be found for can be of each of them.
    fn persons(&self, act: &Act, erased: &BTreeSet<String>) -> BTreeSet<String> {
        let one = match act {
            Act::Erase { person, .. } | Act::DisputeClosed { person: Some(person), .. } => {
                Some(person.clone())
            }
            Act::ContactEnded { id, .. } => self.contacts.get(id).map(|(code, _)| code.clone()),
            Act::ContactStopped { id, person: None } => match self.contacts.get(id) {
                Some((code, _)) => Some(code.clone()),
                None => return erased.clone(),
            },
            _ => act.person().map(|person| self.code(person)),
        };
        one.into_iter().collect()
    }

    fn lines(&self, act: &Act) -> Vec<(Spot, Says)> {
        let one = |session: &str, party: usize, says| vec![((session.to_owned(), party), says)];
        match act {
            Act::Joined { session, party, .. } => one(session, *party, Says::Who(None)),
            Act::TakenFor { session, party, person, again } => {
                let says = if *again { Says::Again } else { Says::Name };
                one(session, *party, says(self.code(person)))
            }
            Act::Mark { person, mark } if mark.name_only => {
                mark.lines.iter().map(|line| (line.clone(), Says::Name(person.clone()))).collect()
            }
            Act::Left { session, party, .. }
            | Act::Child { session, party }
            | Act::Dispute { session: Some(session), party, .. } => {
                one(session, *party, Says::Nothing)
            }
            Act::No { about, .. } | Act::Objection { about, .. } | Act::CutDown { about, .. } => {
                match about {
                    About::Participant { session, party } => one(session, *party, Says::Nothing),
                    About::Person { .. } => Vec::new(),
                }
            }
            Act::DisputeClosed { outcome: Found::OtherPerson, calls, person, lines, .. } => {
                let says = || Says::Who(person.clone());
                match lines {
                    Some(lines) => lines.iter().map(|line| (line.clone(), says())).collect(),
                    None => calls
                        .iter()
                        .flat_map(|call| {
                            let count = self.places.get(call).copied().unwrap_or_default();
                            (0..count).map(|place| ((call.clone(), place), says()))
                        })
                        .collect(),
                }
            }
            Act::Erase { person, lines, calls, .. } => {
                let of_calls = calls.iter().flat_map(|TheirCall { session, lines, .. }| {
                    lines.iter().map(|line| (session.clone(), *line))
                });
                let all = lines.iter().cloned().chain(of_calls);
                all.map(|line| (line, Says::Who(Some(person.clone())))).collect()
            }
            _ => Vec::new(),
        }
    }

    fn erased(acts: &[&Act]) -> BTreeSet<String> {
        let codes = acts.iter().filter_map(|act| match act {
            Act::Erase { person, .. } => Some(person.clone()),
            _ => None,
        });
        codes.collect()
    }

    /// Whom one side erased, while the other one has something about them.
    fn torn(&self) -> BTreeSet<String> {
        let (here, there) = (Self::erased(&self.here), Self::erased(&self.there));
        let about = |acts: &[&Act], erased: &BTreeSet<String>| -> BTreeSet<String> {
            acts.iter()
                .flat_map(|act| self.persons(act, erased))
                .filter(|code| erased.contains(code))
                .collect()
        };
        let mut torn = about(&self.here, &there);
        torn.extend(about(&self.there, &here));
        torn
    }

    /// The name that each line has by what both have.
    fn names(&self) -> HashMap<Spot, String> {
        let mut names: HashMap<Spot, String> = HashMap::new();
        for act in self.common {
            if let Act::Erase { person, .. } = act {
                names.retain(|_, name| name != person);
            }
            for (line, says) in self.lines(act) {
                match says {
                    // A call can begin with a name, and no act says that.
                    Says::Nothing | Says::Again(_) => {}
                    Says::Name(name) => _ = names.insert(line, name),
                    Says::Who(_) => _ = names.remove(&line),
                }
            }
        }
        names
    }

    /// The lines of which both sides say something, and one of them who is there.
    fn torn_lines(&self) -> BTreeSet<Spot> {
        let known = self.names();
        let mut sides: [HashMap<Spot, Vec<Says>>; 2] = Default::default();
        for (side, acts) in sides.iter_mut().zip([&self.here, &self.there]) {
            for (line, says) in acts.iter().flat_map(|act| self.lines(act)) {
                side.entry(line).or_default().push(says);
            }
        }
        let [here, there] = &sides;
        let both = here.iter().filter_map(|(line, ours)| Some((line, ours, there.get(line)?)));
        let is_torn = |line: &Spot, ours: &[Says], theirs: &[Says]| {
            let all = || ours.iter().chain(theirs);
            // All of them can say the same name.
            let is_one =
                ours[0].name().is_some_and(|name| all().all(|says| says.name() == Some(name)));
            !is_one
                && all().any(|says| match says {
                    Says::Nothing | Says::Again(_) => false,
                    // What both know already is nothing new.
                    Says::Name(name) => known.get(line) != Some(name),
                    Says::Who(_) => true,
                })
        };
        both.filter(|(line, ours, theirs)| is_torn(line, ours, theirs))
            .map(|(line, ..)| line.clone())
            .collect()
    }
}

impl Mark {
    /// If one of these noes has no time, nobody knows when the last one was said.
    fn says_no_to(&mut self, purpose: &str, heard: Option<&Hearings>) {
        let is_known = self.purposes.iter().any(|one| one == purpose);
        if !is_known {
            self.purposes.push(purpose.to_owned());
        }
        match (self.heard.get_mut(purpose), heard) {
            (Some(all), Some(heard)) => all.add(&heard.to_log()),
            (Some(_), None) => _ = self.heard.remove(purpose),
            (None, Some(heard)) if !is_known => {
                self.heard.insert(purpose.to_owned(), heard.to_log());
            }
            (None, _) => {}
        }
    }

    /// Adds what another mark for the same person says.
    pub(super) fn add(&mut self, other: &Self) {
        self.dispute |= other.dispute;
        self.objection |= other.objection;
        self.stopped |= other.stopped;
        self.unsure |= other.unsure;
        for purpose in &other.purposes {
            self.says_no_to(purpose, other.heard.get(purpose));
        }
        self.purposes.sort_unstable();
        for less in &other.less {
            if !self.less.contains(less) {
                self.less.push(less.clone());
            }
        }
        self.lines.extend(other.lines.iter().cloned());
        self.lines.sort_unstable();
        self.lines.dedup();
        self.name_only &= other.name_only;
    }
}

impl Store {
    /// What the acts of both come to. `there` is what only the stop log has.
    pub(super) fn merge(
        &self,
        common: &[Act],
        here: &[(u64, Act)],
        there: Vec<Named>,
        numbers: &HashMap<u64, u64>,
    ) -> Result<Merge, Error> {
        let mut sides = Sides {
            keys: &self.keys,
            common,
            here: here.iter().map(|(_, act)| act).collect(),
            there: there.iter().map(|one| &one.act).collect(),
            contacts: HashMap::new(),
            places: HashMap::new(),
        };
        self.know(&mut sides)?;
        let mut merge = Merge::default();
        if !here.is_empty() && !there.is_empty() {
            merge.torn = sides.torn();
            let lines = sides.torn_lines();
            self.doubt(&sides, &lines, &mut merge)?;
        }
        let stopped = self.stops_of_numbers(&sides, &merge.torn)?;
        merge.left_out = left_out(here, &there);
        let mut there = there;
        let nameless = self.without_name(here, &mut there, &merge.torn);
        merge.erased = calls_of_erased(&there, &merge.torn);
        (merge.noes, merge.less) = self.said_by_torn(&there, &merge.torn);
        merge.acts = self.to_do(here, there, numbers, (&merge.torn, &nameless));
        merge.acts.extend(stopped.into_iter().map(ToFile::from));
        // The name was heard after this erasure, so it waits all the same.
        let erased: HashSet<String> = merge
            .acts
            .iter()
            .filter_map(|one| match &one.act {
                Act::Erase { person, .. } => Some(person.clone()),
                _ => None,
            })
            .collect();
        let again = here.iter().filter(|(_, act)| match act {
            Act::Mark { person, mark } => mark.name_only && erased.contains(person),
            _ => false,
        });
        merge.acts.extend(again.map(|(_, act)| act.clone().into()));
        Ok(merge)
    }

    /// What each of those who go off file said no to or said for less, by the acts of the stop log. None of
    /// these is done.
    fn said_by_torn(&self, there: &[Named], torn: &BTreeSet<String>) -> SaidBy {
        let (mut all_noes, mut all_less) = SaidBy::default();
        for Named { act, .. } in there {
            let (code, noes, less) = if let Act::Erase { person, noes, less, .. } = act {
                (person.clone(), noes.clone(), less.clone())
            } else if let Some(person) = act.person() {
                let code = person_code(&self.keys, person);
                let less = less_in(act, &code).into_iter().collect();
                (code, noes_in(act.clone()), less)
            } else {
                continue;
            };
            if torn.contains(&code) {
                all_noes.entry(code.clone()).or_default().extend(noes);
                all_less.entry(code).or_default().extend(less);
            }
        }
        (all_noes, all_less)
    }

    /// The contacts and the lines that the database or an act has.
    fn know(&self, sides: &mut Sides<'_>) -> Result<(), Error> {
        let mut contacts = HashMap::new();
        for act in sides.all() {
            if let Act::ContactAdded { id, person, search, .. } = act {
                contacts.insert(id.clone(), (sides.code(person), search.clone()));
            }
        }
        let mut statement = self.db.prepare("SELECT id, person, search FROM contact")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let person: String = row.get(1)?;
            contacts.insert(row.get(0)?, (sides.code(&person), row.get(2)?));
        }
        let mut places: HashMap<String, usize> = HashMap::new();
        for act in sides.all() {
            if let Act::Joined { session, party, .. } = act {
                let count = places.entry(session.clone()).or_default();
                *count = (*count).max(party + 1);
            }
        }
        let mut statement =
            self.db.prepare("SELECT session, max(place) + 1 FROM party GROUP BY session")?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let count = places.entry(row.get(0)?).or_default();
            *count = (*count).max(row.get(1)?);
        }
        (sides.contacts, sides.places) = (contacts, places);
        Ok(())
    }

    /// Which calls are in doubt, and what the marks have to say.
    fn doubt(
        &self,
        sides: &Sides<'_>,
        torn: &BTreeSet<Spot>,
        merge: &mut Merge,
    ) -> Result<(), Error> {
        // Everybody whom a line had, and all lines that somebody had.
        let mut had: BTreeSet<(Spot, String)> = BTreeSet::new();
        for act in sides.all() {
            for (line, says) in sides.lines(act) {
                if let Says::Name(name) | Says::Who(Some(name)) = says {
                    had.insert((line, name));
                }
            }
        }
        let sql = "SELECT session, place, person FROM party WHERE person IS NOT NULL";
        let mut statement = self.db.prepare(sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let person: String = row.get(2)?;
            had.insert(((row.get(0)?, row.get(1)?), sides.code(&person)));
        }
        let is_torn = |line: &Spot, name: &String| torn.contains(line) || merge.torn.contains(name);
        had.retain(|(line, name)| is_torn(line, name));
        let calls =
            torn.iter().chain(had.iter().map(|(line, _)| line)).map(|(call, _)| call.clone());
        merge.calls = calls.collect();
        let mut lines: HashMap<&Spot, BTreeSet<&String>> = HashMap::new();
        for (line, name) in &had {
            lines.entry(line).or_default().insert(name);
        }
        let mut marks: BTreeMap<String, Mark> = BTreeMap::new();
        for code in merge.torn.iter().chain(had.iter().map(|(_, name)| name)) {
            marks.entry(code.clone()).or_default();
        }
        let closed: HashSet<&String> = sides
            .all()
            .filter_map(|act| if let Act::DisputeClosed { id, .. } = act { Some(id) } else { None })
            .collect();
        for act in sides.all() {
            let mut codes = sides.persons(act, &merge.torn);
            for (line, _) in sides.lines(act) {
                codes.extend(lines.get(&line).into_iter().flatten().map(|code| (*code).clone()));
            }
            if let Act::FromNumber { search, .. } = act {
                let theirs = sides.contacts.values().filter(|(_, number)| number == search);
                codes.extend(theirs.map(|(code, _)| code.clone()));
            }
            for code in codes {
                let Some(mark) = marks.get_mut(&code) else { continue };
                match act {
                    Act::No { purpose, heard, .. } | Act::CutDown { purpose, heard, .. } => {
                        mark.says_no_to(purpose, heard.as_ref());
                    }
                    Act::Erase { noes, objects, unsure, .. } => {
                        for no in noes {
                            mark.says_no_to(&no.what.purpose, no.heard.as_ref());
                        }
                        mark.objection |= *objects;
                        mark.unsure |= *unsure;
                    }
                    Act::Dispute { id, refused, heard, .. } => {
                        mark.dispute |= !closed.contains(id);
                        for no in refused {
                            mark.says_no_to(&no.purpose, heard.as_ref());
                        }
                    }
                    Act::FromNumber { no: true, .. } => mark.dispute = true,
                    Act::FromNumber { no: false, .. } | Act::ContactStopped { .. } => {
                        mark.stopped |= merge.torn.contains(&code);
                    }
                    Act::Objection { .. } => mark.objection = true,
                    _ => {}
                }
            }
        }
        self.add_known(sides, (&had, &closed), &merge.torn, &mut marks)?;
        merge.marks = marks;
        Ok(())
    }

    /// Adds to the marks what the database has. It can be from before the first act.
    fn add_known(
        &self,
        sides: &Sides<'_>,
        (had, closed): (&BTreeSet<(Spot, String)>, &HashSet<&String>),
        torn: &BTreeSet<String>,
        marks: &mut BTreeMap<String, Mark>,
    ) -> Result<(), Error> {
        type Add<'a> = &'a dyn Fn(&mut Mark, &str, &Row<'_>) -> Result<(), Error>;
        let mut see = |sql: &str, add: Add<'_>| -> Result<(), Error> {
            let mut statement = self.db.prepare(sql)?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                let person: Option<String> = row.get(0)?;
                let line: (Option<String>, Option<usize>) = (row.get(1)?, row.get(2)?);
                let mut codes: BTreeSet<String> = person.iter().map(|id| sides.code(id)).collect();
                if let (Some(call), Some(place)) = line {
                    let line = (call, place);
                    codes.extend(
                        had.iter().filter(|(one, _)| *one == line).map(|(_, code)| code.clone()),
                    );
                }
                for code in codes {
                    if let Some(mark) = marks.get_mut(&code) {
                        add(mark, &code, row)?;
                    }
                }
            }
            Ok(())
        };
        // The noes first: a yes only says what was asked, and takes the time of no no away.
        let sql = "SELECT r.person, r.session, r.party, r.purpose, r.heard,
                coalesce(e.body ->> '$.record.answer' = 'given', 0) AS yes
            FROM record r JOIN event e USING (seq) ORDER BY yes";
        see(sql, &|mark, _, row| {
            let (purpose, heard): (String, Option<String>) = (row.get(3)?, row.get(4)?);
            if !row.get::<_, bool>(5)? {
                let heard = heard.and_then(|heard| serde_json::from_str(&heard).ok());
                mark.says_no_to(&purpose, heard.as_ref());
            } else if !mark.purposes.contains(&purpose) {
                mark.purposes.push(purpose);
            }
            Ok(())
        })?;
        // A copy can have one open that staff closed since.
        let sql = "SELECT person, session, party, id FROM dispute WHERE closed IS NULL";
        see(sql, &|mark, _, row| {
            mark.dispute |= !closed.contains(&row.get::<_, String>(3)?);
            Ok(())
        })?;
        see("SELECT person, session, party FROM objection", &|mark, _, _| {
            mark.objection = true;
            Ok(())
        })?;
        see("SELECT person, NULL, NULL FROM contact WHERE stopped", &|mark, code, _| {
            mark.stopped |= torn.contains(code);
            Ok(())
        })
    }

    /// A STOP counts for its number, and a NO to a closed server for each person with it. A contact
    /// with this number can be there on the other side alone.
    fn stops_of_numbers(
        &self,
        sides: &Sides<'_>,
        torn: &BTreeSet<String>,
    ) -> Result<Vec<Act>, Error> {
        let (mut stopped, mut refused) = (BTreeSet::new(), BTreeMap::new());
        let mut done = HashSet::new();
        let here = sides.here.iter().map(|act| (act, true));
        for (act, is_here) in here.chain(sides.there.iter().map(|act| (act, false))) {
            match act {
                // One of the other side is not taken over: nobody knows which came last.
                Act::ContactStarted { id, .. } if is_here => {
                    done.remove(id);
                    if let Some((_, number)) = sides.contacts.get(id) {
                        stopped.remove(number);
                    }
                }
                Act::ContactStopped { id, .. } => {
                    done.insert(id.clone());
                    stopped.extend(sides.contacts.get(id).map(|(_, number)| number.clone()));
                }
                Act::FromNumber { search, no: false, .. } => _ = stopped.insert(search.clone()),
                Act::FromNumber { search, no: true, time } => {
                    // The first one says since when.
                    let first = refused.entry(search.clone()).or_insert(*time);
                    *first = (*time).min(*first);
                }
                _ => {}
            }
        }
        // Whoever was on file here heard it already.
        let has_heard = |id: &str| -> Result<bool, Error> {
            let sql = "SELECT 1 FROM contact WHERE id = ?1";
            Ok(self.db.query_row(sql, [id], |_| Ok(())).optional()?.is_some())
        };
        let mut added: BTreeMap<&String, &String> = BTreeMap::new();
        // When somebody had a number for the last time, and whoever is on file no longer.
        let (mut ended, mut erased) = (HashMap::new(), HashSet::new());
        for act in sides.all() {
            match act {
                Act::ContactAdded { id, person, .. } => {
                    added.insert(id, person);
                    erased.remove(id);
                }
                Act::ContactEnded { id, time } => _ = ended.insert(id, *time),
                Act::Erase { person, .. } => {
                    let theirs = sides.contacts.iter().filter(|(_, (code, _))| code == person);
                    erased.extend(theirs.map(|(id, _)| id));
                }
                _ => {}
            }
        }
        let mut acts = Vec::new();
        let mut asked = HashSet::new();
        for (id, (code, number)) in &sides.contacts {
            if torn.contains(code) || erased.contains(id) {
                continue;
            }
            if stopped.contains(number) && !done.contains(id) {
                let person = added.get(id).map(|person| (*person).clone());
                acts.push(Act::ContactStopped { id: id.clone(), person });
            }
            if let (Some(time), Some(person)) = (refused.get(number), added.get(id))
                // Only what was asked in the last day can have this answer.
                && ended.get(id).is_none_or(|ended| ended.saturating_add(NO_MS) >= *time)
                && !has_heard(id)?
                && asked.insert(code)
            {
                acts.push(Act::Dispute {
                    id: random_name("dis_")?,
                    time: *time,
                    person: Some((*person).clone()),
                    session: None,
                    party: 0,
                    refused: Vec::new(),
                    lines: Vec::new(),
                    heard: None,
                    through: None,
                });
            }
        }
        Ok(acts)
    }

    /// Takes the name off each open dispute of somebody who goes off file, as an erasure does. It still
    /// keeps the recordings that it can be about until staff close it. Returns what these are called.
    fn without_name(
        &self,
        here: &[(u64, Act)],
        there: &mut [Named],
        torn: &BTreeSet<String>,
    ) -> HashSet<String> {
        let acts = here.iter().map(|(_, act)| act).chain(there.iter().map(|one| &one.act));
        let closed: HashSet<String> = acts
            .filter_map(|act| {
                if let Act::DisputeClosed { id, .. } = act { Some(id.clone()) } else { None }
            })
            .collect();
        let mut nameless = HashSet::new();
        for one in there {
            if let Act::Dispute { id, person, refused, .. } = &mut one.act
                && person.as_ref().is_some_and(|id| torn.contains(&person_code(&self.keys, id)))
                && !closed.contains(id)
            {
                *person = None;
                refused.clear();
                nameless.insert(id.clone());
            }
        }
        nameless
    }

    /// What is done of the acts that only the stop log has.
    fn to_do(
        &self,
        here: &[(u64, Act)],
        there: Vec<Named>,
        numbers: &HashMap<u64, u64>,
        (torn, nameless): (&BTreeSet<String>, &HashSet<String>),
    ) -> Vec<ToFile> {
        let is_nameless =
            |act: &Act| matches!(act, Act::Dispute { id, .. } if nameless.contains(id));
        let deleted = deleted(here);
        let is = |found: fn(&Act) -> Option<&String>| -> HashSet<&String> {
            here.iter().filter_map(|(_, act)| found(act)).collect()
        };
        let held = is(|act| match act {
            Act::Hold { session, reason, .. } if *reason != HoldWord::CanBeLost => Some(session),
            _ => None,
        });
        let lost = is(|act| match act {
            Act::Hold { session, reason: HoldWord::CanBeLost, .. } => Some(session),
            _ => None,
        });
        let doubted =
            is(|act| if let Act::InDoubt { session, .. } = act { Some(session) } else { None });
        let contacts: HashMap<&String, String> = there
            .iter()
            .filter_map(|one| match &one.act {
                Act::ContactAdded { id, person, .. } => Some((id, person_code(&self.keys, person))),
                _ => None,
            })
            .collect();
        let is_torn = |act: &Act| match act {
            Act::Erase { person, .. } | Act::DisputeClosed { person: Some(person), .. } => {
                torn.contains(person)
            }
            Act::ContactEnded { id, .. } | Act::ContactStopped { id, .. }
                if contacts.contains_key(id) =>
            {
                torn.contains(&contacts[id])
            }
            _ => act.person().is_some_and(|id| torn.contains(&person_code(&self.keys, id))),
        };
        // Somebody else was on these lines, and nobody gave them the name again. So they do not go off
        // file with the person.
        let is_last_close = |at: usize, act: &Act| {
            let later = there[at + 1..].iter().map(|one| &one.act);
            matches!(act, Act::DisputeClosed { outcome: Found::OtherPerson, .. })
                && !here.iter().map(|(_, act)| act).chain(later).any(|one| {
                    matches!(one, Act::TakenFor { session, party, person, .. }
                        if act.takes_name_from(&person_code(&self.keys, person), (session, *party)))
                })
        };
        let is_done: Vec<bool> = there
            .iter()
            .enumerate()
            .map(|(at, Named { act, .. })| {
                (!is_torn(act) || is_last_close(at, act))
                    && (is_nameless(act)
                        || !act
                            .session()
                            .is_some_and(|call| deleted.contains(call) && act.goes_with(call)))
                    && match act {
                        // A STOP of here can be the later one. Whoever sent START can send it again.
                        Act::ContactStarted { .. } => false,
                        Act::HoldEnded { session, reason: Some(HoldWord::CanBeLost) } => {
                            !lost.contains(session)
                        }
                        Act::HoldEnded { session, .. } => !held.contains(session),
                        Act::StoriesEnded { session } => !doubted.contains(session),
                        _ => true,
                    }
            })
            .collect();
        drop(contacts);
        let mut done = is_done.into_iter();
        let mut acts = there;
        acts.retain(|_| done.next().unwrap_or_default());
        let filed = acts.into_iter().map(|one| {
            if is_nameless(&one.act) {
                let first = Some(First { name: one.name, filed: one.filed });
                return ToFile { act: one.act, sealed: None, first };
            }
            rewritten(one, here, numbers)
        });
        filed.collect()
    }

    /// The acts with which the noes of a mark are said for whoever is put on file with its code.
    pub(crate) fn acts_of_mark(
        &self,
        person: &str,
        mark: &Mark,
        rules: &[String],
        now: u64,
    ) -> Result<Vec<Act>, Error> {
        let about = || About::Person { person: person.to_owned(), session: None };
        let mut acts = Vec::new();
        // With the name come the noes, so it is first. A line that has one by now keeps it.
        let sql = "SELECT EXISTS (SELECT 1 FROM party p JOIN session s ON s.id = p.session
            WHERE p.session = ?1 AND p.place = ?2 AND p.person IS NULL AND NOT s.removed)";
        for (session, party) in &mark.lines {
            if self.db.query_row(sql, params![session, party], |row| row.get(0))? {
                let (session, person) = (session.clone(), person.to_owned());
                acts.push(Act::TakenFor { session, party: *party, person, again: false });
            }
        }
        let rules = if mark.name_only { &[] } else { rules };
        let purposes: BTreeSet<&String> = rules.iter().chain(&mark.purposes).collect();
        let time = self.act_time(now);
        let heard = self.hearing(now, None);
        for purpose in purposes {
            // Whatever was recorded since they said it is no more agreed than what came after this.
            let known = mark.heard.get(purpose);
            let said = known.and_then(|known| known.told().earliest()).filter(|at| *at < time);
            acts.push(Act::No {
                handle: random_name("rec_")?,
                time,
                about: about(),
                purpose: purpose.clone(),
                recipient: None,
                answer: AnswerWord::Withdrawn,
                prompt: None,
                by: "release".to_owned(),
                answer_id: None,
                place: None,
                all: Some(false),
                heard: Some(known.unwrap_or(&heard).clone()),
                said,
            });
        }
        if mark.dispute {
            acts.push(Act::Dispute {
                id: random_name("dis_")?,
                time,
                person: Some(person.to_owned()),
                session: None,
                party: 0,
                refused: Vec::new(),
                lines: Vec::new(),
                heard: None,
                through: None,
            });
        }
        if mark.objection {
            acts.push(Act::Objection { id: random_name("obj_")?, time, about: about() });
        }
        Ok(acts)
    }

    /// The act that keeps a line for somebody who has a mark and is not on file, if it is not kept yet.
    pub(crate) fn line_that_waits(
        &self,
        person: &str,
        session: &str,
        party: usize,
    ) -> Result<Option<Act>, Error> {
        if self.knows(person)? {
            return Ok(None);
        }
        let line = (session.to_owned(), party);
        let is_new = |mark: &Mark| !mark.lines.contains(&line);
        Ok(self.mark_of(person)?.filter(is_new).map(|_| Act::Mark {
            person: person_code(&self.keys, person),
            mark: Mark { lines: vec![line], ..Mark::default() },
        }))
    }

    /// A line for which a closed server heard a name that it does not know. The stop log can have what
    /// they said no to, so the line gets the name when anything here is about them.
    pub(crate) fn name_that_waits(&self, person: &str, session: &str, party: usize) -> Act {
        let lines = vec![(session.to_owned(), party)];
        Act::Mark {
            person: person_code(&self.keys, person),
            mark: Mark { lines, name_only: true, ..Mark::default() },
        }
    }

    /// Two names wait for one line, and the stop log knows both. The line gets none of them, and nobody can
    /// say whose no counts there.
    pub(super) fn doubt_lines_of_two(&self, acts: &mut Vec<Act>, now: u64) {
        let mut names: BTreeMap<Spot, usize> = BTreeMap::new();
        let line = |act: &Act| match act {
            Act::TakenFor { session, party, .. } => Some((session.clone(), *party)),
            _ => None,
        };
        for line in acts.iter().filter_map(line) {
            *names.entry(line).or_default() += 1;
        }
        names.retain(|_, count| *count > 1);
        acts.retain(|act| line(act).is_none_or(|line| !names.contains_key(&line)));
        let held = Some(self.act_time(now));
        acts.extend(names.into_keys().map(|(session, _)| Act::InDoubt { session, held }));
    }

    /// The closed server heard two names for these lines, and the first one is somebody whom the stop log
    /// knows. Nobody can say whose no counts there.
    pub(super) fn lines_with_another(
        &self,
        person: &str,
        mark: &Mark,
        now: u64,
    ) -> Result<Vec<Act>, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM party WHERE session = ?1 AND place = ?2
            AND person IS NOT NULL AND person != ?3)";
        let mut acts = Vec::new();
        for (session, party) in mark.lines.iter().filter(|_| mark.name_only) {
            if self.db.query_row(sql, params![session, party, person], |row| row.get(0))? {
                let held = Some(self.act_time(now));
                acts.push(Act::InDoubt { session: session.clone(), held });
            }
        }
        Ok(acts)
    }

    /// The mark of whoever has this id, if a release could not do for them what they said no to.
    pub(crate) fn mark_of(&self, person: &str) -> Result<Option<Mark>, Error> {
        Ok(self.any_mark_of(person)?.filter(|mark| !mark.name_only))
    }

    /// The same, also if nothing but their name waits.
    pub(crate) fn any_mark_of(&self, person: &str) -> Result<Option<Mark>, Error> {
        let sql = "SELECT words FROM mark WHERE person = ?1";
        let code = person_code(&self.keys, person);
        let words: Option<String> = self.db.query_row(sql, [code], |row| row.get(0)).optional()?;
        let read =
            |words: String| serde_json::from_str(&words).map_err(|e| Error::new(e.to_string()));
        words.map(read).transpose()
    }

    /// The code of this person, if their mark says that there is an open dispute and this is the last one
    /// about all that they said. Another one that is open keeps the word.
    pub(crate) fn mark_without_dispute(
        &self,
        person: &str,
        dispute: &str,
    ) -> Result<Option<String>, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM dispute WHERE person = ?1 AND session IS NULL
            AND closed IS NULL AND id != ?2)";
        if self.db.query_row(sql, [person, dispute], |row| row.get(0))? {
            return Ok(None);
        }
        let mark = self.mark_of(person)?.filter(|mark| mark.dispute);
        Ok(mark.map(|_| person_code(&self.keys, person)))
    }

    /// Whether somebody with a mark is not on file. Until then a number that nobody has can be theirs.
    pub(crate) fn has_waiting(&self, beside: Option<&str>) -> Result<bool, Error> {
        let mut statement =
            self.db.prepare("SELECT person FROM mark WHERE words ->> '$.name_only' IS NULL")?;
        let marks = statement.query_map([], |row| row.get(0))?;
        let mut marks: HashSet<String> = marks.collect::<Result<_, _>>()?;
        if !marks.is_empty() {
            for person in self.persons()? {
                marks.remove(&person_code(&self.keys, &person));
            }
        }
        if let Some(person) = beside {
            marks.remove(&person_code(&self.keys, person));
        }
        Ok(!marks.is_empty())
    }

    /// Whether a STOP came from this number, and no START since. Whoever had it can have it no more.
    pub(crate) fn is_stopped(&self, search: &str) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM contact WHERE search = ?1 AND stopped)";
        Ok(self.db.query_row(sql, [search], |row| row.get(0))?)
    }

    /// Whether anybody has this number.
    pub(crate) fn has_number(&self, search: &str) -> Result<bool, Error> {
        let sql = "SELECT EXISTS (SELECT 1 FROM contact WHERE search = ?1 AND ended IS NULL)";
        Ok(self.db.query_row(sql, [search], |row| row.get(0))?)
    }

    /// What came from numbers and is not done: the number of the act, that of the sender, and
    /// whether it is a NO. The stop log is read once for that, and again when one comes or goes.
    pub(crate) fn numbers_kept(&self) -> Result<Vec<(u64, String, bool)>, Error> {
        if let Some(known) = &*self.kept_numbers.borrow() {
            return Ok(known.clone());
        }
        let mut found = Vec::new();
        self.see_acts(|number, act| {
            if let Act::FromNumber { search, no, .. } = act {
                found.push((number, search, no));
            }
            true
        })?;
        *self.kept_numbers.borrow_mut() = Some(found.clone());
        Ok(found)
    }

    /// How much two stories cost, for whoever has to decide.
    pub(super) fn stories(&self, merge: &Merge) -> Result<Stories, Refusal> {
        let mut stories = Stories {
            calls: merge.calls.len(),
            off_file: merge.torn.len(),
            held: 0,
            asked_again: merge.marks.len() - merge.torn.len(),
        };
        for person in self.persons()? {
            if merge.torn.contains(&person_code(&self.keys, &person))
                && self.hold_of(&person)?.is_some()
            {
                stories.held += 1;
            }
        }
        Ok(stories)
    }

    /// The erasure that takes somebody off file of whom there are two stories. It blanks each act about
    /// them that is here.
    pub(super) fn erase_torn(
        &self,
        code: &str,
        (objects, unsure): (bool, bool),
        (elsewhere, mut noes, mut less): (Vec<TheirCall>, Vec<TheirNo>, Vec<Act>),
        before: &[ToFile],
    ) -> Result<Act, Error> {
        let (mut blanks, mut lines) = (Vec::new(), Vec::<(String, usize)>::new());
        let mut noes_here = Vec::new();
        self.see_acts(|number, act| {
            if act.person().is_some_and(|person| person_code(&self.keys, person) == code) {
                blanks.push(number);
                if let Act::TakenFor { session, party, .. } = act {
                    lines.push((session, party));
                } else {
                    less.extend(less_in(&act, code));
                    noes_here.extend(noes_in(act));
                }
            } else {
                lines.retain(|(call, line)| !act.takes_name_from(code, (call, *line)));
            }
            true
        })?;
        for no in noes_here {
            if !noes.iter().any(|one| one.what.handle == no.what.handle) {
                noes.push(self.as_known(no)?);
            }
        }
        let person = code.to_owned();
        let is_theirs = |id: &String| person_code(&self.keys, id) == code;
        let id = self.persons()?.into_iter().find(is_theirs);
        let unsure = unsure || self.can_have_objected(id.as_deref().unwrap_or_default(), code)?;
        let mut calls = id.map_or_else(|| Ok(Vec::new()), |id| self.calls_of(&id))?;
        // What is filed before it can say that somebody else was on a line.
        for ToFile { act, .. } in before {
            lines.retain(|(call, line)| !act.takes_name_from(code, (call, *line)));
            for TheirCall { session, lines, .. } in &mut calls {
                lines.retain(|line| !act.takes_name_from(code, (session, *line)));
            }
        }
        calls.retain(|call| !call.lines.is_empty());
        calls.extend(elsewhere);
        Ok(Act::Erase { person, keep: true, blanks, lines, noes, calls, objects, less, unsure })
    }

    /// Everybody whose id is anywhere in the database.
    pub(super) fn persons(&self) -> Result<Vec<String>, Error> {
        let sql = "SELECT id FROM person UNION SELECT person FROM contact
            UNION SELECT person FROM party UNION SELECT person FROM record
            UNION SELECT person FROM objection UNION SELECT person FROM dispute";
        let mut statement = self.db.prepare(sql)?;
        let ids = statement.query_map([], |row| row.get::<_, Option<String>>(0))?;
        Ok(ids.collect::<Result<Vec<_>, _>>()?.into_iter().flatten().collect())
    }
}

fn deleted(here: &[(u64, Act)]) -> HashSet<&str> {
    let calls = here.iter().filter_map(|(_, act)| match act {
        Act::Delete { session, gone: true, .. } => Some(session.as_str()),
        _ => None,
    });
    calls.collect()
}

/// The calls that each erasure of the stop log names, if it is that of somebody who goes off file.
fn calls_of_erased(there: &[Named], torn: &BTreeSet<String>) -> HashMap<String, Vec<TheirCall>> {
    let mut erased: HashMap<String, Vec<TheirCall>> = HashMap::new();
    for one in there {
        let Act::Erase { person, lines, calls, .. } = &one.act else { continue };
        if !torn.contains(person) {
            continue;
        }
        let of_lines = lines.iter().map(|(session, party)| TheirCall {
            session: session.clone(),
            lines: vec![*party],
            recorder: None,
        });
        erased.entry(person.clone()).or_default().extend(calls.iter().cloned().chain(of_lines));
    }
    erased
}

/// An act that lists the numbers of others has other ones here. Everything else is filed as it is.
fn rewritten(one: Named, here: &[(u64, Act)], numbers: &HashMap<u64, u64>) -> ToFile {
    let Named { name, filed, mut act, sealed } = one;
    let theirs: Vec<u64> = match &act {
        // But a hold of now is no part of what was deleted then.
        Act::Delete { session, .. } => here
            .iter()
            .filter(|(_, act)| {
                !matches!(act, Act::Hold { .. } | Act::InDoubt { .. }) && act.goes_with(session)
            })
            .map(|(number, _)| *number)
            .collect(),
        _ => Vec::new(),
    };
    // One that waits for the end of a hold or a dispute has taken nothing away yet. An act that lists
    // others says that the data is gone.
    let has_taken = if let Act::Delete { blanks, gone, .. } = &mut act {
        *gone |= !blanks.is_empty();
        *gone
    } else {
        true
    };
    let (Act::Delete { blanks, .. } | Act::Erase { blanks, .. } | Act::Aged { blanks }) = &mut act
    else {
        return ToFile { act, sealed: Some(sealed), first: None };
    };
    *blanks = blanks.iter().filter_map(|number| numbers.get(number).copied()).collect();
    if has_taken {
        blanks.extend(theirs);
    }
    ToFile { act, sealed: None, first: Some(First { name, filed }) }
}

/// The holds and the open disputes of the stop log about calls that were deleted here.
pub(super) fn left_out(here: &[(u64, Act)], there: &[Named]) -> Vec<Value> {
    let deleted = deleted(here);
    let mut left_out = Vec::new();
    for (at, Named { act, .. }) in there.iter().enumerate() {
        let is_over = there[at + 1..].iter().any(|later| match (act, &later.act) {
            // One that can be lost has its own end.
            (
                Act::Hold { session, reason, .. },
                Act::HoldEnded { session: other, reason: ended },
            ) => {
                session == other
                    && (*reason == HoldWord::CanBeLost) == (*ended == Some(HoldWord::CanBeLost))
            }
            (Act::Dispute { id, .. }, Act::DisputeClosed { id: other, .. }) => id == other,
            _ => false,
        });
        let is_gone =
            act.session().is_some_and(|call| deleted.contains(call) && act.goes_with(call));
        match act {
            _ if is_over || !is_gone => {}
            Act::Hold { session, reason, since } => left_out.push(
                json!({"session": session, "why": word(reason), "since": since.map(to_text)}),
            ),
            Act::Dispute { id, time, session, .. } => left_out.push(json!({
                "dispute": id, "session": session, "why": "dispute", "since": to_text(*time),
            })),
            _ => {}
        }
    }
    left_out
}
