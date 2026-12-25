// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The contacts of people, which the customer system sends.

use rusqlite::{OptionalExtension as _, params};
use serde::Deserialize;
use serde_json::json;

use super::confirm::{messages_left, search};
use super::{Outcome, Service, name, number};
use crate::clock::from_text;
use crate::crypto::{random, random_name, seal, unseal};
use crate::error::Refusal;
use crate::messages::Message;
use crate::model::{About, Act, ChannelWord, ContactKind, Proof, from_word, word};
use crate::rules_file::RulesFile;
use crate::store::{Filed, Store, is_yes, person_code, person_key};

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

impl Service {
    /// Sets the contacts of a person. The time from which on a contact is known is that
    /// of the server.
    #[expect(clippy::too_many_lines, reason = "each step has to come after the one before it")]
    pub(crate) fn put_person(&self, id: &str, new: &PutPerson) -> Outcome {
        person_id(id)?;
        if new.contacts.len() > MAX_CONTACTS {
            return Err(Refusal::new(400, "too-many", "that are too many contacts"));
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
        let sql = "SELECT staff FROM person WHERE id = ?1";
        let known_person: Option<bool> =
            store.db().query_row(sql, [id], |row| row.get(0)).optional()?;
        let sql = "SELECT id, kind, search, stopped, value FROM contact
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
                });
            }
        }
        // One that a restore left without its value is new again.
        let is = |one: &Known, kind: ContactKind, search: &str| {
            one.kind == kind && one.search == search && one.value.is_some()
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
        for (kind, value, search, confirmed) in &wanted {
            if let Some(old) = kept.iter().find(|one| is(one, *kind, search)) {
                fresh.push((old.id.clone(), None, *confirmed, false));
                continue;
            }
            let contact = random_name("ctc_")?;
            // Whoever wanted no more messages wants none after a change of the file.
            let stopped = ended.iter().any(|one| one.stopped && one.search == *search);
            fresh.push((contact.clone(), Some(value), *confirmed, stopped));
            acts.push(Act::ContactAdded {
                id: contact,
                person: id.to_owned(),
                kind: *kind,
                search: search.clone(),
                time,
            });
        }

        let (notices, copied) = store.stop(now, &acts, |change| {
            if known_person.is_none() {
                let key = seal(&change.keys.fields, "person", &random::<32>()?)?;
                let sql = "INSERT INTO person (id, staff, key) VALUES (?1, ?2, ?3)";
                change.db.execute(sql, params![id, new.staff, key])?;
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
            for one in &ended {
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
        drop(store);
        self.notify(notices);
        Ok(json!({"second_copy": copied}))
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
        person_key(store.db(), &store.keys, id)?;
        Self::held_for(&store, id)?;
        let mut acts = stops_of_lines(&store, &self.settings().rules, id, self.clock.now())?;
        acts.extend(objections_of_lines(&store, id, self.clock.now())?);
        let blanks = store.acts_naming(id)?;
        acts.push(Act::Erase { person: person_code(&store.keys, id), keep, blanks });
        let ((), copied) = store.stop(self.clock.now(), &acts, |_| Ok(()))?;
        let copied = store.rewrite_stops() && copied;
        store.truncate()?;
        Ok(json!({"second_copy": copied}))
    }
}

/// What a person took back also stopped the lines that were taken for them, whatever those
/// had agreed to themselves. The records about the person go with an erasure, so each such
/// line gets a no of its own. It names nobody. Otherwise "stop, and then delete me" would
/// end in a yes.
fn stops_of_lines(
    store: &Store,
    rules: &RulesFile,
    person: &str,
    now: u64,
) -> Result<Vec<Act>, Refusal> {
    let sql = "SELECT session, place FROM party WHERE person = ?1 ORDER BY session, place";
    let mut statement = store.db().prepare(sql)?;
    let lines = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let lines: Vec<(String, usize)> = lines.collect::<Result<_, _>>()?;
    let mut acts = Vec::new();
    for (id, party) in lines {
        let session = store.session(&id)?;
        let records = store.records(&session, None)?;
        let of_line = About::Participant { session: id.clone(), party };
        // The newest yes of the line for each use and recipient.
        let is_newest = |yes: &&Filed| {
            !records.iter().any(|one| {
                one.seq > yes.seq
                    && one.about == of_line
                    && is_yes(one.body.answer)
                    && one.body.purpose == yes.body.purpose
                    && one.body.recipient == yes.body.recipient
            })
        };
        let yeses = records
            .iter()
            .filter(|one| one.about == of_line && is_yes(one.body.answer))
            .filter(is_newest);
        for yes in yeses {
            // As the library judges it: in doubt a no reaches the yes, and one to its source
            // does unless the yes came in a later answer.
            let purposes = rules.with_sources(&yes.body.purpose);
            let reaches = |no: &&Filed| {
                let recipients = (&no.body.recipient, &yes.body.recipient);
                let answers = (no.body.answer(), yes.body.answer());
                let is_own = no.body.purpose == yes.body.purpose;
                let is_later = matches!(answers, (Some(one), Some(other)) if one != other);
                (no.seq > yes.seq || (!is_own && !is_later))
                    && !is_yes(no.body.answer)
                    && no.about.person() == Some(person)
                    && no.about.session().is_none_or(|session| session == id)
                    && purposes.contains(&no.body.purpose.as_str())
                    && !matches!(recipients, (Some(one), Some(other)) if one != other)
            };
            let Some(no) = records.iter().rfind(reaches) else { continue };
            acts.push(Act::No {
                handle: random_name("rec_")?,
                time: store.act_time(now),
                about: of_line.clone(),
                purpose: yes.body.purpose.clone(),
                recipient: yes.body.recipient.clone(),
                answer: no.body.answer,
                prompt: None,
                by: "erasure".to_owned(),
                answer_id: no.body.answer().map(ToOwned::to_owned),
            });
        }
    }
    Ok(acts)
}

/// An open objection for all calls of a person goes with them. Each line that was taken for them
/// gets one of its own, which names nobody.
fn objections_of_lines(store: &Store, person: &str, now: u64) -> Result<Vec<Act>, Refusal> {
    let sql = "SELECT session, place FROM party WHERE person = ?1
        AND EXISTS (SELECT 1 FROM objection WHERE person = ?1 AND overruled IS NULL)
        ORDER BY session, place";
    let mut statement = store.db().prepare(sql)?;
    let lines = statement.query_map([person], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let lines: Vec<(String, usize)> = lines.collect::<Result<_, _>>()?;
    let objection = |(session, party)| {
        let about = About::Participant { session, party };
        Ok(Act::Objection { id: random_name("obj_")?, time: store.act_time(now), about })
    };
    lines.into_iter().map(objection).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::clock::{Clock, to_text};
    use crate::crypto::SigningAlgorithm;
    use crate::model::AnswerWord;
    use crate::service::Places;

    const NOW: u64 = 1_800_000_000_000;

    fn read<T: serde::de::DeserializeOwned>(value: Value) -> T {
        serde_json::from_value(value).expect("a request")
    }

    /// A withdrawal of 0.2 names no answer. A yes of a later answer ends it all the same, for what
    /// is made from the recording too, and an erasure takes it along.
    #[test]
    fn a_no_of_0_2_is_an_answer_of_its_own() {
        let place = std::env::temp_dir().join(format!("consent-old-no-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let places = Places {
            data: place.join("data"),
            stop_log: place.join("stops"),
            rules: place.join("rules.toml"),
            tokens: place.join("tokens.toml"),
        };
        crate::store::init(&places.data, &places.stop_log, SigningAlgorithm::MlDsa65)
            .expect("the directories");
        let rules = "version = 1\noperator = 'Example Bank'\n\
            [purpose.record]\nabout = 'participant'\n[purpose.transcribe]\nabout = 'participant'\n";
        std::fs::write(&places.rules, rules).expect("the rules");
        crate::tokens::create_token(&places.tokens, "x", &[crate::tokens::Right::Ask], false)
            .expect("a token");
        let service = Service::open(&places, None, Clock::new(|| NOW), None).expect("a service");

        service.put_person("per_john", &read(json!({"contacts": []}))).expect("known");
        let new = || {
            let john = json!({"kind": "human", "taken_for": "per_john"});
            let new = service.new_session(&read(json!({"parties": [john]}))).expect("a call");
            new["session"].as_str().expect("a name").to_owned()
        };
        let (call, erased) = (new(), new());
        let press = |call: &str, answers: Value| {
            let body = json!({
                "party": 0, "answers": answers, "by": "key-press", "at": to_text(NOW),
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
            };
            service.store().stop(NOW, &[old], |_| Ok(())).expect("done");
        };
        press(&call, json!({"transcribe": true}));
        stop("rec_old");
        assert_eq!(why(&call, "transcribe"), "source-withdrawn", "the yes is older");
        press(&call, json!({"record": true, "transcribe": true}));
        press(&erased, json!({"transcribe": true}));
        for (call, purpose) in [(&call, "record"), (&call, "transcribe"), (&erased, "transcribe")] {
            assert_eq!(why(call, purpose), Value::Null, "{purpose}");
        }

        // What an erasure copies to the lines stops only what the no did.
        let third = new();
        press(&third, json!({"transcribe": true}));
        stop("rec_old_2");
        press(&erased, json!({"transcribe": true}));
        service.erase("per_john", false).expect("erased");
        assert_eq!(why(&third, "transcribe"), "withdrawn");
        assert_eq!(why(&erased, "transcribe"), Value::Null, "the yes is of a later answer");
        drop(service);
        std::fs::remove_dir_all(&place).expect("removed");
    }
}
