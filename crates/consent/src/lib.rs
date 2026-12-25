// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
// The crate's page is its README, so the example there runs as a doc test.
#![doc = include_str!("../README.md")]

mod decide;
mod evidence;
mod model;
mod rules;

pub use decide::{Basis, Code, Decision, No, Question, Reason, Yes, may_i};
pub use evidence::{Attestation, Channel, Contact, Evidence, Level};
pub use model::{
    Answer, AnswerId, BadPurpose, Conversation, ConversationId, Detail, Party, PartyKind, PersonId,
    PersonLink, Prompt, Purpose, Recipient, Record, Scope, Subject, Time,
};
pub use rules::{About, MAX_AGE_LIMIT_S, Parties, PurposeRule, RuleError, Rules, Weakness};
