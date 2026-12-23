// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What was seen or checked, and the level that follows from it.

/// How sure it is that a participant of a call is a certain person.
///
/// It is worked out from [`Evidence`]; nobody states it. These are not the
/// identity assurance levels of NIST SP 800-63A.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Level {
    /// 0: the person said a name, or nothing.
    Claimed,
    /// 1: a telephone company vouches for the number, and it was on the
    /// person's file before the call. [`Rules`](crate::Rules) cannot ask for
    /// it yet: nothing checks a signature.
    NumberAttested,
    /// 2: whoever holds a contact that was known before the call was in touch
    /// with this caller and approved this request.
    ContactConfirmed,
    /// 3: a login or a checked identity document. No [`Evidence`] gives it, and
    /// [`Rules`](crate::Rules) cannot ask for it.
    IdentityChecked,
}

impl Level {
    /// The number of the level, 0 to 3.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            Self::Claimed => 0,
            Self::NumberAttested => 1,
            Self::ContactConfirmed => 2,
            Self::IdentityChecked => 3,
        }
    }

    /// The level with this number, if there is one.
    #[must_use]
    pub fn from_number(number: u8) -> Option<Self> {
        [Self::Claimed, Self::NumberAttested, Self::ContactConfirmed, Self::IdentityChecked]
            .into_iter()
            .find(|level| level.number() == number)
    }
}

/// What the telephone company that signed a call says about the number
/// (ATIS-1000074, section 5.2.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Attestation {
    /// A: it knows its customer and the customer's right to the number.
    Full,
    /// B: it knows its customer, not the right to the number.
    Partial,
    /// C: the call only came in through it.
    Gateway,
}

/// The way on which a person was asked to confirm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Channel {
    /// The operator's app on the person's device.
    App,
    /// A text message to the person's number, answered over the same way.
    TextMessage,
    /// A new call to the person's number.
    NewCall,
    /// An email. It gives no level: NIST SP 800-63B-4, section 3.1.3, does not
    /// allow it for this.
    Email,
}

/// What the person's file said about the number or address that was used, when
/// the call began. Only a contact that is the person's alone says anything
/// about the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Contact {
    /// It was not on file, or it was added during the call.
    NotOnFile,
    /// More people may answer it: a household, a landline, a company, or a
    /// number that is on the file of somebody else too.
    Shared,
    /// It is the person's alone: an app, or a personal mobile number.
    Personal {
        /// For how many seconds it had been on file, unchanged.
        unchanged_s: u64,
        /// How many seconds ago it was last confirmed to be this person's.
        /// Numbers are given to new owners.
        confirmed_ago_s: u64,
    },
}

const DAY_S: u64 = 24 * 60 * 60;
/// How long a contact has to be on file, unchanged, before a call.
const UNCHANGED_S: u64 = 7 * DAY_S;
/// How long a contact counts after it was last confirmed.
const CONFIRMED_WITHIN_S: u64 = 365 * DAY_S;

impl Contact {
    /// Whether it says anything about the person.
    fn counts(self) -> bool {
        matches!(self, Self::Personal { unchanged_s, confirmed_ago_s }
            if unchanged_s >= UNCHANGED_S && confirmed_ago_s <= CONFIRMED_WITHIN_S)
    }
}

/// One thing that was seen or checked about a participant or an answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Evidence {
    /// Somebody said it, or pressed a key. Nothing was checked.
    Claim,
    /// A STIR/SHAKEN signature on the calling number (RFC 8224, RFC 8588).
    SignedNumber {
        /// What the signer says.
        attestation: Attestation,
        /// Signature, certificate, numbers and time were all found good, and
        /// the token was not seen in another call.
        checks_passed: bool,
        /// The calling number.
        contact: Contact,
    },
    /// The carrier's own word that it checked such a signature.
    CarrierVerdict {
        /// What the carrier says that the signer says.
        attestation: Attestation,
        /// The operator has listed this trunk as one to believe.
        trusted_trunk: bool,
        /// The calling number.
        contact: Contact,
    },
    /// The operator called the person.
    CalledNumber {
        /// The number that was called.
        contact: Contact,
    },
    /// The switchboard reports a member of staff who is logged in on this
    /// line. Only for people whom the operator has marked as staff.
    StaffLogin,
    /// The request was shown to a contact, and the contact agreed.
    Confirmation {
        /// The way to the contact.
        channel: Channel,
        /// The contact.
        contact: Contact,
        /// The contact sent back the code that was spoken in this very call.
        /// Without it, nothing connects the contact with the caller.
        code_from_call: bool,
        /// A word that was only in the message came back too, or the operator
        /// dialled the contact. Without it, the answer may come from somebody
        /// with a false sender.
        reached_contact: bool,
        /// The contact is the number that is calling. Then this adds little
        /// more than the lock of the screen.
        same_number: bool,
    },
}

impl Evidence {
    /// The level that this evidence reaches on its own.
    #[must_use]
    pub fn level(self) -> Level {
        match self {
            Self::SignedNumber { attestation: Attestation::Full, checks_passed: true, contact }
            | Self::CarrierVerdict {
                attestation: Attestation::Full,
                trusted_trunk: true,
                contact,
            }
            | Self::CalledNumber { contact }
                if contact.counts() =>
            {
                Level::NumberAttested
            }
            Self::Confirmation {
                channel: Channel::App | Channel::TextMessage | Channel::NewCall,
                contact,
                code_from_call: true,
                reached_contact: true,
                ..
            } if contact.counts() => Level::ContactConfirmed,
            Self::StaffLogin => Level::ContactConfirmed,
            _ => Level::Claimed,
        }
    }

