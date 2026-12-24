// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Certificates for a first try and for a private network.

use std::fs::DirBuilder;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::Path;

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, PKCS_ECDSA_P256_SHA256, PKCS_ML_DSA_65, SignatureAlgorithm,
};
use time::{Duration, OffsetDateTime};

use crate::{Error, files};

/// The longest time for which a certificate is made, in days.
const MAX_DAYS: u16 = 397;

/// Which certificates [`make_certificate`] makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MadeCertificates {
    /// One with ECDSA and P-256: `cert.pem` and `key.pem`.
    Classical,
    /// One with ML-DSA-65 ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)):
    /// `ml-dsa-cert.pem` and `ml-dsa-key.pem`.
    MlDsa,
    /// Both. A client gets the first that it can check.
    Both,
}

struct Made {
    certificate: String,
    key: String,
    authority: String,
}

fn make(
    names: &[String],
    days: u16,
    algorithm: &'static SignatureAlgorithm,
    what: &str,
) -> Result<Made, rcgen::Error> {
    let now = OffsetDateTime::now_utc();
    let common = |name: String, params: &mut CertificateParams| {
        params.distinguished_name.push(DnType::CommonName, name);
        // For clocks that are behind.
        params.not_before = now - Duration::hours(1);
        params.not_after = now + Duration::days(i64::from(days));
    };
    let authority_key = KeyPair::generate_for(algorithm)?;
    let mut authority = CertificateParams::default();
    common(format!("consent-server ca {what}"), &mut authority);
    authority.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    authority.key_usages = vec![KeyUsagePurpose::KeyCertSign];
    let authority_pem = authority.self_signed(&authority_key)?.pem();
    let issuer = Issuer::new(authority, authority_key);

    let key = KeyPair::generate_for(algorithm)?;
    let mut all = names.to_vec();
    if names.iter().any(|name| name == "localhost") {
        all.extend(["127.0.0.1".to_owned(), "::1".to_owned()]);
    }
    all.sort_unstable();
    all.dedup();
    let mut own = CertificateParams::new(all)?;
    common(format!("consent-server {what}"), &mut own);
    own.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    own.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    own.use_authority_key_identifier_extension = true;
    let certificate = own.signed_by(&key, &issuer)?.pem();
    Ok(Made { certificate, key: key.serialize_pem(), authority: authority_pem })
}

/// Makes certificates for a server that nobody on the internet has to trust. In
/// `directory`, which it makes if it is not there, it writes the certificates for
/// these `names`, their private keys, and `ca.pem`, which clients trust. The keys of
/// the authorities are kept nowhere, so nobody can make another certificate that these
/// clients trust.
///
/// With `localhost` the addresses 127.0.0.1 and `::1` are in the certificates too.
///
/// # Errors
///
/// If a name is wrong or there is none, if `days` is not 1 to 397, if others can write
/// in the directory, or if a file is there already.
pub fn make_certificate(
    directory: &Path,
    names: &[String],
    days: u16,
    which: MadeCertificates,
) -> Result<(), Error> {
    if names.is_empty() || !(1..=MAX_DAYS).contains(&days) {
        return Err(Error::new(format!(
            "a certificate has at least one name, and is good for 1 to {MAX_DAYS} days"
        )));
    }
    let classical = (&PKCS_ECDSA_P256_SHA256, "ES256", "");
    let ml_dsa = (&PKCS_ML_DSA_65, "ML-DSA-65", "ml-dsa-");
    let which = match which {
        MadeCertificates::Classical => vec![classical],
        MadeCertificates::MlDsa => vec![ml_dsa],
        MadeCertificates::Both => vec![classical, ml_dsa],
    };
    if let Ok(found) = directory.metadata() {
        if found.permissions().mode() & 0o022 != 0 {
            let directory = directory.display();
            let text = format!("{directory}: others can write in this directory");
            return Err(Error::new(text));
        }
    } else {
        // Others can enter it: ca.pem is for them.
        DirBuilder::new().mode(0o755).create(directory).map_err(Error::file(directory))?;
    }
    let mut authorities = String::new();
    let mut made = Vec::new();
    for (algorithm, what, prefix) in which {
        let one = make(names, days, algorithm, what)
            .map_err(|error| Error::new(format!("the certificate: {error}")))?;
        authorities += &one.authority;
        made.push((format!("{prefix}cert.pem"), one.certificate, 0o644));
        made.push((format!("{prefix}key.pem"), one.key, 0o600));
    }
    made.push(("ca.pem".to_owned(), authorities, 0o644));
    for (name, ..) in &made {
        let path = directory.join(name);
        if path.symlink_metadata().is_ok() {
            return Err(Error::new(format!("{}: the file is there already", path.display())));
        }
    }
    for (name, text, mode) in made {
        files::write_new(&directory.join(name), &text, mode)?;
    }
    files::sync_directory(directory)
}
