// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the switchboard reports: calls, who is there, and what they answer.

use std::collections::{BTreeMap, HashMap, HashSet};

use consent::About as Whom;
use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::keyed::Keyed;
use super::noes::{NewYes, Said, line_last, person_of, reached, too_early};
use super::refused::RefusedYes;
use super::{Outcome, Service, has_left, name, number, party, purpose, recipient};
use crate::clock::from_text;
use crate::crypto::{StoreKeys, base64url, random_below, random_name, seal};
use crate::error::{Error, Refusal};
use crate::members::{Members, Tree, WRONG_TYPE, read_by_members};
use crate::model::{
    About, Act, AnswerWord, Body, DAY_MS, DetailWord, KindWord, LessWord, MAX_DAYS, PromptWord,
    Proof, word,
};
use crate::store::{
    CallIds, Change, Filed, Filing, MAX_PARTIES, OPEN_SESSIONS, Party, Session, Store, call_code,
    is_yes, person_code, person_key,
};

/// Evidence that was seen so long before or after it came is late, in milliseconds.
const LATE_MS: u64 = 10_000;

/// Nothing can be said of the last place alone.
fn stands_for_many() -> Refusal {
    let text = "this party stands for all who came after it, and nobody knows them";
    Refusal::new(409, "too-many", text)
}

/// How long the yes of a line lasts, in days.
const LINE_DAYS: u64 = 90;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewSession {
    /// The Call-IDs of SIP, for a recorder.
    #[serde(default)]
    pub(super) call_ids: Vec<String>,
    /// The name of the gate that records this call.
    recorder: Option<String>,
    /// A random word for this call. The same report with it is the same call.
    pub(super) key: Option<String>,
    parties: Vec<NewParty>,
}

impl NewSession {
    /// All that it says beside the key, as it was read.
    pub(super) fn text(&self) -> String {
        format!("{:?}", (&self.call_ids, &self.recorder, &self.parties))
    }
}

#[derive(Debug)]
pub(crate) struct NewParty {
    /// Without a good one: unknown.
    kind: KindWord,
    /// The number that calls.
    number: Option<String>,
    /// The person whose name was given.
    taken_for: Option<String>,
    /// The switchboard has this member of staff logged in on the line.
    staff_login: bool,
    /// Somebody said that this is a child.
    child: bool,
    /// Since when somebody is there who is reported late.
    since: Option<u64>,
    /// What the switchboard calls this line, such as its Call-ID.
    leg: Option<String>,
    /// What is wrong with the report. Whoever joined is in the call all the same.
    wrong: Option<Refusal>,
}

read_by_members!(NewParty);

impl NewParty {
    fn read(mut from: Members) -> Self {
        let kind = from.one("kind");
        if kind.is_none() {
            from.wrong("kind", "it says what this party is");
        }
        let since = from.one::<String>("since").and_then(|text| {
            let since = from_text(&text);
            if since.is_none() {
                from.wrong("since", "this is no time of RFC 3339");
            }
            since
        });
        let leg = from.one::<String>("leg").filter(|leg| {
            let is_good = name("leg", leg, 256).is_ok();
            if !is_good {
                from.wrong("leg", "this is no name");
            }
            is_good
        });
        Self {
            since,
            leg,
            kind: kind.unwrap_or(KindWord::Unknown),
            number: from.one("number"),
            taken_for: from.one("taken_for"),
            staff_login: from.one("staff_login").unwrap_or_default(),
            child: from.is_or_may_be("child"),
            wrong: from.end(),
        }
    }
}

/// The report that somebody left.
#[derive(Debug)]
pub(crate) struct Leaving {
    /// When that was.
    at: Option<u64>,
    /// What is wrong with the report. They have left all the same.
    wrong: Option<Refusal>,
}

read_by_members!(Leaving);

impl Leaving {
    fn read(mut from: Members) -> Self {
        let at = from.one::<String>("at").and_then(|text| {
            let at = from_text(&text);
            if at.is_none() {
                from.wrong("at", "this is no time of RFC 3339");
            }
            at
        });
        Self { at, wrong: from.end() }
    }
}

/// What became known of a party after it came.
#[derive(Debug)]
pub(crate) struct ChangeParty {
    kind: Option<KindWord>,
    taken_for: Option<String>,
    staff_login: bool,
    child: bool,
    /// What is wrong with the report. A name and a child in it count all the same.
    wrong: Option<Refusal>,
}

read_by_members!(ChangeParty);

