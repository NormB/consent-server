// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Level 2: a code that is spoken in the call, and a word that only the message to a
//! known contact has. Both have to come back from that contact.

use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::noes::NewYes;
use super::refused::RefusedYes;
use super::sessions::{Given, ScopeWord, replaced};
use super::{Outcome, Service, ago_s, has_left, number, party, purpose, recipient, too_old};
use crate::crypto::{StoreKeys, base64url, is_equal, random, random_below, random_name, unseal};
use crate::error::Refusal;
use crate::messages::Message;
use crate::model::{
    About, Act, AnswerWord, Body, ChannelWord, ContactKind, DAY_MS, DetailWord, Heard, Hearings,
    KindWord, MAX_DAYS, NO_MS, PromptWord, Proof, Refused, Times, from_word, word,
};
use crate::rules_file::RulesFile;
use crate::store::{Change, Filing, Store, person_key};

/// How long a code and its word are good, in milliseconds, and for how many tries.
const LIFE_MS: u64 = 10 * 60 * 1000;
const TRIES: u32 = 5;
/// The answer to a NO in the day after a restore.
const LOST: &str = "after a restore nobody can tell what was asked. All that is in this person's \
                    name counts for nothing until staff have closed the dispute";
/// When a code was asked for is known by our own clock, and not by the one of the switchboard. So it
/// is compared with each no as if that was said in another call.
const NO_CALL: &str = "";
/// The answer to a code that came after a no.
const OVERTAKEN: &str =
    "something was taken back after this was asked, or can have been. Ask again";
/// The questions `a` since the time `?2` to each person who has the contact `?1`, or had it then.
const TO_THEM: &str = "a.time > ?2 AND a.person IN (SELECT person FROM contact
    WHERE search = ?1 AND (ended IS NULL OR ended >= ?2))";
/// How many messages a person gets in an hour.
const MESSAGES_PER_HOUR: u64 = 3;
const HOUR_MS: u64 = 60 * 60 * 1000;
/// Without letters and digits that look alike.
const LETTERS: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
/// How long a contact has to be on file before a call, and how long ago it can have
/// been confirmed.
const UNCHANGED_MS: u64 = 7 * DAY_MS;
const CONFIRMED_MS: u64 = 365 * DAY_MS;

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
            AND NOT unsure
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
    /// The words with which they want them again.
    Start,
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
        ["START" | "UNSTOP", ..] => Said::Start,
        _ => Said::Other(words.concat()),
    }
}

fn read_items(text: &str) -> Result<(Shown, Proof), Refusal> {
    Ok(serde_json::from_str(text)
        .map_err(|error| crate::Error::new(crate::json_error::problem(&error)))?)
}

/// What was made of the text of a contact: `None` for no, for stop and for start, or the letters and
/// digits that are compared with the word and the code. Reads the text as the uses that a
/// question named, too.
#[cfg(fuzzing)]
pub(crate) fn fuzz(text: &str) -> Option<String> {
    let _ = read_items(text);
    match read(text) {
        Said::Other(text) => Some(text),
        Said::No | Said::Stop | Said::Start => None,
    }
}

/// The call, the line and the person of a question, what it was for, and a dispute that is open
/// because of it.
type Question = (Option<String>, usize, String, String, Option<String>);

