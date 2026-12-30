// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fuzz the files of the stop log, as a start reads them after a crash or from a backup.
//! The input is the four files, with a zero byte between them: the acts, the checkpoints, the
//! position and the noes that were said again. A log that is whole is continued and read again.
#![no_main]
use consent_server::fuzzing;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(directory) = consent_fuzz::scratch() else { return };
    let mut parts = data.splitn(4, |byte| *byte == 0);
    for name in ["stops.log", "checkpoints.log", "position", "repeated.log"] {
        let text = parts.next().unwrap_or_default();
        if std::fs::write(directory.path().join(name), text).is_err() {
            return;
        }
    }
    let _ = fuzzing::stop_log(directory.path());
});