impl ChangeParty {
    fn read(mut from: Members) -> Self {
        Self {
            kind: from.one("kind"),
            taken_for: from.one("taken_for"),
            staff_login: from.one("staff_login").unwrap_or_default(),
            child: from.is_or_may_be("child"),
            wrong: from.end(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum By {
    KeyPress,
    Speech,
    /// A member of staff who is logged in on the line.
    StaffLogin,
}

/// Which conversations a yes is for: this one, or this one and all later ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum ScopeWord {
    This,
    All,
}

/// What somebody said. A no in it counts, whatever is wrong with the rest.
#[derive(Debug)]
#[expect(clippy::struct_field_names, reason = "the names are those of the interface")]
pub(crate) struct Answers {
    party: Option<usize>,
    /// For each purpose yes or no. If one is there twice, a no is the one that counts.
    answers: BTreeMap<String, bool>,
    by: Option<By>,
    /// When the switchboard saw it.
    at: Option<String>,
    /// The text that was played.
    prompt: Option<PromptWord>,
    recipient: Option<String>,
    detail: Option<DetailWord>,
    scope: Option<ScopeWord>,
    /// How long the yes lasts.
    days: Option<u64>,
    /// The first thing that is wrong. Then no yes is filed.
    wrong: Option<Refusal>,
}

read_by_members!(Answers);

impl Answers {
    fn read(mut from: Members) -> Self {
        let party = from.one("party");
        let has_by = from.has("by");
        let mut read = Self {
            party,
            recipient: from.one("recipient"),
            prompt: from.one("prompt"),
            at: from.one("at"),
            // In a way that cannot be read it is a yes for less, and none is filed: see `refused.rs`.
            detail: from.widest("detail", DetailWord::Summary),
            days: from.widest("days", 0),
            by: from.one("by"),
            // Said twice or in a way that cannot be read, a no is the wider one.
            scope: from.widest("scope", ScopeWord::All),
            answers: BTreeMap::new(),
            wrong: None,
        };
        if !has_by {
            from.wrong("by", "it says how they answered");
        }
        let answers = from.take("answers");
        if answers.len() != 1 {
            from.wrong("answers", "it is there once");
        }
        for one in answers {
            let Tree::Object(members) = one else {
                from.wrong("answers", WRONG_TYPE);
                continue;
            };
            for (word, value) in members {
                match value {
                    Tree::Value(Value::Null) => {}
                    Tree::Value(Value::Bool(yes)) => {
                        let earlier = read.answers.get(&word).copied();
                        if earlier.is_some() {
                            from.wrong(&word, "it is there twice");
                        }
                        read.answers.insert(word, yes && earlier.unwrap_or(true));
                    }
                    _ => from.wrong(&word, WRONG_TYPE),
                }
            }
        }
        read.wrong = from.end();
        read
    }
}

/// What only a yes needs, as far as it is good. A no that does not say to whom is one to all.
struct Rest<'a> {
    recipient: Option<&'a str>,
    prompt: Option<&'a PromptWord>,
    seen: Option<u64>,
    detail: Option<DetailWord>,
    days: Option<u64>,
    by: Option<By>,
    /// It is for all conversations of this person.
    all: bool,
}

impl Answers {
    /// Whether there is a yes, or a no, to anything.
    fn has(&self, yes: bool) -> bool {
        self.answers.values().any(|one| *one == yes)
    }

    /// The rest of the answer, and the first thing that is wrong with it.
    fn rest(&self) -> (Rest<'_>, Option<Refusal>) {
        let mut wrong = self.wrong.clone();
        let mut check = |done: Result<(), Refusal>| {
            done.map_err(|why| {
                wrong.get_or_insert(why);
            })
            .is_ok()
        };
        let to = self.recipient.as_deref().filter(|to| check(recipient(Some(*to))));
        let prompt = self.prompt.as_ref().filter(|prompt| {
            [(&prompt.id, 64), (&prompt.language, 35)]
                .into_iter()
                .all(|(text, max)| check(name("prompt", text, max)))
        });
        let seen = self.at.as_deref().and_then(|at| {
            let seen = from_text(at);
            let bad = || Refusal::new(400, "bad-time", "at: this is no time of RFC 3339");
            check(seen.map(|_| ()).ok_or_else(bad));
            seen
        });
        let rest = Rest {
            recipient: to,
            prompt,
            seen,
            detail: self.detail,
            days: self.days,
            by: self.by,
            all: self.scope == Some(ScopeWord::All),
        };
        (rest, wrong)
    }
}

impl Change<'_> {
    /// Whoever `waits` has a mark and is not on file: the line stays without the name.
    fn add_party(
        &self,
        session: &str,
        place: usize,
        new: &NewParty,
        waits: bool,
    ) -> Result<(), Refusal> {
        let number = new.number.as_deref().map(number).transpose()?;
        let number = number.map(|text| super::confirm::search(self.keys, &text));
        let sql =
            "INSERT OR IGNORE INTO party (session, place, kind, joined) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![session, place, word(&new.kind), self.now])?;
        let leg = new.leg.as_deref().map(|leg| leg_code(self.keys, session, leg));
        let sql = "UPDATE party SET number = ?3, leg = ?4 WHERE session = ?1 AND place = ?2";
        self.db.execute(sql, params![session, place, number, leg])?;
        if waits {
            return Ok(());
        }
        self.take_for(session, place, new.taken_for.as_deref(), new.staff_login)
    }

    /// Whether this person has a mark and is not on file.
    fn waits(&self, person: &str) -> Result<bool, Refusal> {
        let sql = "SELECT EXISTS (SELECT 1 FROM mark WHERE person = ?1
                AND words ->> '$.name_only' IS NULL)
            AND NOT EXISTS (SELECT 1 FROM person WHERE id = ?2)";
        let code = person_code(self.keys, person);
        Ok(self.db.query_row(sql, [code.as_str(), person], |row| row.get(0))?)
    }

    /// Takes a party for a person.
    fn take_for(
        &self,
        session: &str,
        place: usize,
        person: Option<&str>,
        staff_login: bool,
    ) -> Result<(), Refusal> {
        let Some(person) = person else {
            if staff_login {
                let text = "a login of staff needs taken_for";
                return Err(Refusal::new(400, "no-person", text));
            }
            return Ok(());
        };
        // This refuses a person who is not known.
        self.person_key(person)?;
        let sql = "SELECT staff FROM person WHERE id = ?1";
        let is_staff: bool = self.db.query_row(sql, [person], |row| row.get(0))?;
        if staff_login && !is_staff {
            return Err(Refusal::new(409, "not-staff", "this person is not marked as staff"));
        }
        let sql = "UPDATE party SET person = ?3
            WHERE session = ?1 AND place = ?2 AND person IS NOT ?3";
        let is_named = self.db.execute(sql, params![session, place, person])? == 0;
        // A closed server stores no proof, and what the line has of this person stays.
        if self.is_closed && is_named {
            return Ok(());
        }
        let link =
            if staff_login && !self.is_closed { vec![Proof::StaffLogin] } else { Vec::new() };
        self.set_link(session, place, &link)?;
        self.link_number(session, place)?;
        Ok(())
    }
}

