// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the targets share: the authority that the seeds were made with, and a directory
//! for the files of one input.
//!
//! `make_seeds.py` wrote the certificates in `authority/` with `consent-server stir-test`.
//! No telephone company knows them, and their keys were thrown away.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// When the seeds were made, in seconds since 1970. The targets check certificates for
/// this time, so that the seeds stay good after a year.
pub const NOW: u64 = include!("../authority/now");

/// The calling number in the seeds.
pub const NUMBER: &str = "12025550100";

/// The authority that vouches for the certificates in the seeds of `certificate`.
pub const ROOT: &[u8] = include_bytes!("../authority/root.der");

/// The service provider that signed the token in the seeds of `identity`.
pub const PROVIDER: &[u8] = include_bytes!("../authority/provider.der");

/// Who signed the list of authorities in the seeds of `trust_list`.
pub const LIST_SIGNER: &[u8] = include_bytes!("../authority/list-signer.der");

/// Who signed the list of certificates that were taken back.
pub const REVOKED_SIGNER: &[u8] = include_bytes!("../authority/revoked-signer.der");

/// A new directory, removed when it is dropped: in memory where the machine has
/// `/dev/shm`, because the stop log waits for the disk at each write.
///
/// # Errors
///
/// If it cannot be made.
pub fn scratch() -> std::io::Result<tempfile::TempDir> {
    tempfile::tempdir_in("/dev/shm").or_else(|_| tempfile::tempdir())
}

/// The text of an input that has signed tokens in it.
///
/// After a first byte of 1, each three lines are one token that is not encoded yet: its
/// header, its claims, and its signature with what follows it. They are encoded here, so
/// that a change reaches the JSON and not only the letters that it is written in. Every
/// other input is the text itself. `None` if that is none.
#[must_use]
pub fn tokens(input: &[u8]) -> Option<String> {
    let Some(parts) = input.strip_prefix(&[1]) else {
        return std::str::from_utf8(input).ok().map(ToOwned::to_owned);
    };
    let lines: Vec<_> = parts.split(|byte| *byte == b'\n').collect();
    let tokens = lines.chunks_exact(3).map(|token| {
        let [header, claims] = [token[0], token[1]].map(|part| URL_SAFE_NO_PAD.encode(part));
        Some(format!("{header}.{claims}.{}", std::str::from_utf8(token[2]).ok()?))
    });
    tokens.collect::<Option<Vec<_>>>().map(|tokens| tokens.join("\n"))
}
