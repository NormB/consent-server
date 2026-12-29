// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The list of authorities and the list of certificates that were taken back, in the
//! forms of ATIS-1000084 and ATIS-1000080 as the policy administrator of the United States
//! publishes them. This program ships neither: each operator fetches them.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::time::SystemTime;

use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, CertificateRevocationListDer};
use serde::Deserialize;
use x509_parser::certificate::X509Certificate;
use x509_parser::prelude::FromDer as _;
use x509_parser::revocation_list::CertificateRevocationList;
use x509_parser::x509::X509Name;

use super::certificate::{Root, comparable, is_signed, path, read};
use super::der::{SEQUENCE, item};
use super::of_file;
use crate::crypto::from_base64url;
use crate::{Error, files, json_error};

/// The certificate of the policy administrator, which everything else rests on.
pub(super) const ADMINISTRATOR: &str = "administrator.pem";
/// The signed list of authorities, and the certificates of whoever signed it.
pub(super) const LIST: &str = "ca-list.json";
pub(super) const LIST_SIGNER: &str = "ca-list-signer.pem";
/// The certificates that were taken back, and those of whoever signed that.
pub(super) const REVOKED: &str = "revoked.crl";
pub(super) const REVOKED_SIGNER: &str = "revoked-signer.pem";

const ALL: [&str; 5] = [ADMINISTRATOR, LIST, LIST_SIGNER, REVOKED, REVOKED_SIGNER];

/// The name of the administrator of an emulation begins so. Such lists are refused
/// wherever real ones are asked for, and the other way round.
pub(super) const TEST_NAME: &str = "TEST ONLY consent-server";

const DISTRIBUTION_POINT: &str = concat!("2.5.29", ".28");
const CERTIFICATE_ISSUER: &str = concat!("2.5.29", ".29");

#[derive(Deserialize)]
struct Header {
    alg: String,
}

#[derive(Deserialize)]
struct List {
    sequence: u64,
    exp: u64,
    #[serde(rename = "trustList")]
    authorities: Vec<String>,
}

/// Lists whose signatures were good.
#[derive(Debug)]
pub(crate) struct Trust {
    authorities: Vec<Root>,
    /// Issuer and serial number.
    revoked: BTreeSet<(String, Vec<u8>)>,
    until: u64,
    sequence: u64,
    administrator: Vec<u8>,
}

impl Trust {
    #[cfg(any(test, fuzzing))]
    pub(super) fn for_test(authorities: Vec<Vec<u8>>) -> Self {
        let authorities = authorities.into_iter().map(Root::new).collect();
        let (revoked, administrator) = (BTreeSet::new(), Vec::new());
        Self { authorities, revoked, until: u64::MAX, sequence: 1, administrator }
    }

    pub(super) fn authorities(&self) -> &[Root] {
        &self.authorities
    }

    /// From this time on, in seconds since 1970, one of the lists is too old.
    pub(super) const fn until(&self) -> u64 {
        self.until
    }

    pub(super) fn is_revoked(&self, certificate: &X509Certificate<'_>) -> bool {
        let serial = certificate.raw_serial().to_vec();
        self.revoked.contains(&(comparable(certificate.issuer()), serial))
    }
}

/// When the files were changed. `None` if one is missing.
pub(super) fn times(directory: &Path) -> Option<Vec<SystemTime>> {
    ALL.iter().map(|name| directory.join(name).metadata().ok()?.modified().ok()).collect()
}

pub(super) fn certificates(pem: &str) -> Option<Vec<Vec<u8>>> {
    let found = CertificateDer::pem_slice_iter(pem.as_bytes());
    let found: Vec<_> =
        found.map(|one| one.map(|one| one.to_vec())).collect::<Result<_, _>>().ok()?;
    (!found.is_empty()).then_some(found)
}

/// The key of whoever signed a list, if the administrator vouches for it.
fn signer<'a>(
    chain: &'a [Vec<u8>],
    administrator: &'a [Root],
) -> Result<X509Certificate<'a>, String> {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let path = path(chain, administrator, now.as_secs())
        .map_err(|_| format!("{ADMINISTRATOR} does not vouch for whoever signed it"))?;
    path.into_iter().next().ok_or_else(|| "nobody signed it".to_owned())
}

/// Reads the lists and checks who signed them. That they are too old is no error here.
pub(super) fn load(directory: &Path, is_test: bool) -> Result<Trust, Error> {
    let wrong = |name: &str| of_file(&directory.join(name));
    let text = |name: &str| files::read(&directory.join(name));
    let chain = |name: &str| {
        let found = certificates(&text(name)?);
        found.ok_or_else(|| wrong(name)("there is no certificate in it".to_owned()))
    };
    let administrator = chain(ADMINISTRATOR)?;
    let is_marked = administrator
        .iter()
        .any(|one| read(one).is_some_and(|one| one.subject().to_string().contains(TEST_NAME)));
    if is_marked != is_test {
        return Err(wrong(ADMINISTRATOR)(if is_test {
            "this is no emulation. A test takes only lists that `stir-test create` made".to_owned()
        } else {
            "this is an emulation, and its signatures say nothing about anybody. It is loaded \
             with --stir-test-trust only"
                .to_owned()
        }));
    }

    let roots: Vec<_> = administrator.iter().cloned().map(Root::new).collect();
    let chain_of_list = chain(LIST_SIGNER)?;
    let list_signer = signer(&chain_of_list, &roots).map_err(wrong(LIST))?;
    let list = read_list(&text(LIST)?, &list_signer).map_err(wrong(LIST))?;
    let mut authorities = Vec::new();
    for pem in &list.authorities {
        let one = certificates(pem);
        let one = one.ok_or_else(|| wrong(LIST)("an authority is no PEM".to_owned()))?;
        authorities.extend(one.into_iter().map(Root::new));
    }

    let chain_of_revoked = chain(REVOKED_SIGNER)?;
    let revoked_signer = signer(&chain_of_revoked, &roots).map_err(wrong(REVOKED))?;
    let (revoked, next) = read_revoked(&text(REVOKED)?, &revoked_signer).map_err(wrong(REVOKED))?;
    Ok(Trust {
        authorities,
        revoked,
        until: list.exp.min(next),
        sequence: list.sequence,
        administrator: administrator.into_iter().next().unwrap_or_default(),
    })
}