    /// A fixed name for the way that was used. Two ways of one level fail
    /// differently, so an answer names the way too.
    #[must_use]
    pub fn method(self) -> &'static str {
        match self {
            Self::Claim => "claim",
            Self::SignedNumber { .. } => "signed-number",
            Self::CarrierVerdict { .. } => "carrier-verdict",
            Self::CalledNumber { .. } => "called-number",
            Self::StaffLogin => "staff-login",
            Self::Confirmation { same_number: true, .. } => "same-number",
            Self::Confirmation { channel: Channel::App, .. } => "app",
            Self::Confirmation { channel: Channel::TextMessage, .. } => "text-message",
            Self::Confirmation { channel: Channel::NewCall, .. } => "new-call",
            Self::Confirmation { channel: Channel::Email, .. } => "email",
        }
    }

    /// The strongest of `evidence`; no evidence is a claim. With
    /// `refuse_same_number`, a confirmation by the calling number is left out.
    pub(crate) fn strongest(evidence: &[Self], refuse_same_number: bool) -> Self {
        evidence
            .iter()
            .copied()
            .filter(|one| {
                !(refuse_same_number && matches!(one, Self::Confirmation { same_number: true, .. }))
            })
            .max_by_key(|one| one.level())
            .unwrap_or(Self::Claim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THEIRS: Contact = Contact::Personal { unchanged_s: 400 * DAY_S, confirmed_ago_s: DAY_S };

    /// The code and the word came back from this contact.
    fn confirmed(channel: Channel, contact: Contact) -> Evidence {
        Evidence::Confirmation {
            channel,
            contact,
            code_from_call: true,
            reached_contact: true,
            same_number: false,
        }
    }

    #[test]
    fn only_a_checked_full_attestation_of_a_personal_number_gives_level_1() {
        for attestation in [Attestation::Full, Attestation::Partial, Attestation::Gateway] {
            for checked in [true, false] {
                for contact in [THEIRS, Contact::Shared, Contact::NotOnFile] {
                    let good = attestation == Attestation::Full && checked && contact == THEIRS;
                    let expected = if good { Level::NumberAttested } else { Level::Claimed };
                    let signed =
                        Evidence::SignedNumber { attestation, checks_passed: checked, contact };
                    let carrier =
                        Evidence::CarrierVerdict { attestation, trusted_trunk: checked, contact };
                    assert_eq!(signed.level(), expected, "{signed:?}");
                    assert_eq!(carrier.level(), expected, "{carrier:?}");
                }
            }
        }
    }

    #[test]
    fn a_call_to_a_personal_number_gives_level_1() {
        for (contact, expected) in [
            (THEIRS, Level::NumberAttested),
            (Contact::Shared, Level::Claimed),
            (Contact::NotOnFile, Level::Claimed),
        ] {
            assert_eq!(Evidence::CalledNumber { contact }.level(), expected, "{contact:?}");
        }
    }

    #[test]
    fn a_contact_is_neither_too_new_nor_too_old() {
        for (unchanged_s, confirmed_ago_s, good) in [
            (0, 0, false),
            (6 * DAY_S, 0, false),
            (7 * DAY_S - 1, 0, false),
            (7 * DAY_S, 0, true),
            (800 * DAY_S, 365 * DAY_S, true),
            (800 * DAY_S, 365 * DAY_S + 1, false),
        ] {
            let contact = Contact::Personal { unchanged_s, confirmed_ago_s };
            for channel in [Channel::App, Channel::TextMessage, Channel::NewCall] {
                let expected = if good { Level::ContactConfirmed } else { Level::Claimed };
                assert_eq!(confirmed(channel, contact).level(), expected, "{contact:?}");
            }
            let expected = if good { Level::NumberAttested } else { Level::Claimed };
            assert_eq!(Evidence::CalledNumber { contact }.level(), expected, "{contact:?}");
        }
    }

    #[test]
    fn a_confirmation_needs_a_personal_contact() {
        for contact in [Contact::Shared, Contact::NotOnFile] {
            let evidence = confirmed(Channel::TextMessage, contact);
            assert_eq!(evidence.level(), Level::Claimed, "{evidence:?}");
        }
    }

    #[test]
    fn a_confirmation_needs_the_code_of_the_call_and_the_word_of_the_message() {
        for (code_from_call, reached_contact, expected) in [
            (true, true, Level::ContactConfirmed),
            (true, false, Level::Claimed),
            (false, true, Level::Claimed),
            (false, false, Level::Claimed),
        ] {
            let evidence = Evidence::Confirmation {
                channel: Channel::TextMessage,
                contact: THEIRS,
                code_from_call,
                reached_contact,
                same_number: false,
            };
            assert_eq!(evidence.level(), expected, "{evidence:?}");
        }
    }

    #[test]
    fn email_gives_no_level() {
        assert_eq!(confirmed(Channel::Email, THEIRS).level(), Level::Claimed);
    }

    #[test]
    fn staff_who_are_logged_in_have_level_2() {
        assert_eq!(Evidence::StaffLogin.level(), Level::ContactConfirmed);
    }

    #[test]
    fn the_strongest_evidence_counts_and_none_is_a_claim() {
        let called = Evidence::CalledNumber { contact: THEIRS };
        assert_eq!(Evidence::strongest(&[Evidence::Claim, called, Evidence::Claim], false), called);
        assert_eq!(Evidence::strongest(&[], false), Evidence::Claim);
    }

    #[test]
    fn levels_have_the_numbers_0_to_3() {
        for number in 0..=3 {
            assert_eq!(Level::from_number(number).map(Level::number), Some(number));
        }
        assert_eq!(Level::from_number(4), None);
    }
}
