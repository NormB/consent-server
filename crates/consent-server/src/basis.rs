// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the operator may keep of a call without a yes, because a contract or a law asks for it.
//! It is named beside a no, and never makes one a yes.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::clock::{day, day_from_text};
use crate::model::{KindWord, word};
use crate::store::Session;

/// The purpose beside whose no a basis stands.
pub(crate) const CALL_DATA: &str = "call-data";
/// The longest time in a basis: ten years.
const MAX_DAYS: u64 = 3650;
/// Above this a start warns: a year, and time for the last invoice.
const LONG_DAYS: u64 = 400;
/// How a basis names who answers for it: a role, because a name is out of date one day.
const ROLE: &str = "role:";

/// A thing that is known of a call without listening to it. There are no others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Field {
    From,
    To,
    Start,
    Duration,
    Outcome,
    /// Only a code with a key over it.
    CallId,
    Ip,
    UserAgent,
    StirResult,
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

    /// Whether it is about one party, and not about the call.
    const fn is_of_party(self) -> bool {
        match self {
            Self::Start | Self::Duration | Self::Outcome | Self::CallId => false,
            Self::From
            | Self::To
            | Self::Ip
            | Self::UserAgent
            | Self::StirResult
            | Self::Account => true,
        }
    }

    fn read(name: &str) -> Result<Self, String> {
        let plain = name.to_ascii_lowercase().replace('-', "_");
        if NEVER.contains(&plain.as_str()) {
            return Err(format!(
                "{name} is never kept on a basis: what was said or keyed in, where somebody is, \
                 names, free text and the Identity token are no call data"
            ));
        }
        Self::ALL.into_iter().find(|field| word(field) == name).ok_or_else(|| {
            let all: Vec<_> = Self::ALL.iter().map(word).collect();
            format!("there is no field {name:?}, only {}", all.join(", "))
        })
    }
}

/// What somebody could take for call data.
const NEVER: [&str; 25] = [
    "audio",
    "content",
    "digits",
    "display_name",
    "dtmf",
    "identity",
    "identity_token",
    "key_presses",
    "keys",
    "location",
    "message",
    "name",
    "note",
    "notes",
    "passport",
    "position",
    "recording",
    "sentiment",
    "speech",
    "subject",
    "summary",
    "text",
    "topic",
    "transcript",
    "voiceprint",
];

/// The reasons of Article 6 of the GDPR on which call data can be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum LawfulBasis {
    Contract,
    LegalObligation,
    /// It ends with an objection.
    LegitimateInterests,
}

impl LawfulBasis {
    const ALL: [Self; 3] = [Self::Contract, Self::LegalObligation, Self::LegitimateInterests];

    fn read(name: &str) -> Result<Self, String> {
        if name == "consent" {
            return Err("lawful_basis: consent is a yes, and a basis stands beside a no: ask for \
                        call-data instead"
                .to_owned());
        }
        Self::ALL.into_iter().find(|basis| word(basis) == name).ok_or_else(|| {
            let all: Vec<_> = Self::ALL.iter().map(word).collect();
            format!("lawful_basis: there is no {name:?} for call data, only {}", all.join(", "))
        })
    }
}

/// `[basis.NAME]` in the file of rules. Each name is required.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    lawful_basis: String,
    fields: Vec<String>,
    days: u64,
    document: String,
    responsible: String,
    review: toml::value::Datetime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Basis {
    name: String,
    law: LawfulBasis,
    fields: Vec<Field>,
    days: u64,
    /// Where it is written down why this basis is a good one.
    document: String,
    responsible: String,
    /// The last day on which it is offered.
    review: String,
}

impl Basis {
    /// `shown` checks a text that somebody reads.
    pub(crate) fn read(
        name: String,
        entry: Entry,
        shown: impl Fn(&str, String) -> Result<String, String>,
    ) -> Result<Self, String> {
        let law = LawfulBasis::read(&entry.lawful_basis)?;
        let mut fields = Vec::with_capacity(entry.fields.len());
        for name in &entry.fields {
            let field = Field::read(name).map_err(|error| format!("fields: {error}"))?;
            if fields.contains(&field) {
                return Err(format!("fields: {name} is there twice"));
            }
            fields.push(field);
        }
        if fields.is_empty() {
            return Err("fields: it names none".to_owned());
        }
        if !(1..=MAX_DAYS).contains(&entry.days) {
            return Err(format!("days is 1 to {MAX_DAYS}"));
        }
        let document = shown("document", entry.document)?;
        let responsible = shown("responsible", entry.responsible)?;
        if responsible.strip_prefix(ROLE).is_none_or(|role| role.trim().is_empty()) {
            return Err(format!(
                "responsible begins with {ROLE:?} and names a role, such as {ROLE}billing"
            ));
        }
        let review = entry.review.to_string();
        if day_from_text(&review).is_none() {
            return Err("review is a day, such as 2027-06-30".to_owned());
        }
        Ok(Self { name, law, fields, days: entry.days, document, responsible, review })
    }

    /// Whether the day on which somebody has to look at it again is over.
    fn is_over(&self, now: u64) -> bool {
        day_from_text(&self.review).is_none_or(|review| day(now) > review)
    }

    /// Whether it can stand beside a no at `now`. After an objection a legitimate interest
    /// cannot.
    pub(crate) fn is_offered(&self, now: u64, has_objection: bool) -> bool {
        let is_ended = has_objection && self.law == LawfulBasis::LegitimateInterests;
        !is_ended && !self.is_over(now)
    }

    /// As whoever asks gets it.
    pub(crate) fn offer(&self) -> Value {
        json!({
            "name": self.name, "lawful_basis": self.law, "fields": self.fields,
            "days": self.days,
        })
    }

