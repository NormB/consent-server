// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the cut of a recording to the time of a yes. rtpengine writes the file, and what
//! the callers sent is in it. The first two bytes are the times to keep, in seconds after
//! the first packet of the seeds; the rest is the file.
#![no_main]
use libfuzzer_sys::fuzz_target;

// Part of the program `consent-client`, as in `ng_answer`.
#[path = "../../crates/consent-client/src/gate/pcap.rs"]
mod pcap;

fuzz_target!(|data: &[u8]| {
    let Some((&[from, until], file)) = data.split_first_chunk() else { return };
    let second = |after: u8| (consent_fuzz::NOW + u64::from(after)) * 1000;
    let mut kept = Vec::new();
    let cut = pcap::cut(&mut &file[..], &mut kept, (second(from), second(until)));
    if let Ok(count) = cut {
        assert!(kept.len() <= file.len(), "more is kept than there was");
        // What was cut out is a recording too, and nothing more is cut from it.
        let mut again = Vec::new();
        let same = pcap::cut(&mut &kept[..], &mut again, (0, u64::MAX));
        assert_eq!(same.ok(), Some(count), "the cut file has other packets");
        assert_eq!(again, kept, "the cut file is another one");
    }
});
