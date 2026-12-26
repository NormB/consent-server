// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the answers of rtpengine that the gate reads: one bencoded dictionary in a
//! datagram, up to 65,536 bytes.
#![no_main]
use libfuzzer_sys::fuzz_target;

// The gate is part of the program `consent-client` and in no library, so its file is read
// here.
#[path = "../../crates/consent-client/src/gate/ng.rs"]
#[expect(dead_code, reason = "the target needs the reader of answers alone")]
mod ng;

fuzz_target!(|data: &[u8]| {
    if let Err(error) = ng::outcome(data) {
        let _ = error.to_string();
    }
});
