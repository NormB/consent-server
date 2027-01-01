// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The contacts of people, which the customer system sends.

use rusqlite::{OptionalExtension as _, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::confirm::{messages_left, search};
use super::objections::open_objection;
use super::stops::MAX_ENTRIES;
use super::{Outcome, Service, add_unread, name, number};
use crate::clock::from_text;
use crate::crypto::{random, random_name, seal, unseal};
use crate::error::Refusal;
use crate::messages::Message;
use crate::model::{About, Act, ChannelWord, ContactKind, Proof, from_word, word};
use crate::store::{Store, lines_of, lines_to_keep, noes_of_line, person_code};

const MAX_CONTACTS: usize = 16;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PutPerson {
    /// Somebody who works for the operator.
    #[serde(default)]
    staff: bool,
    /// All contacts of this person. One that is not here ends.
    contacts: Vec<NewContact>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewContact {
    kind: ContactKind,
    value: String,
    /// When it was last confirmed to be this person's. Without this: now.
    confirmed: Option<String>,
}

struct Known {
    id: String,
    kind: ContactKind,
    search: String,
    stopped: bool,
    value: Option<Vec<u8>>,
    /// It is from a backup.
    unsure: bool,
}

/// The id of a person is in the address of a request, so it has a small set of
/// characters.
fn person_id(id: &str) -> Result<(), Refusal> {
    let good = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-');
    if (1..=64).contains(&id.len()) && id.bytes().all(good) {
        return Ok(());
    }
    let text = "the id of a person is 1 to 64 letters, digits, _, . and -, and says nothing by \
                itself";
    Err(Refusal::new(400, "bad-person", text))
}

/// Whether a dispute about everything that is in their name is open.
fn has_dispute_about_all(store: &Store, person: &str) -> Result<bool, Refusal> {
    let sql = "SELECT EXISTS (SELECT 1 FROM dispute WHERE person = ?1 AND session IS NULL
        AND closed IS NULL)";
    Ok(store.db().query_row(sql, [person], |row| row.get(0))?)
}

/// Somebody said NO from a number that nobody had then.
fn dispute_about_all(person: &str, time: u64) -> Result<Act, Refusal> {
    Ok(Act::Dispute {
        id: random_name("dis_")?,
        time,
        person: Some(person.to_owned()),
        session: None,
        party: 0,
        refused: Vec::new(),
        lines: Vec::new(),
        heard: None,
        through: None,
    })
}

impl Service {
    /// Sets the contacts of a person. The time from which on a contact is known is that
    /// of the server.
    #[expect(clippy::too_many_lines, reason = "each step has to come after the one before it")]
    pub(crate) fn put_person(&self, id: &str, new: &PutPerson) -> Outcome {
        person_id(id)?;
        if new.contacts.len() > MAX_CONTACTS {
            return Err(Refusal::new(400, "too-many", "there are too many contacts"));
        }
        let now = self.clock.now();
        let mut store = self.store();
        let mut wanted = Vec::new();
        for contact in &new.contacts {
            let value = if contact.kind == ContactKind::App {
                name("value", &contact.value, 256)?;
                contact.value.clone()
            } else {
                number(&contact.value)?
            };
            let confirmed = match &contact.confirmed {
                Some(text) => from_text(text).filter(|time| *time <= now).ok_or_else(|| {
                    Refusal::new(400, "bad-time", "confirmed: this is no time of the past")
                })?,
                None => now,
            };
            let search = search(&store.keys, &value);
            if wanted.iter().any(|(_, _, other, _): &(_, _, String, _)| *other == search) {
                return Err(Refusal::new(400, "twice", "a contact is there twice"));
            }
            wanted.push((contact.kind, value, search, confirmed));
        }
        store.can_remove()?;
        let mark = store.any_mark_of(id)?;
        let unsure = mark.as_ref().is_some_and(|mark| mark.unsure);
        let sql = "SELECT staff FROM person WHERE id = ?1";
        let known_person: Option<bool> =
            store.db().query_row(sql, [id], |row| row.get(0)).optional()?;
        let sql = "SELECT id, kind, search, stopped, value, unsure FROM contact
            WHERE person = ?1 AND ended IS NULL";
        let mut known = Vec::new();
        {
            let mut statement = store.db().prepare(sql)?;
            let mut rows = statement.query([id])?;
            while let Some(row) = rows.next()? {
                known.push(Known {
                    id: row.get(0)?,
                    kind: from_word(&row.get::<_, String>(1)?)?,
                    search: row.get(2)?,
                    stopped: row.get(3)?,
                    value: row.get(4)?,
                    unsure: row.get(5)?,
                });
            }
        }
        // One that a restore left without its value is new again, and so is one of a backup of
        // which nobody knows what came after it.
        let is = |one: &Known, kind: ContactKind, search: &str| {
            one.kind == kind && one.search == search && one.value.is_some() && !one.unsure
        };
        // Too late and never too early: the contact counts only some days after this.
        let time = now.max(store.head.time);
        let (kept, ended): (Vec<_>, Vec<_>) = known
            .into_iter()
            .partition(|one| wanted.iter().any(|(kind, _, search, _)| is(one, *kind, search)));
        let mut acts: Vec<_> =
            ended.iter().map(|one| Act::ContactEnded { id: one.id.clone(), time }).collect();
        if known_person == Some(true) && !new.staff {
            acts.push(Act::NoStaff { person: id.to_owned() });
        }
        let mut fresh = Vec::new();
        let kept_numbers = store.numbers_kept()?;
        let waits = !kept_numbers.is_empty() && store.has_waiting(Some(id))?;
        let mut says_no = false;
        let mut done = Vec::new();
        for (kind, value, search, confirmed) in &wanted {
            if let Some(old) = kept.iter().find(|one| is(one, *kind, search)) {
                fresh.push((old.id.clone(), None, *confirmed, false));
                continue;
            }
            let contact = random_name("ctc_")?;
            // Whoever wanted no more messages wants none after a change of the file.
            let mut has_stopped = false;
            for (number, _, no) in kept_numbers.iter().filter(|(_, from, _)| from == search) {
                (says_no, has_stopped) = (says_no || *no, has_stopped || !no);
                // It can be the number of somebody else who waits.
                if !waits {
                    done.push(*number);
                }
            }
            let stopped = has_stopped
                || store.is_stopped(search)?
                || mark.as_ref().is_some_and(|mark| mark.stopped);
            fresh.push((contact.clone(), Some(value), *confirmed, stopped));
            let person = Some(id.to_owned());
            let stop = stopped.then(|| Act::ContactStopped { id: contact.clone(), person });
            acts.push(Act::ContactAdded {
                id: contact,
                person: id.to_owned(),
                kind: *kind,
                search: search.clone(),
                time,
            });
            acts.extend(stop);
        }
        if says_no {
            acts.push(dispute_about_all(id, time)?);
        }
        // After what they say, so that it is said again if only the first of these acts are written.
        if !done.is_empty() {
            acts.push(Act::Aged { blanks: done });
        }
        // What a release could not do for them. The stop log can have a part of it from a request that was
        // cut off, and no file.
        let is_new = known_person.is_none();
        if let Some(mark) = mark.filter(|_| is_new) {
            acts.extend(store.acts_of_mark(id, &mark, &self.settings().rules.purposes(), now)?);
        }
        if has_dispute_about_all(&store, id)? {
            acts.retain(|act| !matches!(act, Act::Dispute { .. }));
        }

        let asked_again = is_new && store.mark_of(id)?.is_some();
        let (notices, copied) = store.stop(now, &acts, |change| {
            if known_person.is_none() {
                let key = seal(&change.keys.fields, "person", &random::<32>()?)?;
                let sql = "INSERT INTO person (id, staff, key, unsure) VALUES (?1, ?2, ?3, ?4)";
                change.db.execute(sql, params![id, new.staff, key, unsure])?;
            }
            change
                .db
                .execute("UPDATE person SET staff = ?2 WHERE id = ?1", params![id, new.staff])?;
            let key = change.person_key(id)?;
            for (contact, value, confirmed, stopped) in &fresh {
                if let Some(value) = value {
                    let value = seal(&key, "contact", value.as_bytes())?;
                    let sql = "UPDATE contact SET value = ?2, stopped = ?3 WHERE id = ?1";
                    change.db.execute(sql, params![contact, value, stopped])?;
                }
                let sql = "UPDATE contact SET confirmed = max(confirmed, ?2) WHERE id = ?1";
                change.db.execute(sql, params![contact, confirmed])?;
            }
            // The one who had it hears of it, and can say "that was not me".
            let mut notices = Vec::new();
            let is_back =
                |one: &&Known| wanted.iter().any(|(_, _, search, _)| *search == one.search);
            // Of one from a backup nobody knows whether it wanted no more messages since.
            for one in ended.iter().filter(|one| !is_back(one) && !one.unsure) {
                let (Some(channel), Some(value), false) =
                    (one.kind.channel(), &one.value, one.stopped)
                else {
                    continue;
                };
                if self.messages.is_none() || !messages_left(change, id)? {
                    continue;
                }
                let value = unseal(&key, "contact", value)?;
                notices.push((channel, String::from_utf8_lossy(&value).into_owned()));
                let sql = "INSERT INTO asked (id, time, ends, session, party, person, contact,
                    channel, items, secret, state)
                    VALUES (?1, ?2, ?2, NULL, 0, ?3, ?4, ?5, ?6, '', 'notice')";
                let nothing = json!([{"items": [], "link": false, "rules": 0}, Proof::StaffLogin]);
                let asked = random_name("con_")?;
                change.db.execute(
                    sql,
                    params![asked, change.now, id, one.id, word(&channel), nothing.to_string()],
                )?;
            }
            Ok(notices)
        })?;
        // Staff have to know why no message goes there.
        let mut stopped = Vec::new();
        for (place, (_, _, search, _)) in wanted.iter().enumerate() {
            if store.is_stopped(search)? {
                stopped.push(place);
            }
        }
        drop(store);
        self.notify(notices);
        let mut answer = json!({"second_copy": copied});
        if !stopped.is_empty() {
            answer["stopped"] = stopped.into();
        }
        if asked_again {
            answer["ask_again"] = true.into();
        }
        Ok(answer)
    }

    fn notify(&self, notices: Vec<(ChannelWord, String)>) {
        let settings = self.settings();
        let operator = settings.rules.operator.as_deref();
        let (Some(messages), Some(operator)) = (&self.messages, operator) else { return };
        for (channel, contact) in notices {
            let channel = if channel == ChannelWord::App { "app" } else { "text-message" };
            let text = format!(
                "{operator}: this contact was taken out of your file. If that was not you, reply NO."
            );
            if let Err(error) = messages.send(&Message { channel, contact, text }) {
                eprintln!("consent-server: {error}");
            }
        }
    }

    /// Removes a person. With `keep` the journal can still show that somebody agreed,
    /// and not who.
    pub(crate) fn erase(&self, id: &str, keep: bool) -> Outcome {
        let mut store = self.store();
        store.can_remove()?;
        // A newer copy can have somebody whom a release took off file.
        if !store.knows(id)? && store.any_mark_of(id)?.is_none() {
            return Err(Refusal::new(404, "unknown-person", "there is no such person"));
        }
        Self::held_for(&store, id)?;
        // What a person took back also stopped the lines that were taken for them, whatever those
        // had agreed to. The records about the person go now, so each line gets a no of its own.
        // Otherwise "stop, and then delete me" would end in a yes.
        let (mut acts, now) = (Vec::new(), self.clock.now());
        let lines = lines_of(store.db(), id)?;
        for (call, place) in &lines_to_keep(store.db(), id)? {
            let call = store.session(call)?;
            acts.extend(noes_of_line(&store.view(), &call, *place, id, None, now)?);
        }
        acts.extend(objections_of_lines(&store, id, lines, now)?);
        let calls = calls_left(&store, id)?;
        acts.push(store.erasure(id, person_code(&store.keys, id), keep)?);
        let ((), copied) = store.stop(self.clock.now(), &acts, |_| Ok(()))?;
        let copied = store.clear()? && copied;
        let mut answer = json!({"second_copy": copied});
        answer["count"] = calls.len().into();
        answer["calls"] = calls.into_iter().take(MAX_ENTRIES).collect();
        add_unread(&store, &mut answer);
        Ok(answer)
    }
}

