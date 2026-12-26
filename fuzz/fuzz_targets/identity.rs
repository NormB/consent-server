// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the `Identity` headers of a call: any caller writes them, and the switchboard
//! passes them on. One header on each line, or its parts (`consent_fuzz::tokens`). Reaches the parameters, the parts of the
//! `PASSporT`, its JSON, the numbers, and the check of the signature.
#![no_main]
use consent_server::fuzzing;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Some(text) = consent_fuzz::tokens(data) {
        let _ = fuzzing::identity(&text, consent_fuzz::PROVIDER);
    }
});
