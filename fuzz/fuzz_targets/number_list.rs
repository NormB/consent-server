// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the list of numbers in a certificate (`TNAuthList`, RFC 8226), which the own
//! reader of DER reads. `certificate` reaches it only through a whole certificate.
#![no_main]
use consent_server::fuzzing;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = fuzzing::number_list(data, consent_fuzz::NUMBER);
});
