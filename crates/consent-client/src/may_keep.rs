// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What may be kept of the data about a call.

use std::collections::BTreeSet;
use std::time::Duration;

use serde_json::Value;

use crate::{Answer, HeldYes};

/// The purpose that is asked for.
pub(crate) const CALL_DATA: &str = "call-data";

/// A thing that is known of a call without listening to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Field {
    /// Who called.
    From,
    /// Who was called.
    To,
    /// When the call began.
    Start,
    /// How long it took.
    Duration,
    /// How it ended.
    Outcome,
    /// Its Call-ID, only as a code with a key.
    CallId,
    /// The address that a party called from.
    Ip,
    /// The device or program of a party.
    UserAgent,
    /// What the check of a signed number said.
    StirResult,
    /// The account of a party.
    Account,
}

impl Field {
    const ALL: [Self; 10] = [
        Self::From,
        Self::To,
        Self::Start,
        Self::Duration,
        Self::Outcome,
        Self::CallId,
        Self::Ip,
        Self::UserAgent,
        Self::StirResult,
        Self::Account,
    ];

    /// Its name in the rules and the answers of the server.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::From => "from",
            Self::To => "to",
            Self::Start => "start",
            Self::Duration => "duration",
            Self::Outcome => "outcome",
            Self::CallId => "call_id",
            Self::Ip => "ip",
            Self::UserAgent => "user_agent",
            Self::StirResult => "stir_result",
            Self::Account => "account",
        }
    }

    /// Whether it is about a person of the call, and not about the call alone.
    #[must_use]
    pub const fn is_of_party(self) -> bool {
        !matches!(self, Self::Start | Self::Duration | Self::Outcome | Self::CallId)
    }

    /// The field with this name.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|field| field.name() == name)
    }
}

/// What a yes covers. A program that knows of more people than `places` has in it keeps nothing
/// about a person: the server was not told of everybody.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Agreed {
    /// Whether the yes can still be used. Look right before the data is stored.
    pub held: HeldYes,
    /// The name of the decision, for [`Client::end`](crate::Client::end).
    pub decision: String,
    /// What is covered of the call. Nothing in it is about a person.
    pub fields: Vec<Field>,
    /// The places in the call, from 0, of the parties that agreed. Each is there once.
    pub parties: Vec<usize>,
    /// What is covered of each of these parties, and of no other one.
    pub party_fields: Vec<Field>,
    /// How many places the call has, those of programs too. 0 if the server does not say it.
    pub places: usize,
    /// Whether the call is on hold, so that nothing that is stored of it may be removed, as in
    /// [`MayKeep::Held`].
    pub on_hold: bool,
}

/// Another reason to keep something, which the operator has written into the rules. It is no
/// yes.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Basis {
    /// Its name in the rules.
    pub name: String,
    /// `contract`, `legal_obligation` or `legitimate_interests`.
    pub lawful_basis: String,
    /// The only things that may be kept.
    pub fields: Vec<Field>,
    /// For how many days.
    pub days: u32,
}

/// What may be kept of the data about a call.
#[derive(Debug, Clone)]
#[must_use = "what it does not name must not be kept"]
#[non_exhaustive]
pub enum MayKeep {
    /// Everybody who is a person agreed, to what it lists.
    Full(Agreed),
    /// There is a yes, but not of everybody: somebody did not answer, and the rule does not need
    /// them. What is about a person may be kept of those in `parties` alone, so a program that
    /// cannot tell them apart keeps `fields` and nothing else.
    Part(Agreed),
    /// There is a no, and the operator has other reasons. Each has its own fields and its own
    /// time, so what is kept for one of them is no copy for another one.
    Fields(Vec<Basis>),
    /// There is a no, and the call is on hold: what is stored of it already has to stay until a
    /// later answer is another one, and may be used for nothing. [`NotSure`](Self::NotSure) and an
    /// error are no such answer. Nothing new may be kept, but for what the operator has other
    /// reasons for, as in [`Fields`](Self::Fields).
    Held(Vec<Basis>),
    /// There is a no and nothing else.
    Nothing,
    /// The server is not sure of itself, or it emulates signed numbers. Nothing new may be kept,
    /// and nothing may be used. It says nothing of a hold, so what is stored already stays as it
    /// is until there is another answer.
    NotSure,
}

