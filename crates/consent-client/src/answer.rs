// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors

use serde_json::Value;

/// How far the journal of the server is.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Position {
    /// Each restore of the database begins a new one.
    pub epoch: String,
    /// The number of the last entry.
    pub seq: u64,
}

impl Position {
    /// This entry of this epoch.
    #[must_use]
    pub fn new(epoch: impl Into<String>, seq: u64) -> Self {
        Self { epoch: epoch.into(), seq }
    }
}

/// Consent of the required quality is on file. It does not say that the act is lawful.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Yes {
    /// The name of the decision, to renew it and to end it.
    pub decision: String,
    /// For how many seconds after the question it may be used. 0: for one act.
    pub max_age_s: u64,
    /// The moment from which the consent that the rule needs was there, as in RFC 3339.
    /// Nothing that was taken before it is covered.
    pub agreed_since: String,
    /// Whether nothing of the conversation may be removed, as in [`No::on_hold`]. The yes counts
    /// all the same. A call can have another conversation, with a no: then nothing of the whole
    /// call may be removed.
    pub on_hold: bool,
    /// How far the server was.
    pub position: Position,
    /// The whole answer, in JSON.
    pub json: Value,
}

impl Yes {
    /// A yes as a server gives it.
    #[must_use]
    pub fn new(decision: impl Into<String>, max_age_s: u64, position: Position) -> Self {
        let (decision, agreed_since) = (decision.into(), String::new());
        Self { decision, max_age_s, agreed_since, on_hold: false, position, json: Value::Null }
    }
}

/// Consent of the required quality is not on file. It does not say that the act is
/// unlawful.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct No {
    /// The names of the reasons, the main one first.
    pub reasons: Vec<String>,
    /// Whether the conversation is on hold, so that nothing of it may be removed. Whoever has
    /// something of it keeps that until a later answer does not say so, and uses it for nothing.
    /// It allows nothing new. A no with the reason `not-ready` or `test`,
    /// and an error, say nothing about it: after them the hold is still there.
    pub on_hold: bool,
    /// How far the server was.
    pub position: Position,
    /// The whole answer, in JSON.
    pub json: Value,
}

impl No {
    /// A no as a server gives it.
    #[must_use]
    pub const fn new(reasons: Vec<String>, position: Position) -> Self {
        Self { reasons, on_hold: false, position, json: Value::Null }
    }
}

/// The answer to "may I?".
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "a no has to stop the act"]
#[expect(clippy::exhaustive_enums, reason = "there will never be a third answer")]
pub enum Answer {
    /// Yes.
    Yes(Yes),
    /// No.
    No(No),
}

impl Answer {
    /// Whether the answer is yes.
    #[must_use]
    pub const fn is_yes(&self) -> bool {
        matches!(self, Self::Yes(_))
    }

    /// How far the server was.
    #[must_use]
    pub const fn position(&self) -> &Position {
        match self {
            Self::Yes(yes) => &yes.position,
            Self::No(no) => &no.position,
        }
    }

    /// Reads an answer. `None` if it is not one, or not a whole one. Unless `allow_test`, a yes
    /// of a server that emulates signed numbers is a no with the reason `test`, and a no of it
    /// has that as its last reason.
    pub(crate) fn read(json: Value, allow_test: bool) -> Option<Self> {
        let text = |value: &Value| value.as_str().map(ToOwned::to_owned);
        let place = &json["position"];
        let position = Position { epoch: text(&place["epoch"])?, seq: place["seq"].as_u64()? };
        let is_yes = json["allow"].as_bool()?;
        let is_refused = !allow_test && is_test(&json);
        if is_yes && is_refused {
            let reasons = vec!["test".to_owned()];
            return Some(Self::No(No { reasons, on_hold: false, position, json }));
        }
        let on_hold = is_on_hold(&json);
        if is_yes {
            Some(Self::Yes(Yes {
                decision: text(&json["decision"])?,
                max_age_s: json["max_age_s"].as_u64()?,
                agreed_since: text(&json["agreed_since"])?,
                on_hold,
                position,
                json,
            }))
        } else {
            let reasons = json["reasons"].as_array()?;
            let mut reasons: Vec<_> =
                reasons.iter().filter_map(|reason| text(&reason["code"])).collect();
            if is_refused {
                reasons.push("test".to_owned());
            }
            Some(Self::No(No { reasons, on_hold, position, json }))
        }
    }
}

/// Whether an answer says that its conversation is on hold: one to a question, or one with the
/// intervals of `/agreed`. In doubt it does, so nothing is removed that has to stay.
#[must_use]
pub fn is_on_hold(json: &Value) -> bool {
    !matches!(json["held"], Value::Null | Value::Bool(false))
}

/// Whether an answer comes from a server that runs with an emulation. In doubt it does.
pub(crate) fn is_test(json: &Value) -> bool {
    !matches!(json["test"], Value::Null | Value::Bool(false))
}