/// How a line is found by what the switchboard calls it.
fn leg_code(keys: &StoreKeys, session: &str, leg: &str) -> String {
    base64url(&keys.search("leg", &[session, leg])[..16])
}

/// The line that this report is about, if it came before: it has the same name of the switchboard,
/// nobody left it, and the report says nothing new. In doubt it is one more.
fn known_leg(store: &Store, session: &Session, new: &NewParty) -> Result<Option<usize>, Refusal> {
    let Some(leg) = new.leg.as_deref().filter(|_| new.wrong.is_none()) else { return Ok(None) };
    let sql = "SELECT place FROM party WHERE session = ?1 AND leg = ?2 AND left_at IS NULL";
    let values = params![session.id, leg_code(&store.keys, &session.id, leg)];
    let place: Option<usize> = store.db().query_row(sql, values, |row| row.get(0)).optional()?;
    Ok(place.filter(|place| {
        session.parties.get(*place).is_some_and(|line| {
            line.kind == new.kind
                && (new.taken_for.is_none() || new.taken_for == line.person)
                && (line.child || !new.child)
        })
    }))
}

/// Why this line cannot agree to anything in this way.
fn why_no_yes(rest: &Rest<'_>, line: &Party) -> Option<Refusal> {
    let (status, code, text) = if rest.prompt.is_none() || rest.seen.is_none() {
        (400, "bad-request", "a yes needs prompt and at".to_owned())
    } else if rest.days.is_some_and(|days| days == 0 || days > MAX_DAYS) {
        (400, "bad-days", format!("days: a yes lasts 1 to {MAX_DAYS} days"))
    } else if line.kind != KindWord::Human {
        let text = "only a person can agree. This line is a program, or nobody has reported yet \
                    that it is a person";
        (409, "not-a-person", text.to_owned())
    } else if line.left.is_some() {
        return Some(has_left());
    } else if rest.by == Some(By::StaffLogin) && !line.link.contains(&Proof::StaffLogin) {
        (409, "not-staff", "nobody of the staff is logged in here".to_owned())
    } else if rest.all && line.link.is_empty() {
        let text = "a yes for all conversations needs a line that is surely that person's";
        (409, "not-linked", text.to_owned())
    } else {
        return None;
    };
    Some(Refusal::new(status, code, text))
}

/// Somebody whom a release took off file is named. Without the name nobody would hear what they said no
/// to, so the call is in doubt.
fn ask_again() -> Refusal {
    let text = "a release took this person off file. Put them on file again. Until then each \
                answer about a call with them is no for good, also if it goes on without the name";
    Refusal::new(409, "ask-again", text)
}

impl Service {
    /// A call begins. `caller` is the name of the token.
    pub(crate) fn new_session(&self, caller: &str, new: &NewSession) -> Outcome {
        if new.parties.len() > MAX_PARTIES || new.call_ids.len() > 16 {
            return Err(Refusal::new(400, "too-many", "there are too many parties or Call-IDs"));
        }
        if let Some(wrong) = new.parties.iter().find_map(|party| party.wrong.clone()) {
            return Err(wrong);
        }
        if new.parties.iter().any(|party| party.since.is_some()) {
            let text = "since: it is for somebody who joins a call";
            return Err(Refusal::new(400, "bad-request", text));
        }
        new.call_ids.iter().try_for_each(|id| name("call_ids", id, 256))?;
        if let Some(recorder) = &new.recorder {
            name("recorder", recorder, 64)?;
        }
        let id = random_name("ses_")?;
        let (mut store, now) = (self.store(), self.clock.now());
        store.ready(now).map_err(|why| Refusal::new(503, "not-ready", why))?;
        let keyed = Keyed::read(&store.keys, caller, new)?;
        if let Some(keyed) = &keyed
            && let Some(answer) = keyed.answer(&store, now)?
        {
            return Ok(answer);
        }
        // Whoever is put on file again gets the lines that they were named for until then.
        let mut acts = Vec::new();
        for (place, party) in new.parties.iter().enumerate() {
            if let Some(person) = &party.taken_for {
                acts.extend(store.line_that_waits(person, &id, place)?);
            }
        }
        let (answer, _) = store.stop(now, &acts, |change| {
            let calls = json!(new.call_ids).to_string();
            let calls = seal(&change.keys.fields, "calls", calls.as_bytes())?;
            let sql = "INSERT INTO session (id, began, recorder, calls, changed)
                VALUES (?1, ?2, ?3, ?4, 0)";
            change.db.execute(sql, params![id, change.now, new.recorder, calls])?;
            if let Some(keyed) = &keyed {
                keyed.write(change, &id)?;
            }
            let mut is_in_doubt = false;
            for (place, party) in new.parties.iter().enumerate() {
                let waits = match &party.taken_for {
                    Some(person) => change.waits(person)?,
                    None => false,
                };
                change.add_party(&id, place, party, waits)?;
                if waits {
                    // Nothing was recorded yet, so there is nothing to hold.
                    change.db.execute("UPDATE session SET doubt = 1 WHERE id = ?1", [&id])?;
                    is_in_doubt = true;
                }
                if party.child {
                    let sql = "UPDATE party SET child = 1 WHERE session = ?1 AND place = ?2";
                    change.db.execute(sql, params![id, place])?;
                }
            }
            change.event("session", &json!({"parties": new.parties.len()}))?;
            change.touch(Some(&id), None)?;
            let mut answer = json!({"session": id, "began": crate::clock::to_text(change.now)});
            if is_in_doubt {
                answer["ask_again"] = true.into();
            }
            Ok(answer)
        })?;
        Ok(answer)
    }

