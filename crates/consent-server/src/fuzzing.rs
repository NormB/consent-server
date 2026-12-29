// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the targets in `fuzz/` call. Only `cargo fuzz` builds this module, with
//! `--cfg fuzzing`; no program that is released has it.

use std::path::Path;
use std::sync::OnceLock;

use crate::crypto::{Hash, Signer, SigningAlgorithm};
use crate::model::Hearings;
use crate::place::Place;
use crate::stop_log::{Again, Line, StopLog};

pub use crate::stir::fuzz::{certificates, identity, lists, number_list};

/// The key of the chain of the stop logs in `fuzz/seeds/stop_log/`.
const STOPS: Hash = [7; 48];

/// Opens the stop log in `directory`. If it is whole, one more act and one more no that was said
/// again are added to it, and have to be there when the log is opened again. Returns whether it
/// was whole.
///
/// # Panics
///
/// If a log that was read cannot be continued.
#[must_use]
pub fn stop_log(directory: &Path) -> bool {
    let Ok((mut log, Ok(found))) = StopLog::open(directory, &STOPS) else { return false };
    let Ok(repeated) = found.repeated else { return false };
    let before = found.lines.last().map_or([0; 48], |line| line.mac);
    let number = found.lines.len() as u64 + 1;
    let line = Line::new(&STOPS, &before, number, b"one more".to_vec());
    log.add(std::slice::from_ref(&line)).expect("a line is added");
    let mut repeated = repeated.unwrap_or_default();
    let place = Place::new("e".to_owned(), number);
    repeated.push(Again { handle: "rec_more".to_owned(), place, heard: Hearings::old(number) });
    log.add_again(&STOPS, &repeated[repeated.len() - 1..]).expect("a no is added");
    drop(log);
    let (_, again) = StopLog::open(directory, &STOPS).expect("the log is free");
    let again = again.expect("the log is whole");
    assert_eq!(again.mark, found.mark, "the mark was changed");
    assert_eq!(again.repeated, Ok(Some(repeated)), "the noes said again were changed");
    assert_eq!(again.lines[..found.lines.len()], found.lines[..], "the old lines were changed");
    assert_eq!(again.lines.last(), Some(&line), "the new line is not there");
    true
}

/// Opens `signed` as a receipt of this server. With `sign`, the input is first signed as
/// one, and then has to open with its own text, and not at all after the byte at `place`
/// was changed.
///
/// # Panics
///
/// If a good receipt is refused or a changed one is taken.
pub fn receipt(input: &str, sign: bool, place: usize) {
    const KIND: &str = "consent-record+json";
    static SIGNER: OnceLock<(Signer, String)> = OnceLock::new();
    let (signer, header) = SIGNER.get_or_init(|| {
        let (signer, _) = Signer::generate(SigningAlgorithm::MlDsa65).expect("a key");
        let empty = signer.sign(KIND, "").expect("a signature");
        (signer, empty.split('.').next().unwrap_or_default().to_owned())
    });
    let open = |kind: &str, signed: &str| {
        let opened = signer.public().open(kind, signed);
        // What is remembered of an earlier text changes nothing.
        for _ in 0..2 {
            assert_eq!(signer.open(kind, signed), opened, "it is remembered");
        }
        opened
    };
    if !sign {
        // The header of this key in front, so that what comes after it is read.
        assert_eq!(open(KIND, &format!("{header}.{input}")), None, "nobody signed this");
        assert_eq!(open(KIND, input), None, "nobody signed this");
        return;
    }
    let signed = signer.sign(KIND, input).expect("a signature");
    assert_eq!(open(KIND, &signed).as_deref(), Some(input), "its own text");
    assert_eq!(open("consent-checkpoint", &signed), None, "it is of another kind");
    let mut changed = signed.into_bytes();
    let place = place % changed.len();
    changed[place] = if changed[place] == b'A' { b'B' } else { b'A' };
    let changed = String::from_utf8(changed).expect("letters");
    assert_eq!(open(KIND, &changed), None, "it was changed at {place}");
}

/// Reads the text with which a contact answers a question.
///
/// # Panics
///
/// If what is compared with the word and the code is more than capital letters and digits.
pub fn confirmation(text: &str) {
    if let Some(said) = crate::service::read_confirmation(text) {
        let plain = said.bytes().all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
        assert!(plain && said.len() <= 200, "{said:?} is compared");
    }
}