impl MayKeep {
    /// What an answer for `call-data` allows, to a question that was sent at `sent`.
    ///
    /// Only what can be read whole counts: a field with an unknown name is left out, and so is a
    /// basis without a name, a time or a field. A server that is not ready, or one that emulates
    /// signed numbers, gives [`NotSure`](Self::NotSure).
    pub fn of(answer: &Answer, sent: Duration) -> Self {
        match answer {
            Answer::Yes(yes) => {
                let Some(held) = HeldYes::new(answer, sent) else { return Self::Nothing };
                let covered = &yes.json["party_fields"];
                let (_, of_call) = split(&yes.json["fields"]);
                let (of_party, _) = split(&covered["fields"]);
                let parties = places(&covered["parties"]);
                let programs = places(&yes.json["programs"]);
                let count = yes.json["places"].as_u64().and_then(|count| count.try_into().ok());
                let count: usize = count.unwrap_or_default();
                // Each place is one that agreed or a program, and no place is left.
                let is_full = !parties.is_empty()
                    && count > 0
                    && parties.union(&programs).copied().eq(0..count);
                let agreed = Agreed {
                    held,
                    decision: yes.decision.clone(),
                    fields: of_call,
                    parties: parties.into_iter().collect(),
                    party_fields: of_party,
                    places: count,
                    on_hold: yes.on_hold,
                };
                if is_full { Self::Full(agreed) } else { Self::Part(agreed) }
            }
            Answer::No(no) => {
                if no.reasons.iter().any(|reason| reason == "not-ready" || reason == "test") {
                    return Self::NotSure;
                }
                let bases = no.json["other_basis"].as_array().into_iter().flatten();
                let bases: Vec<_> = bases.filter_map(basis).collect();
                if no.on_hold {
                    Self::Held(bases)
                } else if bases.is_empty() {
                    Self::Nothing
                } else {
                    Self::Fields(bases)
                }
            }
        }
    }
}

fn fields(names: &Value) -> Vec<Field> {
    let names = names.as_array().into_iter().flatten();
    names.filter_map(|name| Field::named(name.as_str()?)).collect()
}

/// The places in a list, each once.
fn places(list: &Value) -> BTreeSet<usize> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|place| place.as_u64()?.try_into().ok()).collect()
}

/// Those that are about a person, and the others.
fn split(names: &Value) -> (Vec<Field>, Vec<Field>) {
    fields(names).into_iter().partition(|field| field.is_of_party())
}

fn basis(json: &Value) -> Option<Basis> {
    let basis = Basis {
        name: json["name"].as_str()?.to_owned(),
        lawful_basis: json["lawful_basis"].as_str()?.to_owned(),
        fields: fields(&json["fields"]),
        days: u32::try_from(json["days"].as_u64()?).ok()?,
    };
    Some(basis).filter(|basis| basis.days > 0 && !basis.fields.is_empty())
}

#[cfg(test)]
mod tests {
    use std::slice;

    use serde_json::json;

    use super::*;
    use crate::boot_time;

    const NONE: [Vec<Field>; 0] = [];

    fn read(mut answer: Value, allow_test: bool) -> MayKeep {
        answer["position"] = json!({"epoch": "e", "seq": 1});
        MayKeep::of(&Answer::read(answer, allow_test).expect("an answer"), boot_time())
    }

    fn no(other_basis: &Value) -> Value {
        json!({"allow": false, "reasons": [{"code": "refused"}], "other_basis": other_basis})
    }

    fn whole() -> Value {
        json!({
            "name": "billing", "lawful_basis": "contract", "fields": ["from", "start"],
            "days": 180,
        })
    }

    /// The fields of each basis, or nothing.
    fn bases(answer: Value) -> Vec<Vec<Field>> {
        match read(answer, false) {
            MayKeep::Fields(bases) => bases.into_iter().map(|basis| basis.fields).collect(),
            MayKeep::Nothing => Vec::new(),
            MayKeep::NotSure => panic!("this is an answer"),
            MayKeep::Held(_) => panic!("there is no hold"),
            MayKeep::Full(agreed) | MayKeep::Part(agreed) => panic!("this is no yes: {agreed:?}"),
        }
    }

    #[test]
    fn beside_a_no_only_what_a_whole_basis_lists_may_be_kept() {
        let listed = vec![Field::From, Field::Start];
        assert_eq!(bases(no(&json!([whole()]))), slice::from_ref(&listed));
        // What this version does not know is not kept, and not taken for something else.
        let mut more = whole();
        more["fields"] = json!(["from", "digits", "start", 7]);
        assert_eq!(bases(no(&json!([more, whole()]))), [listed.clone(), listed.clone()]);
        for (name, value) in [
            ("name", Value::Null),
            ("lawful_basis", Value::Null),
            ("days", Value::Null),
            ("days", json!(0)),
            ("days", json!(-1)),
            ("fields", json!([])),
            ("fields", json!(["digits"])),
            ("fields", json!("from")),
        ] {
            let mut damaged = whole();
            damaged[name] = value;
            let what = format!("{name}: {damaged}");
            assert_eq!(bases(no(&json!([damaged, whole()]))), slice::from_ref(&listed), "{what}");
        }
        for nothing in [Value::Null, json!([]), json!({}), json!("billing")] {
            assert_eq!(bases(no(&nothing)), NONE, "{nothing}");
        }
    }