    /// Somebody joins. If everybody has to agree, the answer is no until they have.
    pub(crate) fn join(&self, id: &str, new: &NewParty) -> Outcome {
        let mut store = self.store();
        let session = store.session(id)?;
        if session.removed {
            let text = "the data of this conversation was removed";
            return Err(Refusal::new(409, "removed", text));
        }
        if store.closed.is_none()
            && let Some(place) = known_leg(&store, &session, new)?
        {
            let copied = store.copy_stops();
            return Ok(json!({"party": place, "already": true, "second_copy": copied}));
        }
        let place = session.parties.len();
        let text = format!(
            "a call has at most {MAX_PARTIES} parties here, so each answer for this one is no"
        );
        let too_many = Refusal::new(400, "too-many", text);
        if place > MAX_PARTIES {
            return Err(too_many);
        }
        let now = self.clock.now();
        // It makes the time that is not agreed longer, and nobody comes later by it.
        let time = store.act_time(now);
        let time = new.since.map_or(time, |since| since.max(session.began).min(time));
        let session = id.to_owned();
        // One more than there can be is there all the same, and nobody knows who it is.
        let kind = if place == MAX_PARTIES { KindWord::Unknown } else { new.kind };
        let mut acts = vec![Act::Joined { session, party: place, kind, time }];
        if new.child {
            acts.push(Act::Child { session: id.to_owned(), party: place });
        }
        // With the name come the noes of this person, so it is in the stop log too.
        let mut waits = false;
        if let Some(person) = new.taken_for.clone().filter(|_| place < MAX_PARTIES) {
            let session = id.to_owned();
            if store.knows(&person)? {
                acts.push(Act::TakenFor { session, party: place, person, again: false });
            } else if store.mark_of(&person)?.is_some() {
                waits = true;
                acts.push(Act::InDoubt { session, held: Some(store.act_time(now)) });
                acts.extend(store.line_that_waits(&person, id, place)?);
            } else if store.closed.is_some() {
                acts.push(store.name_that_waits(&person, id, place));
            }
        }
        let done = store.stop(now, &acts, |change| match &new.wrong {
            _ if place == MAX_PARTIES => Err(too_many),
            Some(wrong) => Err(wrong.clone()),
            None if waits => Err(ask_again()),
            None => change.add_party(id, place, new, false),
        });
        match done {
            Ok(((), copied)) => Ok(json!({"party": place, "second_copy": copied})),
            // Somebody is in the call, whatever is wrong with the rest that was said of them.
            Err(refusal) => {
                let ((), copied) = store.stop(now, &acts, |_| Ok(()))?;
                let what =
                    format!("The party is in the call as number {place}, without what was refused");
                Err(refusal.beside(&what, json!({"party": place, "second_copy": copied})))
            }
        }
    }

    /// Something became known of a party.
    pub(crate) fn change_party(&self, id: &str, place: usize, new: &ChangeParty) -> Outcome {
        let mut store = self.store();
        let session = store.session(id)?;
        let known = party(&session, place)?;
        // A child, and somebody who said no in another call, are stops. They count whatever
        // becomes of the rest.
        let mut acts = Vec::new();
        if new.child && (!known.child || store.closed.is_some()) {
            acts.push(Act::Child { session: id.to_owned(), party: place });
        }
        // An act names nobody of whom nothing is known. After a restore there can be a no of
        // somebody whose file is missing.
        let mut not_known = None;
        // The lost part can have taken the name off that the copy has.
        let is_new = |name: &String| match &known.person {
            None => true,
            Some(known) => store.closed.is_some() && known == name,
        };
        if let Some(person) = new.taken_for.clone().filter(is_new) {
            not_known = person_key(store.db(), &store.keys, &person).err();
            let session = id.to_owned();
            if store.knows(&person)? {
                let again = known.person.is_some();
                acts.push(Act::TakenFor { session, party: place, person, again });
            } else if store.mark_of(&person)?.is_some() {
                let held = Some(store.act_time(self.clock.now()));
                acts.push(Act::InDoubt { session, held });
                if known.person.is_none() {
                    acts.extend(store.line_that_waits(&person, id, place)?);
                }
                not_known = Some(ask_again());
            } else if store.closed.is_some() {
                acts.push(store.name_that_waits(&person, id, place));
            }
        }
        // It is refused, and the stop log can have taken off the one that is there.
        let is_other = |name: &String| known.person.as_ref().is_some_and(|known| known != name);
        if store.closed.is_some() && new.taken_for.as_ref().is_some_and(is_other) {
            let held = Some(store.act_time(self.clock.now()));
            acts.push(Act::InDoubt { session: id.to_owned(), held });
        }
        let filed = if acts.is_empty() {
            None
        } else {
            Some(store.stop(self.clock.now(), &acts, |_| Ok(()))?.1)
        };
        let refused = |refusal: Refusal| match filed {
            None => refusal,
            Some(copied) => refusal.beside(
                "What stops a yes counts all the same",
                json!({"party": place, "second_copy": copied}),
            ),
        };
        if let Some(error) = not_known.or_else(|| new.wrong.clone()) {
            return Err(refused(error));
        }
        if new.kind.is_some() {
            store.can_remove().map_err(refused)?;
        }
        if new.kind.is_some() && place >= MAX_PARTIES {
            return Err(refused(stands_for_many()));
        }
        if new.kind.is_some() && known.kind != KindWord::Unknown {
            let text = "what this party is was said already";
            return Err(refused(Refusal::new(409, "known", text)));
        }
        if new.taken_for.is_some() && known.person.is_some() && new.taken_for != known.person {
            let text = "this line was taken for another person already";
            return Err(refused(Refusal::new(409, "known", text)));
        }
        let ((), copied) = store.stop(self.clock.now(), &[], |change| {
            if let Some(kind) = &new.kind {
                let sql = "UPDATE party SET kind = ?3 WHERE session = ?1 AND place = ?2";
                change.db.execute(sql, params![id, place, word(kind)])?;
            }
            // What was confirmed in this call stays.
            if new.staff_login || new.taken_for != known.person {
                let person = new.taken_for.as_deref().or(known.person.as_deref());
                if new.staff_login || new.taken_for.is_some() {
                    change.take_for(id, place, person, new.staff_login)?;
                }
            }
            change.event("party", &json!({}))?;
            change.touch(Some(id), None)
        })?;
        Ok(json!({"party": place, "second_copy": copied}))
    }

