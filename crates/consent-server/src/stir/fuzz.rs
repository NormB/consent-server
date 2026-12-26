// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! What the targets in `fuzz/` call of the check of signed numbers.

use super::certificate;
use super::der::item;
use super::passport::Passport;
use super::trust::{self, Trust};

/// The most certificates that are taken from an input, as from a host.
const MAX_CERTIFICATES: usize = 8;

/// Reads the values of the `Identity` headers of a call, one on each line, and checks the
/// signature with the key of `certificate`. Whether it was good.
///
/// # Panics
///
/// If a token was taken whose numbers are none.
#[must_use]
pub fn identity(text: &str, certificate: &[u8]) -> bool {
    let values: Vec<_> = text.lines().map(ToOwned::to_owned).collect();
    let Ok(passport) = Passport::of_call(&values) else { return false };
    for number in passport.dest.iter().chain([&passport.orig]) {
        let digits = number.bytes().all(|byte| byte.is_ascii_digit());
        assert!(digits && (1..=15).contains(&number.len()), "{number:?} is no number");
    }
    certificate::read(certificate)
        .is_some_and(|one| passport.verify(&one.public_key().subject_public_key.data).is_ok())
}

/// Checks the certificates of a service provider, up to `root`: PEM as a host sends it, or
/// one DER after the other. Whether they were good for a call from `orig`.
#[must_use]
pub fn certificates(input: &[u8], root: &[u8], now: u64, orig: &str) -> bool {
    let chain = if input.starts_with(b"-----") {
        std::str::from_utf8(input).ok().and_then(trust::certificates).unwrap_or_default()
    } else {
        let mut chain = Vec::new();
        let mut left = input;
        while let Some((_, _, rest)) = item(left)
            && chain.len() < MAX_CERTIFICATES
        {
            chain.push(left[..left.len() - rest.len()].to_vec());
            left = rest;
        }
        chain
    };
    if chain.len() > MAX_CERTIFICATES {
        return false;
    }
    certificate::ask_everything(&chain, now, orig);
    let trust = Trust::for_test(vec![root.to_vec()]);
    certificate::check_path(&chain, &trust, now, orig).is_ok()
}

/// Reads the list of the numbers that a certificate is for.
#[must_use]
pub fn number_list(der: &[u8], orig: &str) -> Option<bool> {
    certificate::covers(der, orig)
}

/// Reads an input as each of the lists of the policy administrator.
pub fn lists(input: &[u8], signer: &[u8]) {
    if let Some(signer) = certificate::read(signer) {
        trust::read_any(input, &signer);
    }
}
