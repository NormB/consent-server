// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the certificates that a token names: the PEM or DER of a chain, its path to an
//! authority, the limits and the extensions of each, and the own reader of DER.
#![no_main]
use consent_server::fuzzing;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ =
        fuzzing::certificates(data, consent_fuzz::ROOT, consent_fuzz::NOW, consent_fuzz::NUMBER);
});