    /// Somebody left, and the call goes on: they hung up, or were put through to somebody else.
    pub(crate) fn leave(
        &self,
        id: &str,
        place: usize,
        new: Option<Result<Leaving, Refusal>>,
    ) -> Outcome {
        // Whoever has left has left, also if nothing of the report can be read.
        let (at, wrong) = match new {
            None => (None, None),
            Some(Ok(Leaving { at, wrong })) => (at, wrong),
            Some(Err(wrong)) => (None, Some(wrong)),
        };
        let mut store = self.store();
        let session = store.session(id)?;
        let known = party(&session, place)?;
        if place >= MAX_PARTIES {
            return Err(stands_for_many());
        }
        let now = self.clock.now();
        let is_there = known.left.is_none();
        let copied = if is_there || store.closed.is_some() {
            let time = store.act_time(now);
            let said = at.map(|at| at.max(known.joined)).filter(|at| *at < time);
            let left = Act::Left { session: id.to_owned(), party: place, time, said };
            store.stop(now, &[left], |_| Ok(()))?.1
        } else {
            store.copy_stops()
        };
        let mut answer = json!({"party": place, "second_copy": copied});
        if !is_there {
            answer["already"] = true.into();
        }
        match wrong {
            Some(wrong) => Err(wrong.beside("They have left all the same", answer)),
            None => Ok(answer),
        }
    }

    /// The call is over. What was agreed to still counts for its recording.
    pub(crate) fn end_session(&self, id: &str) -> Outcome {
        let mut store = self.store();
        store.session(id)?;
        store.change(self.clock.now(), |change| {
            let sql = "UPDATE session SET ended = ?2 WHERE id = ?1 AND ended IS NULL";
            change.db.execute(sql, params![id, change.now])?;
            change.event("session-ended", &json!({}))?;
            change.touch(Some(id), None)?;
            Ok(json!({}))
        })
    }