    #[test]
    fn a_hold_is_passed_on_and_allows_nothing_new() {
        // What cannot be understood is a hold too: nothing is removed in doubt.
        for held in [json!(true), json!("legal-hold"), json!(1), json!({}), json!([])] {
            for (other_basis, count) in [(Value::Null, 0), (json!([whole()]), 1)] {
                let mut answer = no(&other_basis);
                answer["held"] = held.clone();
                let answer = read(answer, false);
                let MayKeep::Held(bases) = answer else { panic!("a hold: {held} {answer:?}") };
                assert_eq!(bases.len(), count, "{held}");
            }
        }
        for held in [Value::Null, json!(false)] {
            let mut answer = no(&Value::Null);
            answer["held"] = held;
            assert!(matches!(read(answer, false), MayKeep::Nothing));
        }
        // Beside a yes it changes nothing of what may be kept.
        let yes = json!({
            "allow": true, "decision": "dec_1", "max_age_s": 60, "held": true,
            "agreed_since": "2026-12-25T10:00:00Z", "fields": ["start"],
        });
        let MayKeep::Part(agreed) = read(yes, false) else { panic!("a yes") };
        assert!(agreed.on_hold);
        assert_eq!(agreed.fields, [Field::Start]);
    }

    #[test]
    fn a_server_that_is_not_sure_or_for_tests_allows_nothing_and_ends_no_hold() {
        // With and without the word: nobody may take its absence for the end of a hold.
        for held in [Value::Null, json!(true)] {
            let mut answer = no(&json!([whole()]));
            answer["reasons"] = json!([{"code": "not-ready"}]);
            answer["held"] = held;
            assert!(matches!(read(answer, false), MayKeep::NotSure));
        }
        let mut answer = no(&json!([whole()]));
        answer["test"] = true.into();
        assert!(matches!(read(answer.clone(), false), MayKeep::NotSure));
        assert!(matches!(read(answer, true), MayKeep::Fields(_)), "it was asked for");
    }

    #[test]
    fn a_yes_covers_what_it_names_and_nothing_else() {
        let mut answer = json!({
            "allow": true, "decision": "dec_1", "max_age_s": 0,
            "agreed_since": "2026-12-25T10:00:00Z", "fields": ["start", "from", "digits"],
            "party_fields": {"parties": [1, 1, -1], "fields": ["from", "outcome", "ip"]},
            "places": 2, "programs": [0],
        });
        let MayKeep::Full(mut agreed) = read(answer.clone(), false) else { panic!("a yes") };
        assert_eq!((agreed.decision.as_str(), agreed.parties), ("dec_1", vec![1]));
        assert_eq!(agreed.fields, [Field::Start]);
        assert_eq!(agreed.party_fields, [Field::From, Field::Ip]);
        assert!(agreed.held.may_use(boot_time()));
        // A server before 0.3 does not say what is covered.
        answer["fields"] = Value::Null;
        answer["party_fields"] = Value::Null;
        let MayKeep::Part(agreed) = read(answer.clone(), false) else { panic!("a yes") };
        assert!(agreed.fields.is_empty() && agreed.party_fields.is_empty());
        answer["test"] = true.into();
        assert!(matches!(read(answer, false), MayKeep::NotSure));
    }

    #[test]
    fn a_yes_is_full_only_if_every_place_agreed_or_is_a_program() {
        for (parties, programs, places, expected) in [
            (json!([0, 1]), json!([]), json!(2), true),
            (json!([0]), json!([1]), json!(2), true),
            (json!([1, 0, 1]), json!([1]), json!(2), true),
            (json!([0]), json!([]), json!(2), false),
            (json!([0, 2]), json!([1]), json!(4), false),
            // There is nobody who agreed, or a place that the call has not.
            (json!([]), json!([0, 1]), json!(2), false),
            (json!([0, 5]), json!([1]), json!(2), false),
            // A server before 0.3.1 does not say it.
            (json!([0, 1]), Value::Null, Value::Null, false),
            (json!([0, 1]), Value::Null, json!(0), false),
        ] {
            let answer = json!({
                "allow": true, "decision": "dec_1", "max_age_s": 60,
                "agreed_since": "2026-12-25T10:00:00Z",
                "party_fields": {"parties": parties, "fields": ["from"]},
                "places": places, "programs": programs,
            });
            let what = answer.to_string();
            assert_eq!(matches!(read(answer.clone(), false), MayKeep::Full(_)), expected, "{what}");
            assert_eq!(matches!(read(answer, false), MayKeep::Part(_)), !expected, "{what}");
        }
    }

    #[test]
    fn each_field_has_a_name_of_its_own() {
        for field in Field::ALL {
            assert_eq!(Field::named(field.name()), Some(field));
        }
        assert_eq!(Field::named("From"), None);
    }
}
