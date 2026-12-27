// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Level 2: a code that is spoken in the call, and a word that only the message to a
//! known contact has. Both have to come back from that contact.

use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::sessions::{ScopeWord, replaced};
use super::{Outcome, Service, ago_s, number, party, purpose, recipient, too_old};
use crate::crypto::{StoreKeys, base64url, is_equal, random, random_below, random_name, unseal};
use crate::error::Refusal;
use crate::messages::Message;
use crate::model::{
    About, Act, AnswerWord, Body, ChannelWord, ContactKind, DAY_MS, DetailWord, KindWord, MAX_DAYS,
    PromptWord, Proof, Refused, Times, from_word, word,
};
use crate::rules_file::RulesFile;
use crate::store::{Change, Filing, Store, person_key};

/// How long a code and its word are good, in milliseconds, and for how many tries.
const LIFE_MS: u64 = 10 * 60 * 1000;
const TRIES: u32 = 5;
/// How many messages a person gets in an hour.
const MESSAGES_PER_HOUR: u64 = 3;
const HOUR_MS: u64 = 60 * 60 * 1000;
/// Without letters and digits that look alike.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// How long a contact has to be on file before a call, and how long ago it can have
/// been confirmed.
const UNCHANGED_MS: u64 = 7 * DAY_MS;
const CONFIRMED_MS: u64 = 365 * DAY_MS;
/// How long after a message its NO still says "that was not me".
const NO_MS: u64 = DAY_MS;

/// The most uses in one message.
const MAX_ITEMS: usize = 8;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Confirm {
    party: usize,
    #[serde(default)]
    items: Vec<Item>,
    /// "Treat this call as yours": then what the person agreed to for all calls counts
    /// for this one too.
    #[serde(default)]
    link: bool,
    /// `text-message` and `app` are chosen by the server. With `new-call` the operator
    /// calls the person.
    channel: Option<ChannelWord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    purpose: String,
    recipient: Option<String>,
    scope: Option<ScopeWord>,
    detail: Option<DetailWord>,
}

/// What was shown, as it is stored until the answer comes.
#[derive(Debug, Serialize, Deserialize)]
struct Shown {
    items: Vec<Item>,
    link: bool,
    rules: u64,
}

/// An answer that came back from a contact.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reply {
    channel: ChannelWord,
    from: String,
    text: String,
}

/// How a contact is found.
pub(super) fn search(keys: &StoreKeys, contact: &str) -> String {
    base64url(&keys.search("contact", &[contact]))
}

fn secret(keys: &StoreKeys, id: &str, word: &str, code: &str) -> String {
    base64url(&keys.search("asked", &[id, word, code]))
}

/// The contact that is asked. Whoever asks for the confirmation does not hear of it.
struct Chosen {
    id: String,
    channel: ChannelWord,
    value: String,
    evidence: Proof,
}

/// The best contact of `person` that says something about them.
fn choose(
    store: &Store,
    person: &str,
    calling: Option<&str>,
    began: u64,
    now: u64,
    new_call: bool,
) -> Result<Option<Chosen>, Refusal> {
    let sql = "SELECT id, kind, value, search, since, confirmed FROM contact c
        WHERE person = ?1 AND ended IS NULL AND NOT stopped AND value IS NOT NULL
            AND since <= ?2 AND confirmed >= ?3
            AND NOT EXISTS (SELECT 1 FROM contact o
                WHERE o.search = c.search AND o.person != c.person AND o.ended IS NULL)
        ORDER BY kind = 'app' DESC, confirmed DESC";
    let mut statement = store.db().prepare_cached(sql)?;
    let (before, after) = (began.saturating_sub(UNCHANGED_MS), now.saturating_sub(CONFIRMED_MS));
    let mut rows = statement.query(params![person, before, after])?;
    while let Some(row) = rows.next()? {
        let kind: ContactKind = from_word(&row.get::<_, String>(1)?)?;
        let channel = match kind.channel() {
            Some(ChannelWord::App) if new_call => continue,
            Some(_) if new_call => ChannelWord::NewCall,
            Some(channel) => channel,
            None => continue,
        };
        let key = person_key(store.db(), &store.keys, person)?;
        let value = unseal(&key, "contact", &row.get::<_, Vec<u8>>(2)?)?;
        let search: String = row.get(3)?;
        return Ok(Some(Chosen {
            id: row.get(0)?,
            channel,
            value: String::from_utf8_lossy(&value).into_owned(),
            evidence: Proof::Confirmation {
                channel,
                times: Times::new(
                    began.saturating_sub(row.get(4)?) / 1000,
                    ago_s(row.get(5)?, now),
                ),
                same_number: calling == Some(&search),
            },
        }));
    }
    Ok(None)
}