/// A question to a contact.
struct Asked {
    id: String,
    /// When it was sent.
    time: u64,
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
        // Who it was can still be asked: then what they say on another line counts for this one.
        if line.left.is_some() && !new.link {
            return Err(has_left());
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
            Said::Stop => stop_from(&mut store, &from, now),
            Said::Start => start_from(&mut store, &from, now),
            Said::No => {
                // Whoever says it says it to each question of the last day, on whatever way that
                // went out and this came in, and as each person who has this contact.
                let sql = format!(
                    "SELECT a.session, a.party, a.person, a.items, CASE WHEN a.state = 'no' THEN (
                        SELECT x.id FROM dispute x WHERE x.closed IS NULL AND x.person = a.person
                            AND x.session IS a.session AND (x.session IS NULL OR x.party = a.party)
                        ) END
                    FROM asked a WHERE {TO_THEM} ORDER BY a.time"
                );
                let mut statement = store.db().prepare(&sql)?;
                let since = store.act_time(now).saturating_sub(NO_MS);
                let rows = statement.query_map(params![from, since], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?))
                })?;
                let asked: Vec<Question> = rows.collect::<Result<_, _>>()?;
                drop(statement);
                let theirs = whoever_was_asked(&store, &from, since)?;
                let is_closed = store.closed.is_some();
                let kept = from_number(&store, &from, now, true)?;
                if asked.is_empty() && theirs.is_empty() && !is_closed {
                    let result = if kept.is_some() { "kept" } else { "nothing-asked" };
                    let acts: Vec<_> = kept.into_iter().collect();
                    store.stop(now, &acts, |_| Ok(()))?;
                    return Ok(json!({"result": result}));
                }
                let mut answer = json!({"result": "disputed"});
                if !theirs.is_empty() || is_closed {
                    answer["reached"] = "person".into();
                    answer["detail"] = LOST.into();
                }
                let (mut acts, mut disputes) = about_all(&store, theirs, store.act_time(now))?;
                acts.extend(kept);
                for (session, party, person, items, open) in asked {
                    // It was said before, and nobody has looked yet.
                    if let Some(id) = open.filter(|_| store.closed.is_none()) {
                        disputes.push(id);
                        continue;
                    }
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
                    disputes.push(id.clone());
                    acts.push(Act::Dispute {
                        id,
                        time: store.act_time(now),
                        person,
                        session,
                        party,
                        refused,
                        lines: Vec::new(),
                        heard: Some(store.hearing(now, None)),
                        through: None,
                    });
                }
                disputes.sort_unstable();
                disputes.dedup();
                store.stop(now, &acts, |change| {
                    let sql = format!("UPDATE asked AS a SET state = 'no' WHERE {TO_THEM}");
                    change.db.execute(&sql, params![from, since])?;
                    Ok(())
                })?;
                answer["disputes"] = json!(disputes);
                Ok(answer)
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
        let sql = "SELECT a.id, a.session, a.party, a.person, a.contact, a.items, a.secret,
                a.time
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
                        time: row.get(7)?,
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
        if let Err(why) = store.ready(now) {
            hear_less(store, &asked, &self.settings().rules, now)?;
            return Err(Refusal::new(503, "not-ready", why));
        }
        if self.is_overtaken(store, &asked)? {
            hear_less(store, &asked, &self.settings().rules, now)?;
            store.change(now, |change| {
                let sql = "UPDATE asked SET state = 'failed' WHERE id = ?1";
                change.db.execute(sql, [&asked.id])?;
                Ok(())
            })?;
            return Ok(json!({"result": "not-confirmed", "detail": OVERTAKEN}));
        }
        let acts = cuts(store, &asked, &self.settings().rules, now)?;
        let (is_done, _) = store.stop(now, &acts, |change| change.confirm(&asked))?;
        Ok(json!({"result": if is_done { "confirmed" } else { "not-confirmed" }}))
    }

    /// Whether somebody said no to any of this after the question was sent, or can have. The code
    /// was read out before that, so nobody can tell whether it is still what they want.
    fn is_overtaken(&self, store: &mut Store, asked: &Asked) -> Result<bool, Refusal> {
        let Some(session) = asked.session.as_ref().filter(|_| !asked.shown.items.is_empty()) else {
            return Ok(false);
        };
        if store.was_restored_since(asked.time + 1)? {
            return Ok(true);
        }
        let (settings, session) = (self.settings(), store.session(session)?);
        for item in &asked.shown.items {
            let new = NewYes {
                about: &item.about(asked, &session.id),
                line: asked.party,
                purpose: &item.purpose,
                recipient: item.recipient.as_deref(),
                at: asked.time,
            };
            let sources = settings.rules.with_sources(&item.purpose);
            store.settle_for(self.clock.now(), &session, Some(&sources))?;
            let records = store.records(&session, Some(&sources))?;
            if new.is_too_early(&records, &session, &sources, NO_CALL) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Item {
    /// Whom the yes to it is about.
    fn about(&self, asked: &Asked, call: &str) -> About {
        let is_all = self.scope == Some(ScopeWord::All);
        About::Person { person: asked.person.clone(), session: (!is_all).then(|| call.to_owned()) }
    }
}

/// No more messages to this number.
fn stop_from(store: &mut Store, from: &str, now: u64) -> Outcome {
    // One that was stopped already needs no second act. It holds for the number, so also
    // for whoever had it, and gets it again.
    let sql = "SELECT id, person FROM contact WHERE search = ?1 AND NOT stopped";
    let mut statement = store.db().prepare(sql)?;
    let ids = statement.query_map([from], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let ids: Vec<(String, String)> = ids.collect::<Result<_, _>>()?;
    drop(statement);
    let mut acts: Vec<_> = ids
        .into_iter()
        .map(|(id, person)| Act::ContactStopped { id, person: Some(person) })
        .collect();
    acts.extend(from_number(store, from, now, false)?);
    if !acts.is_empty() {
        store.stop(now, &acts, |_| Ok(()))?;
    }
    // Whoever sent it has to know that it holds for nobody.
    let is_done = store.closed.is_some() || store.is_stopped(from)?;
    let other = if acts.is_empty() { "not-on-file" } else { "kept" };
    Ok(json!({"result": if is_done { "stopped" } else { other }}))
}

/// Messages to this number again. It is no yes to anything. A server that is closed can lack a later
/// STOP, so it takes none.
fn start_from(store: &mut Store, from: &str, now: u64) -> Outcome {
    store.ready(now).map_err(|why| Refusal::new(503, "not-ready", why))?;
    let sql = "SELECT id, person FROM contact WHERE search = ?1 AND stopped";
    let mut statement = store.db().prepare(sql)?;
    let ids = statement.query_map([from], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let ids: Vec<(String, String)> = ids.collect::<Result<_, _>>()?;
    drop(statement);
    let started = ids.into_iter().map(|(id, person)| Act::ContactStarted { id, person });
    let mut acts: Vec<_> = started.collect();
    // One that waits for whoever has the number next.
    let kept = store.numbers_kept()?;
    let kept = kept.iter().filter(|(_, number, no)| number == from && !no);
    let blanks: Vec<_> = kept.map(|(number, ..)| *number).collect();
    if !blanks.is_empty() {
        acts.push(Act::Aged { blanks });
    }
    if acts.is_empty() {
        return Ok(json!({"result": "not-stopped"}));
    }
    store.stop(now, &acts, |_| Ok(()))?;
    Ok(json!({"result": "started"}))
}

/// What was asked before a restore can be missing, and nobody knows for which line it was. So a NO
/// is then one to all that is in the name of these persons, until somebody has looked.
fn whoever_was_asked(store: &Store, from: &str, since: u64) -> Result<Vec<String>, Refusal> {
    if store.closed.is_none() && !store.was_restored_since(since)? {
        return Ok(Vec::new());
    }
    // Of a contact that had ended before, nothing was asked.
    let sql = "SELECT DISTINCT person FROM contact WHERE search = ?1
        AND (ended IS NULL OR ended >= ?2) ORDER BY person";
    let mut statement = store.db().prepare(sql)?;
    let rows = statement.query_map(params![from, since], |row| row.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What somebody said to a closed server, for the contacts that only the stop log has.
/// The same if a release took somebody off file: it can be their number too, whoever else has it.
fn from_number(store: &Store, from: &str, now: u64, no: bool) -> Result<Option<Act>, Refusal> {
    let (search, time) = (from.to_owned(), store.act_time(now));
    let is_kept = store.closed.is_some() || store.has_waiting(None)?;
    Ok(is_kept.then_some(Act::FromNumber { search, time, no }))
}

/// A dispute about all of each of these persons, and what each is called. One that is open is
/// enough, unless the server is closed: the stop log can have its end.
fn about_all(
    store: &Store,
    persons: Vec<String>,
    time: u64,
) -> Result<(Vec<Act>, Vec<String>), Refusal> {
    let sql = "SELECT id FROM dispute WHERE person = ?1 AND session IS NULL AND closed IS NULL";
    let (mut acts, mut disputes) = (Vec::new(), Vec::new());
    for person in persons {
        let open = store.db().query_row(sql, [&person], |row| row.get(0)).optional()?;
        if let Some(id) = open.filter(|_| store.closed.is_none()) {
            disputes.push(id);
            continue;
        }
        let id = random_name("dis_")?;
        disputes.push(id.clone());
        acts.push(Act::Dispute {
            id,
            time,
            person: Some(person),
            session: None,
            party: 0,
            refused: Vec::new(),
            lines: Vec::new(),
            heard: None,
            through: None,
        });
    }
    Ok((acts, disputes))
}

/// Somebody sent the right code for a summary, and no yes comes of it: their yes to all of it is
/// over, as with an answer in the call.
fn hear_less(store: &mut Store, asked: &Asked, rules: &RulesFile, now: u64) -> Result<(), Refusal> {
    let Some(session) = asked.session.as_ref().map(|id| store.session(id)).transpose()? else {
        return Ok(());
    };
    if party(&session, asked.party)?.person.as_ref() != Some(&asked.person) {
        return Ok(());
    }
    // As the yes would have been: what was said since the question stands.
    let heard = store.hearing(now, Some((asked.time, NO_CALL.to_owned())));
    let mut acts = Vec::new();
    for item in &asked.shown.items {
        let less = RefusedYes {
            session: &session,
            line: asked.party,
            code: NO_CALL,
            purpose: &item.purpose,
            made: &rules.made_from(&item.purpose),
            recipient: item.recipient.as_deref(),
            detail: item.detail,
            days: None,
            all: item.scope == Some(ScopeWord::All),
            at: Some(asked.time),
            said_at: asked.time,
            heard: &heard,
            prompt: None,
            answer_id: &asked.id,
        };
        acts.append(&mut less.acts(store, now)?.0);
    }
    if !acts.is_empty() {
        store.stop(now, &acts, |_| Ok(()))?;
    }
    Ok(())
}

/// What the yeses of this question take away of earlier ones.
fn cuts(store: &Store, asked: &Asked, rules: &RulesFile, now: u64) -> Result<Vec<Act>, Refusal> {
    let Some(session) = asked.session.as_ref().map(|id| store.session(id)).transpose()? else {
        return Ok(Vec::new());
    };
    if party(&session, asked.party)?.person.as_ref() != Some(&asked.person) {
        return Ok(Vec::new());
    }
    let mut acts = Vec::new();
    for item in &asked.shown.items {
        let about = item.about(asked, &session.id);
        let given = Given {
            about: &about,
            purpose: &item.purpose,
            made: &rules.made_from(&item.purpose),
            recipient: item.recipient.as_deref(),
            detail: item.detail.unwrap_or(DetailWord::Full),
            until: store.act_time(now) + MAX_DAYS * DAY_MS,
            is_without_name: false,
        };
        acts.extend(given.cut_down(store, now, session.began)?);
    }
    Ok(acts)
}

impl Change<'_> {
    /// Files one record for each thing that was shown, and each with this evidence. If the line
    /// has not the name of this person any more, it is not theirs, and nothing is confirmed.
    /// Returns whether it is.
    fn confirm(&mut self, asked: &Asked) -> Result<bool, Refusal> {
        let session = asked.session.as_ref().map(|id| self.session(id)).transpose()?;
        if let Some(session) = &session
            && party(session, asked.party)?.person.as_ref() != Some(&asked.person)
        {
            let sql = "UPDATE asked SET state = 'failed' WHERE id = ?1";
            self.db.execute(sql, [&asked.id])?;
            return Ok(false);
        }
        self.db.execute("UPDATE asked SET state = 'confirmed' WHERE id = ?1", [&asked.id])?;
        let sql = "UPDATE contact SET confirmed = ?2 WHERE id = ?1";
        self.db.execute(sql, params![asked.contact, self.now])?;
        let Some(session) = session else { return Ok(true) };
        let answer_id = random_name("ans_")?;
        for item in &asked.shown.items {
            let all = item.scope == Some(ScopeWord::All);
            let about = item.about(asked, &session.id);
            let earlier = self.records(&session, Some(&[item.purpose.as_str()]))?;
            let replaces = replaced(&earlier, &about, item.recipient.as_deref())
                .map(|one| one.body.handle.clone());
            let handle = random_name("rec_")?;
            let here = Some((asked.time, NO_CALL.to_owned()));
            let heard = Hearings::one("", Heard { here, ..Heard::default() });
            let name = handle.clone();
            self.file(Filing {
                since: all.then_some(session.began),
                about,
                origin: Some(&session.id),
                line: Some(asked.party),
                body: Body {
                    handle,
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
                    all: false,
                    test: false,
                },
            })?;
            self.write_heard(&name, &heard)?;
        }
        if asked.shown.link {
            let mut link = party(&session, asked.party)?.link.clone();
            link.push(asked.evidence.clone());
            self.set_link(&session.id, asked.party, &link)?;
            self.event("linked", &json!({"evidence": asked.evidence}))?;
            self.touch(Some(&session.id), None)?;
        }
        Ok(true)
    }
}
