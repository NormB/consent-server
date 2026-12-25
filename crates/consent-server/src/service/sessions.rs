// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the switchboard reports: calls, who is there, and what they answer.

use std::collections::BTreeMap;

use consent::About as Whom;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Outcome, Service, name, number, party, purpose, recipient};
use crate::clock::from_text;
use crate::crypto::{random_below, random_name, seal};
use crate::error::Refusal;
use crate::model::{
    About, Act, AnswerWord, Body, DAY_MS, DetailWord, KindWord, MAX_DAYS, PromptWord, Proof, word,
};
use crate::store::{Change, Filed, Filing, is_yes, person_key};

/// The most parties of one conversation.
const MAX_PARTIES: usize = 64;

/// Evidence that was seen so long before or after it came is late, in milliseconds.
const LATE_MS: u64 = 10_000;

/// How long the yes of a line lasts, in days.
const LINE_DAYS: u64 = 90;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewSession {
    /// The Call-IDs of SIP, for a recorder.
    #[serde(default)]
    call_ids: Vec<String>,
    /// The name of the gate that records this call.
    recorder: Option<String>,
    parties: Vec<NewParty>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewParty {
    kind: KindWord,
    /// The number that calls.
    number: Option<String>,
    /// The person whose name was given.
    taken_for: Option<String>,
    /// The switchboard has this member of staff logged in on the line.
    #[serde(default)]
    staff_login: bool,
    /// Somebody said that this is a child.
    #[serde(default)]
    child: bool,
}

/// What became known of a party after it came.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChangeParty {
    kind: Option<KindWord>,
    taken_for: Option<String>,
    #[serde(default)]
    staff_login: bool,
    #[serde(default)]
    child: bool,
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

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[expect(clippy::struct_field_names, reason = "the names are those of the interface")]
pub(crate) struct Answers {
    party: usize,
    /// For each purpose yes or no.
    answers: BTreeMap<String, bool>,
    by: By,
    /// When the switchboard saw it.
    at: String,
    /// The text that was played.
    prompt: PromptWord,
    recipient: Option<String>,
    detail: Option<DetailWord>,
    scope: Option<ScopeWord>,
    /// How long the yes lasts.
    days: Option<u64>,
}

impl Change<'_> {
    fn add_party(&self, session: &str, place: usize, new: &NewParty) -> Result<(), Refusal> {
        let number = new.number.as_deref().map(number).transpose()?;
        let number = number.map(|text| super::confirm::search(self.keys, &text));
        let sql =
            "INSERT OR IGNORE INTO party (session, place, kind, joined) VALUES (?1, ?2, ?3, ?4)";
        self.db.execute(sql, params![session, place, word(&new.kind), self.now])?;
        let sql = "UPDATE party SET number = ?3 WHERE session = ?1 AND place = ?2";
        self.db.execute(sql, params![session, place, number])?;
        self.take_for(session, place, new.taken_for.as_deref(), new.staff_login)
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
        let link = if staff_login { vec![Proof::StaffLogin] } else { Vec::new() };
        let sql = "UPDATE party SET person = ?3 WHERE session = ?1 AND place = ?2";
        self.db.execute(sql, params![session, place, person])?;
        self.set_link(session, place, &link)?;
        self.link_number(session, place)?;
        Ok(())
    }
}

impl Service {
    /// A call begins.
    pub(crate) fn new_session(&self, new: &NewSession) -> Outcome {
        if new.parties.len() > MAX_PARTIES || new.call_ids.len() > 16 {
            return Err(Refusal::new(400, "too-many", "that are too many parties or Call-IDs"));
        }
        new.call_ids.iter().try_for_each(|id| name("call_ids", id, 256))?;
        if let Some(recorder) = &new.recorder {
            name("recorder", recorder, 64)?;
        }
        let id = random_name("ses_")?;
        self.store().change(self.clock.now(), |change| {
            let calls = json!(new.call_ids).to_string();
            let calls = seal(&change.keys.fields, "calls", calls.as_bytes())?;
            let sql = "INSERT INTO session (id, began, recorder, calls, changed)
                VALUES (?1, ?2, ?3, ?4, 0)";
            change.db.execute(sql, params![id, change.now, new.recorder, calls])?;
            for (place, party) in new.parties.iter().enumerate() {
                change.add_party(&id, place, party)?;
                if party.child {
                    let sql = "UPDATE party SET child = 1 WHERE session = ?1 AND place = ?2";
                    change.db.execute(sql, params![id, place])?;
                }
            }
            change.event("session", &json!({"parties": new.parties.len()}))?;
            change.touch(Some(&id), None)?;
            Ok(json!({"session": id, "began": crate::clock::to_text(change.now)}))
        })
    }