/// One line that says what is asked for.
fn show(rules: &RulesFile, shown: &Shown) -> Result<String, Refusal> {
    let mut parts = Vec::new();
    for item in &shown.items {
        let purpose = purpose(&item.purpose)?;
        let mut text = rules.text(&purpose).to_owned();
        if let Some(recipient) = &item.recipient {
            text.push_str(" with ");
            text.push_str(rules.recipient(recipient));
        }
        if item.detail == Some(DetailWord::Summary) {
            text += " (a summary only)";
        }
        text += match item.scope {
            Some(ScopeWord::All) => ", for this conversation and all your later ones",
            _ => ", for this conversation",
        };
        parts.push(text);
    }
    if shown.link {
        parts.push("treat this call as yours".to_owned());
    }
    Ok(parts.join("; "))
}

/// The channel as a message names it.
const fn channel_name(channel: ChannelWord) -> &'static str {
    match channel {
        ChannelWord::App => "app",
        ChannelWord::TextMessage => "text-message",
        ChannelWord::NewCall => "new-call",
    }
}

/// Counts the messages of the last hour to a person.
pub(super) fn messages_left(change: &Change<'_>, person: &str) -> Result<bool, Refusal> {
    let sql = "SELECT count(*) FROM asked WHERE person = ?1 AND time > ?2";
    let since = change.now.saturating_sub(HOUR_MS);
    let sent: u64 = change.db.query_row(sql, params![person, since], |row| row.get(0))?;
    Ok(sent < MESSAGES_PER_HOUR)
}

/// What a contact sent, without case, marks and spaces.
enum Said {
    No,
    /// The words with which people end text messages.
    Stop,
    Other(String),
}

fn read(text: &str) -> Said {
    let text: String = text
        .chars()
        .take(200)
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { ' ' })
        .collect();
    let words: Vec<_> = text.split_whitespace().collect();
    match words[..] {
        ["NO", ..] => Said::No,
        ["STOP" | "QUIT" | "END" | "REVOKE" | "OPTOUT" | "CANCEL" | "UNSUBSCRIBE", ..]
        | ["OPT", "OUT", ..] => Said::Stop,
        _ => Said::Other(words.concat()),
    }
}

fn read_items(text: &str) -> Result<(Shown, Proof), Refusal> {
    Ok(serde_json::from_str(text)
        .map_err(|error| crate::Error::new(crate::json_error::problem(&error)))?)
}

/// What was made of the text of a contact: `None` for no and for stop, or the letters and
/// digits that are compared with the word and the code. Reads the text as the uses that a
/// question named, too.
#[cfg(fuzzing)]
pub(crate) fn fuzz(text: &str) -> Option<String> {
    let _ = read_items(text);
    match read(text) {
        Said::Other(text) => Some(text),
        Said::No | Said::Stop => None,
    }
}

/// A question to a contact.
struct Asked {
    id: String,
    session: Option<String>,
    party: usize,
    person: String,
    contact: String,
    shown: Shown,
    evidence: Proof,
}