    /// Somebody on a line answered.
    #[expect(clippy::too_many_lines, reason = "each step has to come after the one before it")]
    pub(crate) fn answers(&self, id: &str, new: &Answers) -> Outcome {
        let settings = self.settings();
        let rules = &settings.rules.rules;
        // Why no yes is filed. A no is never refused for a formal reason, and counts also beside
        // a yes that is refused.
        let (rest, mut refusal) = new.rest();
        let mut store = self.store();
        let session_now = store.session(id)?;
        let missing = || Refusal::new(400, "bad-request", "party: it says who answered");
        let Some(place) = new.party else { return Err(refusal.unwrap_or_else(missing)) };
        let line = party(&session_now, place)?;
        let all = rest.all;
        if refusal.is_none() && new.has(true) {
            refusal = why_no_yes(&rest, line);
        }
        // A no for all conversations reaches those that a withdrawal on this line reaches.
        let reached = reached(&store, &session_now, place)?.map(ToOwned::to_owned);
        let of_line = || About::Participant { session: id.to_owned(), party: place };

        let now = self.clock.now();
        let by = match rest.by {
            Some(By::KeyPress) => "key-press",
            Some(By::Speech) => "speech",
            Some(By::StaffLogin) => "staff-login",
            None => "unknown",
        };
        let answer_id = random_name("ans_")?;
        let code = call_code(&store.keys, id);
        let named = new.answers.keys().flat_map(|word| settings.rules.with_sources(word));
        let named: Vec<_> = named.collect();
        let unsettled = store.settle_first(now, &session_now, Some(&named)).err();
        // The time of the switchboard, if it can be right.
        let is_good = |seen: &u64| now.abs_diff(*seen) <= LATE_MS;
        let seen = rest.seen.filter(is_good);
        let at = seen.unwrap_or_else(|| store.heard_at(now));
        // When a no was said: nothing of after it may be kept, however late it comes.
        let filed = store.act_time(now);
        let said_at = rest.seen.map_or(filed, |seen| seen.max(session_now.began).min(filed));
        // Without it that is our own clock, and the switchboard's can be another one.
        let heard = store.hearing(now, seen.map(|at| (at, code.clone())));
        let (mut acts, mut yeses, mut handles) = (Vec::new(), Vec::new(), Vec::new());
        let mut cuts = Vec::new();
        // The purposes for which a yes says something, also if it cannot be filed.
        let mut said_yes = Vec::new();
        // A purpose with a yes that the text did not ask for.
        let mut not_named = None;
        for (word, yes) in &new.answers {
            let yes = *yes;
            let purpose = match purpose(word) {
                Ok(purpose) => purpose,
                Err(wrong) => {
                    refusal.get_or_insert(wrong);
                    continue;
                }
            };
            let rule = rules.get(&purpose);
            if rule.is_none() {
                let text = format!("{word}: the rules do not name this purpose");
                refusal.get_or_insert(Refusal::new(400, "purpose-not-configured", text));
                // Later ones can name it, and then the no is there.
                if yes {
                    continue;
                }
            }
            // The line agrees for itself. For a person only that person's record counts,
            // and what it is worth is judged later.
            let abouts = if yes {
                let of_person = line
                    .person
                    .clone()
                    .filter(|_| all || rule.is_some_and(|rule| rule.about == Whom::Person));
                let person =
                    |person| About::Person { person, session: (!all).then(|| id.to_owned()) };
                vec![of_person.map_or_else(of_line, person)]
            } else {
                // The line said no too, whoever turns out to be on it. And in this call it is a no
                // of each line with the same name.
                let person = person_of(&store, &session_now, place, all)?;
                std::iter::once(of_line()).chain(person).collect()
            };
            for about in abouts {
                let handle = random_name("rec_")?;
                handles.push(json!({"purpose": word, "handle": handle}));
                if !yes {
                    let all = all && reached.is_some() && about.party().is_some();
                    acts.push(Act::No {
                        handle,
                        time: filed,
                        about,
                        purpose: word.clone(),
                        recipient: rest.recipient.map(ToOwned::to_owned),
                        answer: AnswerWord::Refused,
                        prompt: rest.prompt.cloned(),
                        by: by.to_owned(),
                        answer_id: Some(answer_id.clone()),
                        place: None,
                        all: Some(all),
                        heard: Some(heard.clone()),
                        said: Some(said_at).filter(|at| *at < filed),
                    });
                    continue;
                }
                // Without a text the yes is refused already.
                let Some(prompt) = rest.prompt else {
                    said_yes.push(word);
                    continue;
                };
                if !settings.rules.is_asked_by(&prompt.id, prompt.version, &purpose) {
                    not_named.get_or_insert((word, prompt));
                    continue;
                }
                said_yes.push(word);
                match store.records(&session_now, Some(&[word.as_str()])) {
                    Ok(earlier) => {
                        let days = rest.days.unwrap_or(match about {
                            About::Participant { .. } => LINE_DAYS,
                            About::Person { .. } => MAX_DAYS,
                        });
                        let until = store.act_time(now) + days * DAY_MS;
                        let detail = rest.detail.unwrap_or(DetailWord::Full);
                        let new = NewYes {
                            about: &about,
                            line: place,
                            purpose: word,
                            recipient: rest.recipient,
                            at,
                        };
                        let (until, detail) = new.narrowed(&earlier, &code, until, detail);
                        let earlier = replaced(&earlier, &about, rest.recipient);
                        let given = Given {
                            about: &about,
                            purpose: word,
                            made: &settings.rules.made_from(word),
                            recipient: rest.recipient,
                            detail,
                            until,
                            is_without_name: line.person.is_none()
                                && (rest.days.is_some() || detail == DetailWord::Summary),
                        };
                        let less = given.cut_down(&store, now, session_now.began)?;
                        cuts.extend(less.into_iter().map(|act| (word, about.clone(), act)));
                        let replaces = earlier.map(|one| one.body.handle.clone());
                        yeses.push((word, about, handle, replaces, (until, detail)));
                    }
                    // The no beside it counts all the same.
                    Err(error) => {
                        refusal.get_or_insert(error.into());
                    }
                }
            }
        }
        if refusal.is_some() {
            // The first reason is the one that is said.
        } else if let Some((word, PromptWord { id, version, .. })) = not_named {
            let text = format!(
                "{word}: the rules do not say that version {version} of the text {id:?} names this \
                 purpose, and no yes is filed"
            );
            refusal = Some(Refusal::new(409, "not-in-text", text));
        } else if !yeses.is_empty() {
            refusal = if !rest.seen.is_some_and(|seen| is_good(&seen)) {
                let text = "at is more than 10 seconds away from the clock of this server, so \
                            the yes is not filed. Ask again, and compare the clocks";
                Some(Refusal::new(409, "late", text))
            } else if session_now.ended.is_some() {
                Some(Refusal::new(409, "session-ended", "the call is over"))
            } else {
                store.ready(now).err().map(|why| Refusal::new(503, "not-ready", why))
            };
        }
        // The same request again is one answer. What was said before a no does not end it, also if
        // it comes later.
        let (mut is_known, mut damaged) = (false, None);
        // What was said before something else ends nothing.
        let mut early = HashSet::new();
        if let Some(error) = unsettled {
            let noes = if new.answers.values().all(|yes| *yes) {
                ""
            } else {
                ". A no is filed all the same"
            };
            eprintln!("consent-server: {}{noes}", error.detail);
            refusal = refusal.or((!yeses.is_empty()).then_some(error));
            said_yes.clear();
        }
        if refusal.is_none() && !yeses.is_empty() {
            // What was said last before a restore can be lost.
            let mut is_early = store.was_restored_since(at + 1)?;
            yeses.retain(|(word, about, handle, _, (until, detail))| {
                let new =
                    NewYes { about, line: place, purpose: word, recipient: rest.recipient, at };
                let sources = settings.rules.with_sources(word);
                let records = match store.records(&session_now, Some(&sources)) {
                    Ok(records) => records,
                    Err(error) => {
                        damaged.get_or_insert(error);
                        return true;
                    }
                };
                let says_the_same = |body: &Body| {
                    (body.until, body.detail) == (Some(*until), Some(*detail))
                        && body.prompt.as_ref() == rest.prompt
                        && body.by == by
                };
                let Some(known) = new.known(&records, &code, says_the_same) else {
                    if new.is_too_early(&records, &session_now, &sources, &code) {
                        is_early = true;
                        early.insert(*word);
                    }
                    return true;
                };
                is_known |= about.party().is_some();
                for one in handles.iter_mut().filter(|one| one["handle"] == handle.as_str()) {
                    one["handle"] = known.body.handle.as_str().into();
                }
                cuts.retain(|(said, whom, _)| said != word || whom != about);
                false
            });
            if let Some(error) = damaged.take() {
                refusal = Some(error.into());
                said_yes.clear();
            } else if is_early && !yeses.is_empty() {
                refusal = Some(too_early());
            }
        }
        if refusal.is_some() {
            yeses.clear();
            // Only what is filed has a name.
            handles.retain(|one| {
                acts.iter().any(|act| match act {
                    Act::No { handle, .. } => one["handle"] == handle.as_str(),
                    _ => false,
                })
            });
        } else {
            acts.extend(cuts.into_iter().map(|(.., act)| act));
        }
        // The same no again would change nothing. Beside a yes it does: in one answer the no wins.
        let (mut again, mut repeated) = (Vec::new(), Vec::new());
        if yeses.is_empty() {
            let said = Said::read(&store, &session_now, reached.as_deref());
            acts.retain(|act| {
                let Act::No { handle, about, purpose, recipient, all, .. } = act else {
                    return true;
                };
                let earlier =
                    said.find(place, about, purpose, recipient.as_deref(), *all == Some(true));
                // One that was said before that is filed too.
                let earlier = earlier.filter(|earlier| earlier.body.time <= said_at);
                let Some(earlier) = earlier else { return true };
                for one in handles.iter_mut().filter(|one| one["handle"] == handle.as_str()) {
                    one["handle"] = earlier.body.handle.as_str().into();
                }
                repeated.push(earlier.body.handle.clone());
                if said.is_later(earlier, &heard) {
                    again.push(earlier.body.handle.clone());
                }
                false
            });
        }
        line_last(&mut acts);
        // Whoever said "only a summary" takes back the rest, also if that yes is not filed.
        if refusal.is_some() {
            for word in said_yes.into_iter().filter(|word| !early.contains(word)) {
                let yes = RefusedYes {
                    session: &session_now,
                    line: place,
                    code: &code,
                    purpose: word,
                    made: &settings.rules.made_from(word),
                    recipient: rest.recipient,
                    detail: rest.detail,
                    days: rest.days,
                    all: all && reached.is_some(),
                    at: rest.seen,
                    said_at,
                    heard: &heard,
                    prompt: rest.prompt,
                    answer_id: &answer_id,
                };
                match yes.acts(&store, now) {
                    Ok((mut noes, filed)) => {
                        acts.append(&mut noes);
                        let name_of = |handle| json!({"purpose": word, "handle": handle});
                        handles.extend(filed.into_iter().map(name_of));
                    }
                    // What says no to everything needs no other no.
                    Err(error) => eprintln!("consent-server: {}", error.detail),
                }
            }
        }
        // A login and a signed number say who is on this line, whatever it answers. A
        // confirmation was for one request.
        let of_line = |proof: &&Proof| !matches!(proof, Proof::Confirmation { .. });
        let evidence: Vec<_> = line.link.iter().filter(of_line).cloned().collect();
        let (reference, copied) = store.stop_again(now, &acts, again, |change| {
            for handle in &repeated {
                change.hear(handle, &heard)?;
            }
            // Whoever sent it again did not get the first one.
            let mut reference =
                if is_known { Some(new_reference(change, id, place)?) } else { None };
            for (word, about, handle, replaces, (until, detail)) in yeses {
                if matches!(about, About::Participant { .. }) && reference.is_none() {
                    reference = Some(new_reference(change, id, place)?);
                }
                let since = about.session().is_none().then_some(session_now.began);
                // A person is on each of their lines only if something shows it.
                let is_of_person = about.person().is_some();
                let name = handle.clone();
                change.file(Filing {
                    about,
                    since,
                    origin: Some(id),
                    line: is_of_person.then_some(place),
                    body: Body {
                        handle,
                        time: change.now,
                        about: String::new(),
                        subject: String::new(),
                        since: None,
                        purpose: word.clone(),
                        recipient: rest.recipient.map(ToOwned::to_owned),
                        answer: AnswerWord::Given,
                        detail: Some(detail),
                        until: Some(until),
                        prompt: rest.prompt.cloned(),
                        by: by.to_owned(),
                        evidence: evidence.clone(),
                        level: 0,
                        replaces,
                        answer_id: Some(answer_id.clone()),
                        stands_at: None,
                        all: false,
                        test: false,
                    },
                })?;
                change.write_heard(&name, &heard)?;
            }
            Ok(reference)
        })?;
        let whom = if all && reached.is_some() { "person" } else { "conversation" };
        if let Some(refusal) = refusal {
            // A no to what is no purpose is none.
            if handles.is_empty() {
                return Err(refusal);
            }
            let filed = json!({"records": handles, "second_copy": copied, "reached": whom});
            return Err(refusal.beside("Each no in records counts all the same", filed));
        }
        let mut answer = json!({"records": handles, "second_copy": copied});
        if let Some(reference) = reference {
            answer["reference"] = Value::String(reference);
        }
        if all && new.has(false) {
            answer["reached"] = whom.into();
        }
        Ok(answer)
    }

