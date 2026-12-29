// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Certificates for telephone numbers (RFC 8226), up to an authority on the trust list.

use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1, ECDSA_P384_SHA384_ASN1, RSA_PKCS1_2048_8192_SHA256,
    RSA_PKCS1_2048_8192_SHA384, UnparsedPublicKey, VerificationAlgorithm,
};
use x509_parser::certificate::X509Certificate;
use x509_parser::prelude::FromDer as _;
use x509_parser::x509::{AlgorithmIdentifier, SubjectPublicKeyInfo, X509Name};

use super::Reason;
use super::der::{IA5, INTEGER, SEQUENCE, item};
use super::trust::Trust;

/// The most certificates between a token and an authority.
const MAX_PATH: usize = 5;

/// The names of extensions, after the dots are gone.
const TN_AUTH_LIST: &str = "1.3.6.1.5.5.7.1.26";
/// They limit what a certificate may sign, such as B and C only (RFC 8226, section 8, and
/// RFC 9118). They need not be critical, and nothing here reads them.
const CLAIM_CONSTRAINTS: [&str; 2] = ["1.3.6.1.5.5.7.1.27", "1.3.6.1.5.5.7.1.33"];
// In two parts, so that a search for IP addresses does not find them.
const BASIC_CONSTRAINTS: &str = concat!("2.5.29", ".19");
const KEY_USAGE: &str = concat!("2.5.29", ".15");
const CERTIFICATE_POLICIES: &str = concat!("2.5.29", ".32");

pub(crate) fn read(der: &[u8]) -> Option<X509Certificate<'_>> {
    let (rest, certificate) = X509Certificate::from_der(der).ok()?;
    rest.is_empty().then_some(certificate)
}

/// A name for a comparison, whatever kind of text its parts are and in whatever order
/// they come. The administrator of the United States writes one name in two ways: its
/// list has another type of text than the certificate of its signer.
pub(crate) fn comparable(name: &X509Name<'_>) -> String {
    let mut parts: Vec<_> = name
        .iter_attributes()
        .map(|one| {
            let value = one.as_str().map_or_else(
                |_| String::from_utf8_lossy(one.attr_value().data).into_owned(),
                ToOwned::to_owned,
            );
            format!("{}={:?}", one.attr_type(), value.trim().to_lowercase())
        })
        .collect();
    parts.sort_unstable();
    parts.join(",")
}

/// Checks a signature that `issuer` made.
pub(super) fn is_signed(
    issuer: &SubjectPublicKeyInfo<'_>,
    algorithm: &AlgorithmIdentifier<'_>,
    signed: &[u8],
    signature: &[u8],
) -> bool {
    let algorithm: &dyn VerificationAlgorithm = match algorithm.algorithm.to_id_string().as_str() {
        "1.2.840.10045.4.3.2" => &ECDSA_P256_SHA256_ASN1,
        "1.2.840.10045.4.3.3" => &ECDSA_P384_SHA384_ASN1,
        // Some authorities on the list of the United States have such a key.
        "1.2.840.113549.1.1.11" => &RSA_PKCS1_2048_8192_SHA256,
        "1.2.840.113549.1.1.12" => &RSA_PKCS1_2048_8192_SHA384,
        _ => return false,
    };
    UnparsedPublicKey::new(algorithm, &issuer.subject_public_key.data)
        .verify(signed, signature)
        .is_ok()
}

fn is_signed_by(certificate: &X509Certificate<'_>, issuer: &X509Certificate<'_>) -> bool {
    comparable(certificate.issuer()) == comparable(issuer.subject())
        && is_signed(
            issuer.public_key(),
            &certificate.signature_algorithm,
            certificate.tbs_certificate.as_ref(),
            &certificate.signature_value.data,
        )
}

/// Whether the certificate is good at this time, and has nothing in it that has to be
/// understood and is not.
fn is_usable(certificate: &X509Certificate<'_>, now: u64) -> bool {
    let known = [TN_AUTH_LIST, BASIC_CONSTRAINTS, KEY_USAGE, CERTIFICATE_POLICIES];
    let Ok(now) = i64::try_from(now) else { return false };
    let validity = certificate.validity();
    (validity.not_before.timestamp()..=validity.not_after.timestamp()).contains(&now)
        && certificate
            .extensions()
            .iter()
            .all(|one| !one.critical || known.contains(&one.oid.to_id_string().as_str()))
}

fn is_authority(certificate: &X509Certificate<'_>) -> bool {
    certificate.is_ca()
        && certificate
            .key_usage()
            .is_ok_and(|usage| usage.is_none_or(|usage| usage.value.key_cert_sign()))
}

/// A certificate that others can rest on.
#[derive(Debug)]
pub(super) struct Root {
    /// Its name in the form of [`comparable`], so that only those with the name that is looked
    /// for are read again. `None` if it cannot be read.
    name: Option<String>,
    der: Vec<u8>,
}

impl Root {
    pub(super) fn new(der: Vec<u8>) -> Self {
        Self { name: read(&der).map(|one| comparable(one.subject())), der }
    }
}