    /// Somebody joins. If everybody has to agree, the answer is no until they have.
    pub(crate) fn join(&self, id: &str, new: &NewParty) -> Outcome {
        let mut store = self.store();
        let session = store.session(id)?;
        if session.removed {
            let text = "the data of this conversation was removed";
            return Err(Refusal::new(409, "removed", text));
        }
        let place = session.parties.len();
        if place >= MAX_PARTIES {
            return Err(Refusal::new(400, "too-many", "that are too many parties"));
        }
        let now = self.clock.now();
        let (session, time) = (id.to_owned(), store.act_time(now));
        let joined = Act::Joined { session, party: place, kind: new.kind, time };
        let child = Act::Child { session: id.to_owned(), party: place };
        let acts = if new.child { vec![joined, child] } else { vec![joined] };
        let ((), copied) = store.stop(now, &acts, |change| change.add_party(id, place, new))?;
        Ok(json!({"party": place, "second_copy": copied}))
    }

    /// Something became known of a party.
    pub(crate) fn change_party(&self, id: &str, place: usize, new: &ChangeParty) -> Outcome {
        let mut store = self.store();
        let session = store.session(id)?;
        let known = party(&session, place)?;
        if new.kind.is_some() && known.kind != KindWord::Unknown {
            return Err(Refusal::new(409, "known", "what this party is was said already"));
        }
        if new.taken_for.is_some() && known.person.is_some() && new.taken_for != known.person {
            let text = "this line was taken for another person already";
            return Err(Refusal::new(409, "known", text));
        }
        let child = Act::Child { session: id.to_owned(), party: place };
        let mut acts = if new.child { vec![child] } else { Vec::new() };
        if let Some(person) = &new.taken_for {
            // An act names nobody who is not known.
            person_key(store.db(), &store.keys, person)?;
            let (session, person) = (id.to_owned(), person.clone());
            acts.push(Act::TakenFor { session, party: place, person });
        }
        let ((), copied) = store.stop(self.clock.now(), &acts, |change| {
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
        recipient(new.recipient.as_deref())?;
        name("prompt", &new.prompt.id, 64)?;
        name("prompt", &new.prompt.language, 35)?;
        let seen = from_text(&new.at)
            .ok_or_else(|| Refusal::new(400, "bad-time", "at: this is no time of RFC 3339"))?;
        if new.days.is_some_and(|days| days == 0 || days > MAX_DAYS) {
            let text = format!("days: a yes lasts 1 to {MAX_DAYS} days");
            return Err(Refusal::new(400, "bad-days", text));
        }
        let mut store = self.store();
        let session_now = store.session(id)?;
        let line = party(&session_now, new.party)?;
        if line.kind != KindWord::Human {
            let text = "a program can give no consent, and who is not known to be a person neither";
            return Err(Refusal::new(409, "not-a-person", text));
        }
        let is_login = line.link.contains(&Proof::StaffLogin);
        if new.by == By::StaffLogin && !is_login {
            return Err(Refusal::new(409, "not-staff", "nobody of the staff is logged in here"));
        }
        let all = new.scope == Some(ScopeWord::All);
        if all && line.link.is_empty() {
            let text = "a yes for all conversations needs a line that is surely that person's";
            return Err(Refusal::new(409, "not-linked", text));
        }

        let now = self.clock.now();
        let by = match new.by {
            By::KeyPress => "key-press",
            By::Speech => "speech",
            By::StaffLogin => "staff-login",
        };
        let answer_id = random_name("ans_")?;
        let (mut acts, mut yeses, mut handles) = (Vec::new(), Vec::new(), Vec::new());
        // A purpose with a yes that the text did not ask for.
        let mut not_named = None;
        for (word, yes) in &new.answers {
            let Some(rule) = rules.get(&purpose(word)?) else {
                let text = format!("{word}: the rules do not name this purpose");
                return Err(Refusal::new(400, "purpose-not-configured", text));
            };
            // The line agrees for itself. For a person only that person's record counts,
            // and what it is worth is judged later.
            let of_person = line.person.clone().filter(|_| all || rule.about == Whom::Person);
            let about = match of_person {
                Some(person) => {
                    About::Person { person, session: (!all || !yes).then(|| id.to_owned()) }
                }
                None => About::Participant { session: id.to_owned(), party: new.party },
            };
            let handle = random_name("rec_")?;
            handles.push(json!({"purpose": word, "handle": handle}));
            if *yes
                && !settings.rules.is_asked_by(&new.prompt.id, new.prompt.version, &purpose(word)?)
            {
                not_named.get_or_insert(word);
            } else if *yes {
                let earlier = store.records(&session_now, Some(&[word.as_str()]))?;
                yeses.push((
                    word,
                    about.clone(),
                    handle,
                    replaced(&earlier, &about, new.recipient.as_deref()),
                ));
            } else {
                acts.push(Act::No {
                    handle,
                    time: store.act_time(now),
                    about,
                    purpose: word.clone(),
                    recipient: new.recipient.clone(),
                    answer: AnswerWord::Refused,
                    prompt: Some(new.prompt.clone()),
                    by: by.to_owned(),
                    answer_id: Some(answer_id.clone()),
                });
            }
        }
        // A no is never refused for a formal reason.
        let mut refusal = None;
        if let Some(word) = not_named {
            let PromptWord { id, version, .. } = &new.prompt;
            let text = format!(
                "{word}: the rules do not say that version {version} of the text {id:?} names this \
                 purpose, and no yes is filed"
            );
            refusal = Some(Refusal::new(409, "not-in-text", text));
        } else if !yeses.is_empty() {
            refusal = if now.abs_diff(seen) > LATE_MS {
                let text = "the yes was seen more than 10 seconds from now, and is not filed";
                Some(Refusal::new(409, "late", text))
            } else if session_now.ended.is_some() {
                Some(Refusal::new(409, "session-ended", "the call is over"))
            } else {
                store.ready(now).err().map(|why| Refusal::new(503, "not-ready", why))
            };
        }
        if refusal.is_some() {
            yeses.clear();
        }
        // A login and a signed number say who is on this line, whatever it answers. A
        // confirmation was for one request.
        let of_line = |proof: &&Proof| !matches!(proof, Proof::Confirmation { .. });
        let evidence: Vec<_> = line.link.iter().filter(of_line).cloned().collect();
        let (reference, copied) = store.stop(now, &acts, |change| {
            let mut reference = None;
            for (word, about, handle, replaces) in yeses {
                let days = new.days.unwrap_or(match about {
                    About::Participant { .. } => LINE_DAYS,
                    About::Person { .. } => MAX_DAYS,
                });
                if matches!(about, About::Participant { .. }) && reference.is_none() {
                    reference = Some(new_reference(change, id, new.party)?);
                }
                let since = about.session().is_none().then_some(session_now.began);
                change.file(Filing {
                    about,
                    since,
                    origin: Some(id),
                    body: Body {
                        handle,
                        time: change.now,
                        about: String::new(),
                        subject: String::new(),
                        since: None,
                        purpose: word.clone(),
                        recipient: new.recipient.clone(),
                        answer: AnswerWord::Given,
                        detail: Some(new.detail.unwrap_or(DetailWord::Full)),
                        until: Some(change.now + days * DAY_MS),
                        prompt: Some(new.prompt.clone()),
                        by: by.to_owned(),
                        evidence: evidence.clone(),
                        level: 0,
                        replaces,
                        answer_id: Some(answer_id.clone()),
                        test: false,
                    },
                })?;
            }
            Ok(reference)
        })?;
        if let Some(refusal) = refusal {
            return Err(refusal);
        }
        let mut answer = json!({"records": handles, "second_copy": copied});
        if let Some(reference) = reference {
            answer["reference"] = Value::String(reference);
        }
        Ok(answer)
    }

    /// The calls that this recorder is to look after.
    pub(crate) fn recordings(&self, recorder: &str) -> Outcome {
        let store = self.store();
        let now = self.clock.now();
        let sql = "SELECT id, calls, changed, deleted FROM session
            WHERE recorder = ?1 AND ended IS NULL AND began > ?2 ORDER BY began";
        let mut statement = store.db().prepare_cached(sql)?;
        let mut rows = statement.query(params![recorder, now.saturating_sub(DAY_MS)])?;
        let mut found = Vec::new();
        while let Some(row) = rows.next()? {
            let (id, calls): (String, Option<Vec<u8>>) = (row.get(0)?, row.get(1)?);
            // After an erasure nobody knows which call it was.
            let Some(calls) = calls else { continue };
            let calls = crate::crypto::unseal(&store.keys.fields, "calls", &calls)?;
            let calls: Value = serde_json::from_slice(&calls)
                .map_err(|error| crate::Error::new(crate::json_error::problem(&error)))?;
            found.push(json!({
                "session": id,
                "call_ids": calls,
                "changed": row.get::<_, u64>(2)?,
                "deleted": row.get::<_, bool>(3)?,
            }));
        }
        Ok(json!({"recordings": found}))
    }
}

/// The yes that this one takes the place of.
pub(super) fn replaced(
    earlier: &[Filed],
    about: &About,
    recipient: Option<&str>,
) -> Option<String> {
    let same = |one: &&Filed| {
        one.about == *about && is_yes(one.body.answer) && one.body.recipient.as_deref() == recipient
    };
    earlier.iter().rfind(same).map(|one| one.body.handle.clone())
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