    /// The calls that this recorder is to look after.
    pub(crate) fn recordings(&self, recorder: &str) -> Outcome {
        let store = self.store();
        let now = self.clock.now();
        let mut statement = store.db().prepare_cached(OPEN_SESSIONS)?;
        let mut rows = statement.query([now.saturating_sub(DAY_MS)])?;
        let mut found = Vec::new();
        // In how many sessions a Call-ID is, whoever records them.
        let mut sessions: HashMap<String, u32> = HashMap::new();
        let mut erased = Vec::new();
        while let Some(row) = rows.next()? {
            let (id, calls): (String, Option<Vec<u8>>) = (row.get(0)?, row.get(1)?);
            let Some(calls) = calls else { continue };
            let calls = CallIds::open(&store.keys, &calls)?;
            for call in &calls.plain {
                *sessions.entry(call.clone()).or_default() += 1;
            }
            // After an erasure nobody knows which call it was, only that another one is not.
            if calls.is_erased() {
                erased.push(calls);
            } else if row
                .get::<_, Option<String>>(4)?
                .is_some_and(|name| name == recorder && !name.is_empty())
            {
                found.push((id, calls.plain, row.get::<_, u64>(2)?, row.get::<_, bool>(3)?));
            }
        }
        // A recorder knows a call by its Call-ID alone. If two sessions have the same one, what
        // it records would be the calls of both, on the yes of one.
        let is_its_own = |call: &&String| {
            sessions.get(*call) == Some(&1) && !erased.iter().any(|one| one.has(&store.keys, call))
        };
        let found = found.iter().map(|(session, calls, changed, deleted)| {
            json!({
                "session": session,
                "call_ids": calls.iter().filter(is_its_own).collect::<Vec<_>>(),
                "changed": changed,
                "deleted": deleted,
            })
        });
        Ok(json!({"recordings": found.collect::<Vec<_>>()}))
    }
}