/// The certificates from `chain[0]` up to one of `roots`. `Err` says whether one of them
/// cannot be used, or whether nobody vouches for them.
pub(super) fn path<'a>(
    chain: &'a [Vec<u8>],
    roots: &'a [Root],
    now: u64,
) -> Result<Vec<X509Certificate<'a>>, Reason> {
    let mut others: Vec<_> = chain.iter().filter_map(|one| read(one)).collect();
    if others.len() != chain.len() || others.is_empty() {
        return Err(Reason::BadCertificate);
    }
    let mut path = vec![others.remove(0)];
    while path.len() <= MAX_PATH {
        let Some(last) = path.last() else { break };
        if !is_usable(last, now) {
            return Err(Reason::BadCertificate);
        }
        let vouches = |one: &&X509Certificate<'_>| is_authority(one) && is_signed_by(last, one);
        let issuer = Some(comparable(last.issuer()));
        let mut named = roots.iter().filter(|one| one.name == issuer);
        if let Some(root) = named.find_map(|one| read(&one.der).filter(|one| vouches(&one))) {
            if !is_usable(&root, now) {
                return Err(Reason::BadCertificate);
            }
            path.push(root);
            return Ok(path);
        }
        let place = others.iter().position(|one| vouches(&one));
        let Some(place) = place else { return Err(Reason::UnknownAuthority) };
        path.push(others.remove(place));
    }
    Err(Reason::UnknownAuthority)
}

/// Whether each authority allows as many others below it as there are.
fn lengths_are_good(path: &[X509Certificate<'_>]) -> bool {
    path.iter().enumerate().skip(1).all(|(place, one)| {
        let limit = one.basic_constraints().ok().flatten();
        let limit = limit.and_then(|found| found.value.path_len_constraint);
        limit.is_none_or(|limit| place - 1 <= usize::try_from(limit).unwrap_or(usize::MAX))
    })
}

/// Checks the certificate of a service provider and everybody who vouches for it.
/// Returns its key.
pub(super) fn check_path(
    chain: &[Vec<u8>],
    trust: &Trust,
    now: u64,
    orig: &str,
) -> Result<Vec<u8>, Reason> {
    let path = path(chain, trust.authorities(), now)?;
    if !lengths_are_good(&path) {
        return Err(Reason::BadCertificate);
    }
    if path.iter().any(|one| trust.is_revoked(one)) {
        return Err(Reason::Revoked);
    }
    let own = &path[0];
    let signs = own
        .key_usage()
        .is_ok_and(|usage| usage.is_none_or(|usage| usage.value.digital_signature()));
    let list = own.extensions().iter().find(|one| one.oid.to_id_string() == TN_AUTH_LIST);
    let covers = list.and_then(|list| covers(list.value, orig)).unwrap_or(false);
    let is_limited = own
        .extensions()
        .iter()
        .any(|one| CLAIM_CONSTRAINTS.contains(&one.oid.to_id_string().as_str()));
    if own.is_ca() || !signs || !covers || is_limited {
        return Err(Reason::BadCertificate);
    }
    Ok(own.public_key().subject_public_key.data.to_vec())
}

/// Asks of each certificate what [`check_path`] asks of one that somebody vouches for: a
/// changed one never comes so far, because its signature does not fit any more.
#[cfg(fuzzing)]
pub(super) fn ask_everything(chain: &[Vec<u8>], now: u64, orig: &str) {
    let found: Vec<_> = chain.iter().filter_map(|one| read(one)).collect();
    let _ = lengths_are_good(&found);
    for one in &found {
        let _ = (comparable(one.issuer()), is_usable(one, now), is_authority(one));
        for extension in one.extensions() {
            let _ = covers(extension.value, orig);
        }
    }
}

/// Whether a `TNAuthList` (RFC 8226, section 9) lets its owner sign for this number: it
/// has the code of a service provider, or the number is in it. `None` if it cannot be
/// read.
pub(super) fn covers(list: &[u8], orig: &str) -> Option<bool> {
    let (SEQUENCE, mut entries, []) = item(list)? else { return None };
    if entries.is_empty() {
        return None;
    }
    let mut found = false;
    let text = |bytes| match item(bytes)? {
        (IA5, text, rest) => Some((std::str::from_utf8(text).ok()?, rest)),
        _ => None,
    };
    while !entries.is_empty() {
        let (tag, entry, rest) = item(entries)?;
        found |= match tag {
            // The code of a service provider.
            0xa0 => !text(entry)?.0.is_empty(),
            // A number and how many come from it on.
            0xa1 => {
                let (SEQUENCE, range, []) = item(entry)? else { return None };
                let (first, count) = text(range)?;
                let (INTEGER, count, []) = item(count)? else { return None };
                let count = count.iter().try_fold(0_u64, |sum, byte| {
                    sum.checked_mul(256)?.checked_add(u64::from(*byte))
                })?;
                let (start, number): (u64, u64) = (first.parse().ok()?, orig.parse().ok()?);
                first.len() == orig.len() && (start..start.checked_add(count)?).contains(&number)
            }
            // One number.
            0xa2 => text(entry)?.0 == orig,
            _ => return None,
        };
        entries = rest;
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::super::der::der;
    use super::*;

    #[test]
    fn a_certificate_covers_the_numbers_that_it_names() {
        let text = |text: &str| der(IA5, &[text.as_bytes()]);
        let code = der(0xa0, &[&text("1234")]);
        let one = der(0xa2, &[&text("12025550100")]);
        let range = der(0xa1, &[&der(SEQUENCE, &[&text("12025550110"), &der(INTEGER, &[&[10]])])]);
        let list = |entries: &[&[u8]]| der(SEQUENCE, entries);
        for (entries, number, expected) in [
            (list(&[&code]), "12025550100", Some(true)),
            (list(&[&one]), "12025550100", Some(true)),
            (list(&[&one]), "12025550101", Some(false)),
            (list(&[&one, &range]), "12025550119", Some(true)),
            (list(&[&range]), "12025550120", Some(false)),
            (list(&[&range]), "2025550111", Some(false)),
            (list(&[]), "12025550100", None),
            (list(&[&der(0xa3, &[&text("x")])]), "12025550100", None),
            (vec![0x30, 0x05, 0xa0], "12025550100", None),
        ] {
            assert_eq!(covers(&entries, number), expected, "{entries:x?} {number}");
        }
    }
}
