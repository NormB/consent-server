// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Level 1: what a signed number says about the line that it calls from.

use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Outcome, Service, ago_s, number, party, too_old};
use crate::clock::from_text;
use crate::crypto::base64url;
use crate::error::Refusal;
use crate::model::{Act, AttestationWord, DAY_MS, KindWord, Proof, Times};
use crate::stir::{Call, Reason, letter};
use crate::store::{Change, REMEMBERED_MS};

/// The number of a call has to be reported so soon after the call came, in milliseconds.
const LATE_MS: u64 = 10_000;
/// The most `Identity` headers of one call.
const MAX_HEADERS: usize = 8;

/// What the switchboard saw in the request that began the call.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SignedNumber {
    party: usize,
    /// The values of the `Identity` headers as they came.
    identity: Vec<String>,
    /// The number in P-Asserted-Identity, or in From if there is none.
    from: String,
    /// The number in To.
    to: String,
    /// The number in the Request-URI: where the call went, whatever the caller wrote in To.
    request: String,
    /// When the call came.
    at: String,
}

/// What was found out about the number of a line. It is kept with the party.
#[derive(Debug, Serialize, Deserialize)]
struct Signed {
    attestation: AttestationWord,
    /// A code over the signed text, to find it in another call.
    token: String,
    /// How the number is found on a file.
    number: String,
    test: bool,
}

/// Whether something is wrong with a call, and not only missing: then somebody may be
/// pretending, and a code is worth its trouble.
const fn is_suspicious(reason: Reason) -> bool {
    !matches!(
        reason,
        Reason::NoToken
            | Reason::Unsupported
            | Reason::Diverted
            | Reason::HostNotAllowed
            | Reason::NoCertificate
            | Reason::NoTrustList
    )
}

impl Service {
    /// Checks the token of a call. What the switchboard says about it counts for nothing.
    pub(crate) fn signed_number(&self, id: &str, new: &SignedNumber) -> Outcome {
        let Some(checker) = &self.stir else {
            let text = "the server was started without --stir-trust";
            return Err(Refusal::new(409, "no-trust-list", text));
        };
        if new.identity.len() > MAX_HEADERS {
            return Err(Refusal::new(400, "too-many", "there are too many Identity headers"));
        }
        let at = from_text(&new.at)
            .ok_or_else(|| Refusal::new(400, "bad-time", "at: this is no time of RFC 3339"))?;
        let now = self.clock.now();
        if now.abs_diff(at) > LATE_MS {
            let text = "the call came more than 10 seconds ago: its token cannot be checked now";
            return Err(Refusal::new(409, "late", text));
        }
        let digits = |text: &str| number(text).map(|number| number[1..].to_owned());
        let (from, to) = (digits(&new.from)?, digits(&new.to)?);
        let request = digits(&new.request)?;
        {
            let session = self.store().session(id)?;
            too_old(&session)?;
            if party(&session, new.party)?.kind != KindWord::Human {
                return Err(Refusal::new(409, "not-a-person", "a program has no number"));
            }
        }
        // Without the lock of the store: this can fetch a certificate.
        let call = Call {
            identity: &new.identity,
            from: &from,
            to: &to,
            request: &request,
            arrived: at / 1000,
        };
        let passport = match checker.check(&call, now / 1000) {
            Ok(passport) => passport,
            Err(reason) => return Ok(refused(reason.as_str(), is_suspicious(reason))),
        };

        let mut store = self.store();
        let token = base64url(&store.keys.search("token", &[&passport.signed]));
        let sql = "SELECT session FROM token WHERE value = ?1";
        let known: Option<String> =
            store.db().query_row(sql, [&token], |row| row.get(0)).optional()?;
        let is_replayed = known.is_some_and(|session| session != id);
        // It counts in neither call, and what rests on it ends.
        let acts = if is_replayed { vec![Act::Replayed { token: token.clone() }] } else { vec![] };
        // The lost part can have another call with this token, or another person on this line.
        let shows_nothing =
            store.closed.is_some() || store.was_restored_since(passport.iat * 1000)?;
        let signed = Signed {
            attestation: AttestationWord::of(passport.attestation),
            number: super::confirm::search(&store.keys, &format!("+{from}")),
            token,
            test: checker.is_test(),
        };
        let (level, _) = store.stop(now, &acts, |change| {
            let sql = "DELETE FROM token WHERE time < ?1 AND NOT replayed";
            change.db.execute(sql, [change.now.saturating_sub(REMEMBERED_MS)])?;
            let sql = "INSERT OR IGNORE INTO token (value, session, time) VALUES (?1, ?2, ?3)";
            change.db.execute(sql, params![signed.token, id, change.now])?;
            let level = !shows_nothing && change.sign(id, new.party, &signed)?;
            let attestation = letter(passport.attestation);
            let text = json!({"attestation": attestation, "replayed": is_replayed});
            change.event("signed-number", &text)?;
            change.touch(Some(id), None)?;
            Ok(level)
        })?;
        if is_replayed {
            return Ok(refused("replayed", true));
        }
        Ok(json!({
            "passed": true,
            "attestation": letter(passport.attestation),
            "level": u8::from(level),
            "alg": "ES256",
        }))
    }
}