/// The list as it was fetched: a JWT, or the answer of the administrator with one in it.
fn read_list(text: &str, signer: &X509Certificate<'_>) -> Result<List, String> {
    #[derive(Deserialize)]
    struct Answer {
        #[serde(rename = "caList")]
        list: String,
    }
    let token = serde_json::from_str::<Answer>(text).map_or(text.trim().to_owned(), |a| a.list);
    let parts = || {
        let (text, signature) = token.rsplit_once('.')?;
        let (header, claims) = text.split_once('.')?;
        let header: Header = serde_json::from_slice(&from_base64url(header)?).ok()?;
        Some((header, from_base64url(claims)?, text, from_base64url(signature)?))
    };
    let (header, claims, text, signature) = parts().ok_or("this is no signed list")?;
    if header.alg != "ES256" {
        return Err("it is not signed with ES256".to_owned());
    }
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, &signer.public_key().subject_public_key.data)
        .verify(text.as_bytes(), &signature)
        .map_err(|_| "its signature is not good")?;
    serde_json::from_slice(&claims).map_err(|error| json_error::problem(&error))
}

type Revoked = BTreeSet<(String, Vec<u8>)>;

/// The certificates that were taken back, and when a newer list is due.
fn read_revoked(text: &str, signer: &X509Certificate<'_>) -> Result<(Revoked, u64), String> {
    let der = CertificateRevocationListDer::from_pem_slice(text.as_bytes())
        .map_err(|error| files::pem_error(&error))?;
    let (rest, list) =
        CertificateRevocationList::from_der(&der).map_err(|error| error.to_string())?;
    let is_good = rest.is_empty()
        && comparable(list.issuer()) == comparable(signer.subject())
        && is_signed(
            signer.public_key(),
            &list.signature_algorithm,
            list.tbs_cert_list.as_ref(),
            &list.signature_value.data,
        );
    if !is_good {
        return Err("its signature is not good".to_owned());
    }
    // "This list has certificates of other issuers", and nothing else that has to be
    // understood.
    let known = |one: &x509_parser::extensions::X509Extension<'_>| {
        !one.critical || one.oid.to_id_string() == DISTRIBUTION_POINT
    };
    if !list.extensions().iter().all(known) {
        return Err("it has something that has to be understood, and is not".to_owned());
    }
    let next = list.next_update().and_then(|time| u64::try_from(time.timestamp()).ok());
    let next = next.ok_or("it does not say when the next one comes")?;
    let mut found = Revoked::new();
    // An entry without an issuer has that of the one before it (RFC 5280, 5.3.3).
    let mut issuer = comparable(list.issuer());
    for one in list.iter_revoked_certificates() {
        let named =
            one.extensions().iter().find(|ext| ext.oid.to_id_string() == CERTIFICATE_ISSUER);
        if let Some(named) = named {
            issuer = directory_name(named.value).ok_or("an entry names no issuer")?;
        }
        found.insert((issuer.clone(), one.raw_serial().to_vec()));
    }
    Ok((found, next))
}

/// The name in a list of names that has one.
fn directory_name(names: &[u8]) -> Option<String> {
    let (SEQUENCE, mut names, []) = item(names)? else { return None };
    while !names.is_empty() {
        let (tag, name, rest) = item(names)?;
        if tag == 0xa4 {
            return Some(comparable(&X509Name::from_der(name).ok()?.1));
        }
        names = rest;
    }
    None
}

/// Reads a text as each of the two lists, signed by `signer`, and as a list of names.
#[cfg(fuzzing)]
pub(super) fn read_any(text: &[u8], signer: &X509Certificate<'_>) {
    if let Ok(text) = std::str::from_utf8(text) {
        let _ = read_list(text, signer);
        let _ = read_revoked(text, signer);
    }
    let _ = directory_name(text);
}

/// Says what the lists in a directory are, for an operator who has just fetched them.
///
/// # Errors
///
/// If they cannot be used.
pub fn describe(directory: &Path, is_test: bool) -> Result<String, Error> {
    let trust = load(directory, is_test)?;
    let mut text = String::new();
    let thumbprint = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &trust.administrator);
    let name = read(&trust.administrator).map(|one| one.subject().to_string());
    let hex: Vec<_> = thumbprint.as_ref().iter().map(|byte| format!("{byte:02X}")).collect();
    let _ = writeln!(text, "administrator: {}", name.unwrap_or_default());
    let _ = writeln!(text, "  SHA-256 {}", hex.join(":"));
    let _ = writeln!(
        text,
        "list {}: {} authorities, {} certificates taken back",
        trust.sequence,
        trust.authorities.len(),
        trust.revoked.len()
    );
    let _ = write!(text, "good until {}", crate::clock::to_text(trust.until * 1000));
    Ok(text)
}
