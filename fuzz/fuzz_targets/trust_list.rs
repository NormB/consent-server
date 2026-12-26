// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the two lists of the policy administrator: the signed list of authorities and the
//! list of the certificates that were taken back, with the names in it.
#![no_main]
use consent_server::fuzzing;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(text) = consent_fuzz::tokens(data) {
        fuzzing::lists(text.as_bytes(), consent_fuzz::LIST_SIGNER);
    }
    fuzzing::lists(data, consent_fuzz::REVOKED_SIGNER);
});