    /// As the journal has it.
    pub(crate) fn record(&self) -> Value {
        let mut record = self.offer();
        record["document"] = self.document.as_str().into();
        record["responsible"] = self.responsible.as_str().into();
        record["review"] = self.review.as_str().into();
        record
    }

    /// For the operator, at each start.
    pub(crate) fn describe(&self) -> String {
        let Self { name, days, document, responsible, review, .. } = self;
        let fields: Vec<_> = self.fields.iter().map(word).collect();
        format!(
            "basis {name}: {}, keeps {} for {days} days without a yes, until {review} \
             ({responsible}, {document})",
            word(&self.law),
            fields.join(", ")
        )
    }

    /// What is wrong with it at `now`, as a warning.
    pub(crate) fn warnings(&self, now: u64) -> Vec<String> {
        let Self { name, days, review, .. } = self;
        let mut warnings = Vec::new();
        if self.is_over(now) {
            warnings.push(format!(
                "basis {name}: its review was due on {review}, and it is not offered any more"
            ));
        }
        if *days > LONG_DAYS {
            warnings.push(format!("basis {name}: {days} days are more than {LONG_DAYS}"));
        }
        warnings
    }
}

/// How many places a conversation has, and which of them are programs. A yes names those who
/// agreed: only beside this it shows that somebody did not answer.
pub(crate) fn with_places(answer: &mut Value, session: &Session) {
    let programs = session.parties.iter().filter(|party| party.kind == KindWord::Machine);
    answer["places"] = session.parties.len().into();
    answer["programs"] = programs.map(|party| party.place).collect();
}

/// What a yes for call data covers: what is known of the call, and of each party that agreed
/// what is about this party. `parties` are those.
pub(crate) fn covered(answer: &mut Value, parties: &[usize]) {
    let (of_party, of_call): (Vec<_>, Vec<_>) =
        Field::ALL.into_iter().partition(|field| field.is_of_party());
    answer["fields"] = json!(of_call);
    answer["party_fields"] = json!({"parties": parties, "fields": of_party});
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DAY_MS;
    use crate::rules_file::RulesFile;

    const GOOD: &str = "lawful_basis = 'legitimate_interests'\nfields = ['from', 'start']\n\
        days = 400\ndocument = 'assessment 7'\nresponsible = 'role:billing'\n\
        review = 2027-06-30";

    fn parse(basis: &str) -> Result<RulesFile, String> {
        RulesFile::parse(&format!(
            "version = 1\n[purpose.call-data]\nabout = 'participant'\n[basis.billing]\n{basis}"
        ))
    }

    #[test]
    fn a_basis_has_no_gap_and_is_not_consent() {
        parse(GOOD).expect("good rules");
        for line in GOOD.lines() {
            let (name, _) = line.split_once(" = ").expect("a name");
            let message = parse(&GOOD.replace(line, "")).expect_err(name);
            assert!(message.contains(name), "{message}");
        }
        for (old, new, expected) in [
            ("'legitimate_interests'", "'consent'", "consent is a yes"),
            ("'legitimate_interests'", "'vital_interests'", "only contract, legal_obligation"),
            ("'from', 'start'", "", "it names none"),
            ("'start'", "'from'", "twice"),
            ("'start'", "'colour'", "only from, to, start"),
            ("400", "0", "1 to 3650"),
            ("400", "3651", "1 to 3650"),
            ("'assessment 7'", "''", "document"),
            ("role:billing", "John", "role:"),
            ("role:billing", "role: ", "role:"),
            ("2027-06-30", "2027-06-30T10:00:00Z", "review is a day"),
            ("2027-06-30", "'soon'", "expected"),
            ("days", "day", "day"),
        ] {
            let message = parse(&GOOD.replacen(old, new, 1)).expect_err(new);
            assert!(message.contains(expected), "{new}: {message}");
        }
        // Without the purpose there is no answer beside which it could stand.
        let alone = format!("version = 1\n[basis.billing]\n{GOOD}");
        let message = RulesFile::parse(&alone).expect_err("refused");
        assert!(message.contains("call-data"), "{message}");
    }

    #[test]
    fn what_was_said_is_never_a_field_of_a_basis() {
        for name in NEVER {
            for name in [name.to_owned(), name.replace('_', "-").to_ascii_uppercase()] {
                let message = parse(&GOOD.replace("start", &name)).expect_err(&name);
                assert!(message.contains(&format!("{name} is never kept")), "{message}");
            }
        }
    }

    #[test]
    fn a_basis_is_offered_until_the_end_of_its_review_day() {
        let rules = parse(GOOD).expect("good rules");
        let review = day_from_text("2027-06-30").expect("a day") * DAY_MS;
        let last = review + DAY_MS - 1;
        assert_eq!(rules.offers(last, false).len(), 1);
        assert_eq!(rules.offers(last + 1, false).len(), 0);
        assert_eq!(rules.offers(last, true).len(), 0, "somebody objected");
        for (now, count) in [(last, 0), (last + 1, 1)] {
            let late = rules.gaps_at(now).iter().filter(|gap| gap.contains("review")).count();
            assert_eq!(late, count);
        }
        let long = parse(&GOOD.replace("400", "401")).expect("good rules");
        let warns = |rules: &RulesFile| rules.gaps_at(0).iter().any(|gap| gap.contains("401"));
        assert!(warns(&long) && !warns(&rules));
        // An objection ends no contract and no duty.
        for other in ["contract", "legal_obligation"] {
            let rules = parse(&GOOD.replace("legitimate_interests", other)).expect("good rules");
            assert_eq!(rules.offers(last, true).len(), 1, "{other}");
        }
    }
}