impl Service {
    /// Asks a contact of the person that a line is taken for. The caller gets the code
    /// to speak, and nothing else: not the contact, not the word, not the answer.
    #[expect(clippy::too_many_lines, reason = "each step has to come after the one before it")]
    pub(crate) fn confirm(&self, id: &str, new: &Confirm) -> Outcome {
        let settings = self.settings();
        let rules = &settings.rules;
        if new.items.len() > MAX_ITEMS || (new.items.is_empty() && !new.link) {
            let text = format!("items: there are 1 to {MAX_ITEMS}, or link is true");
            return Err(Refusal::new(400, "bad-items", text));
        }
        for item in &new.items {
            recipient(item.recipient.as_deref())?;
            if rules.rules.get(&purpose(&item.purpose)?).is_none() {
                let text = format!("{}: the rules do not name this purpose", item.purpose);
                return Err(Refusal::new(400, "purpose-not-configured", text));
            }
        }
        let new_call = match new.channel {
            None => false,
            Some(ChannelWord::NewCall) => true,
            Some(_) => {
                let text = "channel: only new-call can be chosen";
                return Err(Refusal::new(400, "bad-channel", text));
            }
        };
        let Some(operator) = &rules.operator else {
            let text = "the file of rules has no operator, and a message has to say who asks";
            return Err(Refusal::new(409, "no-operator", text));
        };
        let Some(messages) = &self.messages else {
            let text = "the server was started without a message command";
            return Err(Refusal::new(409, "no-messages", text));
        };
        let shown =
            Shown { items: new.items.clone(), link: new.link, rules: rules.rules.version() };
        let what = show(rules, &shown)?;

        let mut store = self.store();
        let now = self.clock.now();
        let session = store.session(id)?;
        too_old(&session)?;
        let line = party(&session, new.party)?;
        if line.kind != KindWord::Human {
            return Err(Refusal::new(409, "not-a-person", "a program can give no consent"));
        }
        let Some(person) = line.person.clone() else {
            return Err(Refusal::new(409, "no-person", "nobody said who is on this line"));
        };
        let calling = line.number.as_deref();
        let Some(chosen) = choose(&store, &person, calling, session.began, now, new_call)? else {
            let text = "this person has no contact that is their own, known for 7 days before the \
                        call, confirmed in the last year, and not stopped";
            return Err(Refusal::new(409, "no-contact", text));
        };
        let code = format!("{:06}", random_below(1_000_000)?);
        // 32 letters: each has as many of the 256 bytes.
        let letters: [u8; 4] = random()?;
        let letters = letters.map(|byte| char::from(LETTERS[usize::from(byte % 32)]));
        let word_: String = if new_call { String::new() } else { letters.iter().collect() };
        let asked = random_name("con_")?;
        let text = if new_call {
            format!(
                "{operator}: somebody on the phone with us wants this, as you: {what}. If this is \
                 you, key in the six digits that you hear in the other call. If not, say no."
            )
        } else {
            format!(
                "{operator}: somebody on the phone with us wants this, as you: {what}. If this is \
                 you, reply {word_} and the six digits you hear in the call. If not, reply NO."
            )
        };
        store.change(now, |change| {
            if !messages_left(change, &person)? {
                let text = "this person got 3 messages in the last hour";
                return Err(Refusal::new(429, "too-many-messages", text));
            }
            let sql = "INSERT INTO asked (id, time, ends, session, party, person, contact,
                channel, items, secret, state)
                VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'waiting')";
            let items = json!([shown, chosen.evidence]).to_string();
            let secret = secret(change.keys, &asked, &word_, &code);
            let ends = change.now + LIFE_MS;
            change.db.execute(
                sql,
                params![
                    asked,
                    change.now,
                    ends,
                    id,
                    new.party,
                    person,
                    chosen.id,
                    word(&chosen.channel),
                    items,
                    secret
                ],
            )?;
            let text = json!({"channel": chosen.channel, "shown": shown});
            change.event("asked", &text)?;
            Ok(())
        })?;
        drop(store);

        let message =
            Message { channel: channel_name(chosen.channel), contact: chosen.value, text };
        if let Err(error) = messages.send(&message) {
            eprintln!("consent-server: {error}");
            self.store().change(self.clock.now(), |change| {
                let sql = "UPDATE asked SET state = 'failed' WHERE id = ?1 AND state = 'waiting'";
                change.db.execute(sql, [&asked])?;
                Ok(())
            })?;
            return Err(Refusal::new(502, "message-not-sent", "the message could not be sent"));
        }
        let ends = crate::clock::to_text(now + LIFE_MS);
        Ok(json!({"confirmation": asked, "code": code, "ends": ends}))
    }

    /// Whether a contact has confirmed. Nothing else is said, not even that it answered.
    pub(crate) fn confirmation(&self, session: &str, id: &str) -> Outcome {
        let store = self.store();
        let sql = "SELECT state = 'confirmed' FROM asked WHERE id = ?1 AND session = ?2";
        let found = store.db().query_row(sql, [id, session], |row| row.get::<_, bool>(0));
        let confirmed = found.optional()?.ok_or_else(|| {
            Refusal::new(404, "unknown-confirmation", "there is no such confirmation")
        })?;
        Ok(json!({"confirmed": confirmed}))
    }

    /// An answer of a contact, which the message program of the operator delivers.
    pub(crate) fn reply(&self, reply: &Reply) -> Outcome {
        let from = match reply.channel {
            ChannelWord::App => reply.from.clone(),
            ChannelWord::TextMessage | ChannelWord::NewCall => number(&reply.from)?,
        };
        let mut store = self.store();
        let from = search(&store.keys, &from);
        let now = self.clock.now();
        match read(&reply.text) {
            Said::Stop => {
                // One that was stopped already needs no second act.
                let sql = "SELECT id FROM contact WHERE search = ?1 AND ended IS NULL
                    AND NOT stopped";
                let mut statement = store.db().prepare(sql)?;
                let ids = statement.query_map([&from], |row| row.get::<_, String>(0))?;
                let ids = ids.collect::<Result<Vec<_>, _>>()?;
                drop(statement);
                let acts: Vec<_> = ids.into_iter().map(|id| Act::ContactStopped { id }).collect();
                if !acts.is_empty() {
                    store.stop(now, &acts, |_| Ok(()))?;
                }
                Ok(json!({"result": "stopped"}))
            }
            Said::No => {
                let sql = "SELECT a.session, a.party, a.person, a.items FROM asked a
                    JOIN contact c ON c.id = a.contact
                    WHERE c.search = ?1 AND a.channel = ?2 AND a.time > ?3 AND a.state != 'no'
                    ORDER BY a.time";
                let mut statement = store.db().prepare(sql)?;
                let since = store.act_time(now).saturating_sub(NO_MS);
                let rows = statement
                    .query_map(params![from, word(&reply.channel), since], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })?;
                let asked: Vec<(Option<String>, usize, String, String)> =
                    rows.collect::<Result<_, _>>()?;
                drop(statement);
                if asked.is_empty() {
                    return Ok(json!({"result": "nothing-asked"}));
                }
                let mut acts = Vec::new();
                for (session, party, person, items) in asked {
                    let id = random_name("dis_")?;
                    // What was asked for is refused, so that a later yes in this call
                    // does not count before somebody has looked.
                    let mut refused = Vec::new();
                    if session.is_some() {
                        // If they cannot be read, the dispute alone stops it.
                        let items =
                            read_items(&items).map_or_else(|_| Vec::new(), |(it, _)| it.items);
                        for Item { purpose, recipient, .. } in items {
                            let handle = random_name("rec_")?;
                            refused.push(Refused { handle, purpose, recipient });
                        }
                    }
                    let person = Some(person);
                    acts.push(Act::Dispute {
                        id,
                        time: store.act_time(now),
                        person,
                        session,
                        party,
                        refused,
                        lines: Vec::new(),
                    });
                }
                store.stop(now, &acts, |change| {
                    let sql = "UPDATE asked SET state = 'no' WHERE time > ?2 AND contact IN
                        (SELECT id FROM contact WHERE search = ?1)";
                    change.db.execute(sql, params![from, since])?;
                    Ok(())
                })?;
                Ok(json!({"result": "disputed"}))
            }
            Said::Other(text) => self.confirmed(&mut store, &from, reply.channel, &text),
        }
    }

    /// Looks whether the word and the code are those of a question that waits.
    fn confirmed(
        &self,
        store: &mut Store,
        from: &str,
        channel: ChannelWord,
        text: &str,
    ) -> Outcome {
        let now = self.clock.now();
        let sql = "SELECT a.id, a.session, a.party, a.person, a.contact, a.items, a.secret
            FROM asked a JOIN contact c ON c.id = a.contact
            WHERE c.search = ?1 AND c.ended IS NULL AND NOT c.stopped AND a.channel = ?2
                AND a.state = 'waiting' AND a.ends > ?3 AND a.tries < ?4 ORDER BY a.time";
        // The word first or the code first. In a call there is no word.
        let forms: Vec<(&str, &str)> = match (channel, text.len()) {
            (ChannelWord::NewCall, 6) => vec![("", text)],
            (ChannelWord::App | ChannelWord::TextMessage, 10) => {
                vec![text.split_at(4), (&text[6..], &text[..6])]
            }
            _ => Vec::new(),
        };
        let mut found = None;
        let mut waiting = Vec::new();
        {
            let mut statement = store.db().prepare(sql)?;
            let mut rows = statement.query(params![from, word(&channel), now, TRIES])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let theirs: String = row.get(6)?;
                let fits = forms.iter().any(|(word, code)| {
                    let ours = secret(&store.keys, &id, word, code);
                    is_equal(ours.as_bytes(), theirs.as_bytes())
                });
                if fits {
                    let (shown, evidence) = read_items(&row.get::<_, String>(5)?)?;
                    found = Some(Asked {
                        id: id.clone(),
                        session: row.get(1)?,
                        party: row.get(2)?,
                        person: row.get(3)?,
                        contact: row.get(4)?,
                        shown,
                        evidence,
                    });
                }
                waiting.push(id);
            }
        }
        let Some(asked) = found else {
            store.change(now, |change| {
                for id in &waiting {
                    change.db.execute("UPDATE asked SET tries = tries + 1 WHERE id = ?1", [id])?;
                }
                Ok(())
            })?;
            return Ok(json!({"result": "not-confirmed"}));
        };
        store.change(now, |change| change.confirm(&asked))?;
        Ok(json!({"result": "confirmed"}))
    }
}