/// The calls of a person, for whoever has to look for files elsewhere: who records each one by its
/// report, and who was told yes. After the erasure nothing here can say which they were.
fn calls_left(store: &Store, person: &str) -> Result<Vec<Value>, Refusal> {
    let sql = "SELECT DISTINCT used_by FROM decision WHERE session = ?1 ORDER BY used_by";
    let mut statement = store.db().prepare_cached(sql)?;
    let mut calls = Vec::new();
    for call in store.calls_of(person)? {
        let used_by = statement.query_map([&call.session], |row| row.get::<_, String>(0))?;
        let used_by = used_by.collect::<Result<Vec<_>, _>>()?;
        calls.push(json!({"session": call.session, "recorder": call.recorder, "used_by": used_by}));
    }
    Ok(calls)
}

/// An open objection for all calls of a person goes with them. Each line that was taken for them
/// and has none gets one of its own, which names nobody.
fn objections_of_lines(
    store: &Store,
    person: &str,
    lines: Vec<(String, usize)>,
    now: u64,
) -> Result<Vec<Act>, Refusal> {
    if open_objection(store, &About::Person { person: person.to_owned(), session: None })?.is_none()
    {
        return Ok(Vec::new());
    }
    let mut acts = Vec::new();
    for (session, party) in lines {
        let about = About::Participant { session, party };
        if open_objection(store, &about)?.is_none() {
            let id = random_name("obj_")?;
            acts.push(Act::Objection { id, time: store.act_time(now), about });
        }
    }
    Ok(acts)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering::SeqCst};

    use serde_json::{Value, json};

    use super::*;
    use crate::clock::{Clock, to_text};
    use crate::crypto::SigningAlgorithm;
    use crate::model::AnswerWord;
    use crate::service::Places;

    const NOW: u64 = 1_800_000_000_000;
    /// Whoever says yes takes some time for it.
    static LATER: AtomicU64 = AtomicU64::new(0);

    fn read<T: serde::de::DeserializeOwned>(value: Value) -> T {
        serde_json::from_value(value).expect("a request")
    }

    fn places(place: &std::path::Path) -> Places {
        Places {
            data: place.join("data"),
            stop_log: place.join("stops"),
            rules: place.join("rules.toml"),
            tokens: place.join("tokens.toml"),
        }
    }

    fn open(place: &std::path::Path) -> Service {
        let clock = Clock::new(|| NOW + LATER.load(SeqCst));
        Service::open(&places(place), None, clock, None).expect("a service")
    }

    /// A server with its files, and rules for three purposes.
    fn service(name: &str) -> (std::path::PathBuf, Service) {
        let place =
            std::env::temp_dir().join(format!("consent-people-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let places = places(&place);
        crate::store::init(&places.data, &places.stop_log, SigningAlgorithm::MlDsa65)
            .expect("the directories");
        let rules = "version = 1\noperator = 'Example Bank'\n\
            [purpose.record]\nabout = 'participant'\n[purpose.transcribe]\nabout = 'participant'\n\
            [purpose.train]\nabout = 'person'\nlevel = 0\nallow_weak = true\n";
        std::fs::write(&places.rules, rules).expect("the rules");
        crate::tokens::create_token(&places.tokens, "x", &[crate::tokens::Right::Ask], false, None)
            .expect("a token");
        let service = open(&place);
        (place, service)
    }

    /// The other volume is gone. Whoever says the same again hears that too.
    #[test]
    fn a_repeated_no_says_that_its_second_copy_is_missing() {
        let (place, service) = service("no-copy");
        service.put_person("per_john", &read(json!({"contacts": []}))).expect("known");
        let new = service.new_session("x", &read(json!({"parties": [{"kind": "human"}]})));
        let new = new.expect("a call");
        let call = new["session"].as_str().expect("a name");
        let no = || {
            let body = json!({"party": 0, "answers": {"record": false}, "by": "key-press"});
            service.answers(call, &read(body)).expect("filed")["second_copy"].clone()
        };
        let name = || {
            let body = read(json!({"taken_for": "per_john"}));
            service.change_party(call, 0, &body).expect("known")["second_copy"].clone()
        };
        assert_eq!([no(), no()], [true, true]);
        service.store().break_stop_log();
        assert_eq!([name(), name(), no(), no()], [false; 4]);
        drop(service);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// The no that a line keeps for "a summary" says nothing of who it was, here, in the stop log and
    /// after a restore. What the other person said stays as it is.
    #[test]
    fn what_a_line_keeps_of_somebody_erased_names_nobody() {
        let (place, service) = service("less-erased");
        for person in ["per_john", "per_jane"] {
            service.put_person(person, &read(json!({"contacts": []}))).expect("known");
        }
        let line = |person: &str, number: &str| json!({"kind": "human", "taken_for": person, "number": number});
        let lines = [line("per_john", "+15550100"), line("per_jane", "+15550111")];
        let new = service.new_session("x", &read(json!({"parties": lines}))).expect("a call");
        let call = new["session"].as_str().expect("a name").to_owned();
        drop(service);
        let copy = |from: &str, to: &str| {
            let _ = std::fs::remove_dir_all(place.join(to));
            std::fs::create_dir(place.join(to)).expect("a directory");
            for file in std::fs::read_dir(place.join(from)).expect("files") {
                let file = file.expect("a file");
                std::fs::copy(file.path(), place.join(to).join(file.file_name())).expect("copied");
            }
        };
        copy("data", "older");

        let mut service = open(&place);
        for party in [0, 1] {
            let time = NOW + 11_000 + LATER.fetch_add(11_000, SeqCst);
            let body = json!({
                "party": party, "answers": {"train": true}, "detail": "summary",
                "by": "key-press", "at": to_text(time),
                "prompt": {"id": "p", "version": 1, "language": "en"},
            });
            service.answers(&call, &read(body)).expect("filed");
        }
        let code = person_code(&service.store().keys, "per_john");
        service.erase("per_john", false).expect("erased");
        for stage in ["erased", "restored"] {
            if stage == "restored" {
                drop(service);
                copy("older", "data");
                service = open(&place);
            }
            let store = service.store();
            let (mut texts, mut kept) = (String::new(), Vec::new());
            let see = |_, act: Act| {
                // Only this one says whom a copy has to erase, by a code.
                if !matches!(act, Act::Erase { .. }) {
                    texts += &serde_json::to_string(&act).expect("a text");
                }
                if let Act::No { about, purpose, .. } = act {
                    kept.push((about.party(), purpose));
                }
                true
            };
            store.see_acts(see).expect("the acts");
            assert_eq!(kept, [(Some(0), "train".to_owned())], "{stage}");
            let sql = "SELECT coalesce(group_concat(body), '') FROM event";
            let journal: String = store.db().query_row(sql, [], |row| row.get(0)).expect("read");
            texts += &journal;
            for trace in ["per_john", "+15550100", code.as_str()] {
                assert!(!texts.contains(trace), "{stage}: {trace} in {texts}");
            }
            let count = |which: &str| -> u64 {
                let sql = format!("SELECT count(*) FROM record WHERE {which}");
                store.db().query_row(&sql, [], |row| row.get(0)).expect("a number")
            };
            assert_eq!(count("party = 0 AND person IS NULL"), 1, "{stage}");
            assert_eq!(count("party = 1"), 0, "{stage}: nothing of hers changed");
            // The copy is from before her yes.
            assert_eq!(count("person = 'per_jane'"), u64::from(stage == "erased"), "{stage}");
        }
        drop(service);
        std::fs::remove_dir_all(&place).expect("removed");
    }

    /// A withdrawal of 0.2 names no answer. A yes of a later answer ends it all the same, for what
    /// is made from the recording too, and an erasure takes it along.
    #[test]
    fn a_no_of_0_2_is_an_answer_of_its_own() {
        let (place, service) = service("old-no");
        service.put_person("per_john", &read(json!({"contacts": []}))).expect("known");
        let new = || {
            let john = json!({"kind": "human", "taken_for": "per_john"});
            let new = service.new_session("x", &read(json!({"parties": [john]}))).expect("a call");
            new["session"].as_str().expect("a name").to_owned()
        };
        let (call, erased) = (new(), new());
        let press = |call: &str, answers: Value| {
            let time = NOW + 11_000 + LATER.fetch_add(11_000, SeqCst);
            let body = json!({
                "party": 0, "answers": answers, "by": "key-press", "at": to_text(time),
                "prompt": {"id": "p", "version": 1, "language": "en"},
            });
            service.answers(call, &read(body)).expect("filed");
        };
        let why = |call: &str, purpose: &str| {
            let ask = json!({"purpose": purpose, "session": call, "used_by": "x"});
            service.ask("x", &read(ask)).expect("an answer")["reasons"][0]["code"].clone()
        };
        let stop = |handle: &str| {
            let old = Act::No {
                handle: handle.to_owned(),
                time: NOW,
                about: About::Person { person: "per_john".to_owned(), session: None },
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
            service.store().stop(NOW, &[old], |_| Ok(())).expect("done");
        };
        press(&call, json!({"transcribe": true}));
        stop("rec_old");
        assert_eq!(why(&call, "transcribe"), "source-withdrawn", "the yes is older");
        press(&call, json!({"record": true, "transcribe": true}));
        press(&erased, json!({"record": true, "transcribe": true}));
        for (call, purpose) in [(&call, "record"), (&call, "transcribe"), (&erased, "transcribe")] {
            assert_eq!(why(call, purpose), Value::Null, "{purpose}");
        }

        // What an erasure copies to the lines stops only what the no did.
        let third = new();
        press(&third, json!({"transcribe": true}));
        stop("rec_old_2");
        press(&erased, json!({"record": true, "transcribe": true}));
        service.erase("per_john", false).expect("erased");
        assert_eq!(why(&third, "transcribe"), "source-withdrawn");
        assert_eq!(why(&erased, "transcribe"), Value::Null, "the yes is of a later answer");
        drop(service);
        std::fs::remove_dir_all(&place).expect("removed");
    }
}
