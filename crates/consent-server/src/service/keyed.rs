// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! A report of a new call that is sent twice, because the first answer was lost. It gets the same
//! session, as long as nothing shows that somebody has the first answer. In every other case the call
//! ends as without a key: two sessions with one Call-ID, and nothing is recorded.

use rusqlite::{OptionalExtension as _, params};
use serde_json::{Value, json};

use super::Service;
use super::sessions::NewSession;
use crate::clock::to_text;
use crate::crypto::{StoreKeys, base64url};
use crate::error::Refusal;
use crate::store::{Change, Store};

/// How long the same report gets the same session, in milliseconds. A client waits ten seconds for an
/// answer, so its second and third try are within that.
const SAME_MS: u64 = 60_000;

/// What is stored of a key and its report: a code for each.
pub(super) struct Keyed {
    key: String,
    report: String,
}

impl Keyed {
    /// `caller` is the name of the token: the key of another one is another key.
    pub(super) fn read(
        keys: &StoreKeys,
        caller: &str,
        new: &NewSession,
    ) -> Result<Option<Self>, Refusal> {
        let Some(key) = &new.key else { return Ok(None) };
        let bad = |text: &str| Err(Refusal::new(400, "bad-key", format!("key: {text}")));
        let is_good = |byte: u8| byte.is_ascii_alphanumeric() || b"-_".contains(&byte);
        if !(22..=64).contains(&key.len()) || !key.bytes().all(is_good) {
            return bad("it has 22 to 64 characters from A-Z a-z 0-9 - _");
        }
        if new.call_ids.is_empty() {
            return bad("it needs a Call-ID in the report");
        }
        // Whoever calls chooses the Call-ID, and would choose the key with it.
        let is_part = |id: &String| {
            let own = id.split('@').next().unwrap_or_default();
            key.contains(id.as_str())
                || id.contains(key.as_str())
                || (own.len() > 7 && key.contains(own))
        };
        if new.call_ids.iter().any(is_part) {
            return bad("it is made from the Call-ID, which comes from outside. Take a random one");
        }
        let code = |what, parts: &[&str]| base64url(&keys.search(what, parts));
        Ok(Some(Self {
            key: code("report-key", &[caller, key]),
            report: code("report", &[&new.text()]),
        }))
    }

    /// The answer to a report whose key is known already.
    pub(super) fn answer(&self, store: &Store, now: u64) -> Result<Option<Value>, Refusal> {
        let sql = "SELECT id, began, report IS ?2 AND ended IS NULL
                AND NOT (is_named OR deleted OR unsure OR removed), doubt
            FROM session WHERE key = ?1";
        let found = store.db().prepare_cached(sql)?.query_row([&self.key, &self.report], |row| {
            let (is_same, is_in_doubt): (bool, bool) = (row.get(2)?, row.get(3)?);
            Ok((row.get::<_, String>(0)?, row.get::<_, u64>(1)?, is_same, is_in_doubt))
        });
        let Some((id, began, is_same, is_in_doubt)) = found.optional()? else { return Ok(None) };
        let is_new = now.checked_sub(began).is_some_and(|age| age <= SAME_MS);
        // Nobody knows what a lost part said of this call.
        if is_same && is_new && !store.was_restored_since(began)? {
            let mut answer = json!({"session": id, "began": to_text(began), "already": true});
            if is_in_doubt {
                // A name of the first report was refused.
                answer["ask_again"] = true.into();
            }
            return Ok(Some(answer));
        }
        let text = "a report with this key began a call already, and this one is not the same, came \
                    more than a minute later, or somebody has named that call since. Take a new key for \
                    each call. A second session with this Call-ID is recorded by nobody";
        Err(Refusal::new(409, "key-used", text))
    }

    pub(super) fn write(&self, change: &Change<'_>, id: &str) -> Result<(), Refusal> {
        let sql = "UPDATE session SET key = ?2, report = ?3 WHERE id = ?1";
        change.db.execute(sql, params![id, self.key, self.report])?;
        Ok(())
    }
}

impl Service {
    /// A request names this call, whatever becomes of it: somebody has the answer to the report. A
    /// recorder that reads has the name from the list.
    pub(crate) fn name_session(&self, id: &str) {
        let store = self.store();
        let sql = "UPDATE session SET is_named = 1
            WHERE id = ?1 AND key IS NOT NULL AND NOT is_named";
        if let Err(error) = store.db().prepare_cached(sql).and_then(|mut it| it.execute([id])) {
            eprintln!("consent-server: a request that names a call was not noted: {error}");
        }
    }
}

/// The calls that a request names in its address or its body.
pub(crate) fn named_in(parts: &[&str], body: &[u8]) -> Vec<String> {
    match parts {
        // Reads of a recorder, and of a gate, which asks as soon as the list has the call.
        ["v1", "sessions", _, "agreed"] | ["v1", "decisions" | "recordings", ..] => Vec::new(),
        ["v1", "sessions", id, ..] => vec![(*id).to_owned()],
        _ if body.is_empty() => Vec::new(),
        _ => {
            let body: Value = serde_json::from_slice(body).unwrap_or_default();
            let named = [&body["session"], &body["value"]];
            named.into_iter().filter_map(|id| id.as_str().map(ToOwned::to_owned)).collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another token with the same key has another call, and nothing tells it that the key is known.
    #[test]
    fn a_key_is_that_of_its_token() {
        let keys = StoreKeys::new(&[7; 32]);
        let code = |caller: &str, recorder: &str| {
            let report = json!({
                "key": "00000000-0000-4000-8000-000000000001", "call_ids": ["a@b"],
                "recorder": recorder, "parties": [{"kind": "human"}],
            });
            let report: NewSession = serde_json::from_value(report).expect("a report");
            let keyed = Keyed::read(&keys, caller, &report).expect("a good key").expect("a key");
            (keyed.key, keyed.report)
        };
        let (key, report) = code("one", "x");
        assert_eq!(code("one", "x"), (key.clone(), report.clone()));
        assert_ne!(code("two", "x").0, key);
        let other = code("one", "y");
        assert_eq!(other.0, key);
        assert_ne!(other.1, report);
    }
}