impl Change<'_> {
    /// Files one record for each thing that was shown, and each with this evidence.
    fn confirm(&mut self, asked: &Asked) -> Result<(), Refusal> {
        self.db.execute("UPDATE asked SET state = 'confirmed' WHERE id = ?1", [&asked.id])?;
        let sql = "UPDATE contact SET confirmed = ?2 WHERE id = ?1";
        self.db.execute(sql, params![asked.contact, self.now])?;
        let Some(session) = &asked.session else { return Ok(()) };
        let session = self.session(session)?;
        let answer_id = random_name("ans_")?;
        for item in &asked.shown.items {
            let all = item.scope == Some(ScopeWord::All);
            let person = asked.person.clone();
            let about = About::Person { person, session: (!all).then(|| session.id.clone()) };
            let earlier = self.records(&session, Some(&[item.purpose.as_str()]))?;
            let replaces = replaced(&earlier, &about, item.recipient.as_deref());
            self.file(Filing {
                since: all.then_some(session.began),
                about,
                origin: Some(&session.id),
                body: Body {
                    handle: random_name("rec_")?,
                    time: self.now,
                    about: String::new(),
                    subject: String::new(),
                    since: None,
                    purpose: item.purpose.clone(),
                    recipient: item.recipient.clone(),
                    answer: AnswerWord::Given,
                    detail: Some(item.detail.unwrap_or(DetailWord::Full)),
                    until: Some(self.now + MAX_DAYS * DAY_MS),
                    prompt: Some(PromptWord {
                        id: "message".to_owned(),
                        version: u32::try_from(asked.shown.rules).unwrap_or(u32::MAX),
                        language: "en".to_owned(),
                    }),
                    by: "contact".to_owned(),
                    evidence: vec![asked.evidence.clone()],
                    level: 0,
                    replaces,
                    answer_id: Some(answer_id.clone()),
                    stands_at: None,
                    test: false,
                },
            })?;
        }
        if asked.shown.link {
            let mut link = party(&session, asked.party)?.link.clone();
            link.push(asked.evidence.clone());
            self.set_link(&session.id, asked.party, &link)?;
            self.event("linked", &json!({"evidence": asked.evidence}))?;
            self.touch(Some(&session.id), None)?;
        }
        Ok(())
    }
}