/// The yes that this one takes the place of.
pub(super) fn replaced<'a>(
    earlier: &'a [Filed],
    about: &About,
    recipient: Option<&str>,
) -> Option<&'a Filed> {
    let same = |one: &&Filed| {
        one.about == *about && is_yes(one.body.answer) && one.body.recipient.as_deref() == recipient
    };
    earlier.iter().rfind(same)
}

/// A yes that is about to be filed, as far as it can be for less than another one.
pub(super) struct Given<'a> {
    pub(super) about: &'a About,
    pub(super) purpose: &'a str,
    /// What is made from it. A yes for less is one for that too.
    pub(super) made: &'a [String],
    pub(super) recipient: Option<&'a str>,
    pub(super) detail: DetailWord,
    pub(super) until: u64,
    /// It names how much or for how long, on a line of which nobody knows whose it is.
    pub(super) is_without_name: bool,
}

impl Given<'_> {
    /// The acts for a yes that takes away something of another one that it reaches. A database that did
    /// a restore can lack one for more, which another copy has, until each of those has ended. And
    /// whoever gets the name of a line later can have one. In a copy that has neither this yes nor its
    /// limit, each purpose that is made from it has an act of its own.
    pub(super) fn cut_down(&self, store: &Store, now: u64, began: u64) -> Result<Vec<Act>, Error> {
        let heard = Some(store.hearing(now, None));
        let (now, most) = (store.act_time(now), MAX_DAYS * DAY_MS);
        let act = |purpose: &str| Act::CutDown {
            about: self.about.clone(),
            purpose: purpose.to_owned(),
            recipient: self.recipient.map(ToOwned::to_owned),
            detail: self.detail,
            until: self.until,
            since: began,
            why: LessWord::Filed,
            heard: heard.clone(),
            began: None,
        };
        let is_for_less = self.detail == DetailWord::Summary || self.until < now + most;
        // A line that gets the name later can have a yes for more, and a copy only the act.
        let is_for_later_lines = is_for_less && self.about.session().is_none();
        let can_lack = is_for_later_lines
            || is_for_less && store.was_restored_since(now.saturating_sub(most))?;
        let can_lack_name = is_for_less && self.is_without_name;
        let mut acts = Vec::new();
        for purpose in std::iter::once(self.purpose).chain(self.made.iter().map(String::as_str)) {
            let act = act(purpose);
            let can_be_for_less = can_lack || (can_lack_name && purpose == self.purpose);
            if can_be_for_less || store.has_yes_for_more(&act)? {
                acts.push(act);
            }
        }
        Ok(acts)
    }
}

/// Ten random digits, with which somebody without a name can stop this conversation
/// later. Only a code over them is stored.
fn new_reference(change: &Change<'_>, session: &str, party: usize) -> Result<String, Refusal> {
    loop {
        let reference = format!("{:010}", random_below(10_000_000_000)?);
        let value = crate::crypto::base64url(&change.keys.search("reference", &[&reference]));
        let sql = "INSERT OR IGNORE INTO reference (value, session, party) VALUES (?1, ?2, ?3)";
        if change.db.execute(sql, params![value, session, party])? == 1 {
            return Ok(reference);
        }
    }
}
