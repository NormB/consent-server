// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the signed form of a record and of a receipt. The first byte says whether the rest
//! is a text to sign, and the next two where the signed one is then changed: a changed one
//! must never open.
#![no_main]
use consent_server::fuzzing;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Some((&[how, high, low], text)) = data.split_first_chunk() else { return };
    if let Ok(text) = std::str::from_utf8(text) {
        fuzzing::receipt(text, how & 1 != 0, usize::from(u16::from_be_bytes([high, low])));
    }
});