fn refused(reason: &str, suspicious: bool) -> Value {
    json!({
        "passed": false, "reason": reason, "suspicious": suspicious, "level": 0, "alg": "ES256",
    })
}

impl Change<'_> {
    /// Files what a token says about a line. Returns whether it shows who is there.
    fn sign(&self, session: &str, place: usize, signed: &Signed) -> Result<bool, Refusal> {
        let sql = "UPDATE party SET signed = ?3, token = ?4 WHERE session = ?1 AND place = ?2";
        let text = json!(signed).to_string();
        self.db.execute(sql, params![session, place, text, signed.token])?;
        let sql = "UPDATE party SET number = ?3 WHERE session = ?1 AND place = ?2
            AND number IS NULL";
        self.db.execute(sql, params![session, place, signed.number])?;
        self.link_number(session, place)
    }

    /// Links a line to its person if a good token with A has a number that is that
    /// person's alone. Returns whether it is so.
    pub(super) fn link_number(&self, session: &str, place: usize) -> Result<bool, Refusal> {
        if self.is_closed {
            return Ok(false);
        }
        let sql = "SELECT p.signed, p.person, s.began FROM party p
            JOIN session s ON s.id = p.session WHERE p.session = ?1 AND p.place = ?2";
        let found = self.db.query_row(sql, params![session, place], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        let (Some(signed), Some(person), began): (Option<String>, Option<String>, u64) = found
        else {
            return Ok(false);
        };
        let read = |error: serde_json::Error| crate::Error::new(crate::json_error::problem(&error));
        let signed: Signed = serde_json::from_str(&signed).map_err(read)?;
        if signed.attestation != AttestationWord::A {
            return Ok(false);
        }
        // The same conditions as for a confirmation.
        let sql = "SELECT since, confirmed FROM contact c
            WHERE person = ?1 AND search = ?2 AND kind = 'personal-mobile' AND ended IS NULL
                AND NOT stopped AND NOT unsure AND since <= ?3 AND confirmed >= ?4
                AND NOT EXISTS (SELECT 1 FROM contact o
                    WHERE o.search = c.search AND o.person != c.person AND o.ended IS NULL)";
        let before = began.saturating_sub(7 * DAY_MS);
        let after = self.now.saturating_sub(365 * DAY_MS);
        let values = params![person, signed.number, before, after];
        let contact: Option<(u64, u64)> =
            self.db.query_row(sql, values, |row| Ok((row.get(0)?, row.get(1)?))).optional()?;
        let Some((since, confirmed)) = contact else { return Ok(false) };
        let mut link = party(&self.session(session)?, place)?.link.clone();
        link.retain(|proof| !matches!(proof, Proof::SignedNumber { .. }));
        link.push(Proof::SignedNumber {
            attestation: signed.attestation,
            times: Times::new(began.saturating_sub(since) / 1000, ago_s(confirmed, self.now)),
            token: signed.token,
            test: signed.test,
        });
        self.set_link(session, place, &link)?;
        Ok(true)
    }
}
