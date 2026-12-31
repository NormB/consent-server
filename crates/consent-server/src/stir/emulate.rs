// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! **An emulation, for tests and laboratories.** An authority of our own, a service
//! provider that it vouches for, and tokens that this provider signs. No telephone
//! company knows them. Their names begin with `TEST ONLY`, and lists with such a name are
//! refused wherever real ones are asked for.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{
    ECDSA_P256_SHA256_ASN1_SIGNING, ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair,
    EcdsaSigningAlgorithm,
};
use consent::Attestation;
use rcgen::{
    BasicConstraints, CertificateParams, CustomExtension, DnType, IsCa, Issuer, KeyPair,
    KeyUsagePurpose, PKCS_ECDSA_P256_SHA256,
};
use rustls::pki_types::PrivateKeyDer;
use rustls::pki_types::pem::PemObject as _;
use serde_json::json;
use time::OffsetDateTime;

use super::der::{BITS, IA5, INTEGER, OBJECT_ID, OCTETS, SEQUENCE, UTC_TIME, der, item};
use super::trust::{
    ADMINISTRATOR, LIST, LIST_SIGNER, REVOKED, REVOKED_SIGNER, TEST_NAME, certificates,
};
use super::{certificate, letter, of_file};
use crate::certificate::{MadeCertificates, make_certificate};
use crate::crypto::{base64url, random};
use crate::{Error, Tls, files};

/// Who vouches for the host with the certificates of an emulation.
pub(super) const TLS_AUTHORITY: &str = "tls/ca.pem";
const TN_AUTH_LIST: [u64; 9] = [1, 3, 6, 1, 5, 5, 7, 1, 26];
const DAY_S: i64 = 24 * 60 * 60;

/// What is wrong with a token of an emulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TestCase {
    /// Nothing.
    Good,
    /// It is an hour old.
    Expired,
    /// Its certificate is from an authority that is not on the list.
    UnknownAuthority,
    /// Its certificate was taken back.
    Revoked,
    /// One bit of the signature was changed.
    BrokenSignature,
}

/// A token to make.
#[derive(Debug, Clone)]
#[expect(clippy::exhaustive_structs, reason = "each part has to be named by the caller")]
pub struct TestToken<'a> {
    /// The calling number, with or without a plus.
    pub from: &'a str,
    /// The called number.
    pub to: &'a str,
    /// What the signer says about the calling number.
    pub attestation: Attestation,
    /// What is wrong with it.
    pub case: TestCase,
}

/// Somebody with a certificate, and what is needed to sign the next one.
struct Party {
    pem: String,
    der: Vec<u8>,
    key: Vec<u8>,
    key_pem: String,
    issuer: Issuer<'static, KeyPair>,
}

enum Role {
    /// An authority with so many others below it.
    Authority(u8),
    /// Signs one of the lists.
    ListSigner,
    /// A telephone company, with this extension beside the usual ones.
    Provider(Option<CustomExtension>),
}

impl Party {
    fn new(name: &str, role: &Role, days: u16, by: Option<&Self>) -> Result<Self, rcgen::Error> {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)?;
        let mut params = CertificateParams::default();
        params.distinguished_name.push(DnType::CommonName, format!("{TEST_NAME} {name}"));
        params.distinguished_name.push(DnType::OrganizationName, "No telephone company");
        let now = OffsetDateTime::now_utc();
        params.not_before = now - time::Duration::hours(1);
        params.not_after = now + time::Duration::days(i64::from(days));
        params.use_authority_key_identifier_extension = by.is_some();
        match role {
            Role::Authority(below) => {
                params.is_ca = IsCa::Ca(BasicConstraints::Constrained(*below));
                params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
            }
            Role::ListSigner => {
                params.key_usages =
                    vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::CrlSign];
            }
            Role::Provider(more) => {
                params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
                // RFC 8226, section 9: the code of a service provider.
                let list = der(SEQUENCE, &[&der(0xa0, &[&der(IA5, &[b"TEST"])])]);
                let list = CustomExtension::from_oid_content(&TN_AUTH_LIST, list);
                params.custom_extensions = std::iter::once(list).chain(more.clone()).collect();
            }
        }
        let certificate = match by {
            Some(by) => params.signed_by(&key, &by.issuer)?,
            None => params.self_signed(&key)?,
        };
        Ok(Self {
            pem: certificate.pem(),
            der: certificate.der().to_vec(),
            key: key.serialize_der(),
            key_pem: key.serialize_pem(),
            issuer: Issuer::new(params, key),
        })
    }
}

fn sign(
    algorithm: &'static EcdsaSigningAlgorithm,
    key: &[u8],
    text: &[u8],
) -> Result<Vec<u8>, Error> {
    let failed = || Error::new("the emulation cannot sign: its key is damaged");
    let key = EcdsaKeyPair::from_pkcs8(algorithm, key).map_err(|_| failed())?;
    Ok(key.sign(&SystemRandom::new(), text).map_err(|_| failed())?.as_ref().to_vec())
}

/// A JWS with ES256.
fn jws(key: &[u8], header: &str, claims: &str) -> Result<String, Error> {
    let signed = format!("{}.{}", base64url(header.as_bytes()), base64url(claims.as_bytes()));
    let signature = sign(&ECDSA_P256_SHA256_FIXED_SIGNING, key, signed.as_bytes())?;
    Ok(format!("{signed}.{}", base64url(&signature)))
}

/// A time as a certificate has it, until 2049.
fn utc(time: OffsetDateTime) -> Vec<u8> {
    let (year, month, day) = (time.year() % 100, u8::from(time.month()), time.day());
    let (hour, minute, second) = time.to_hms();
    let text = format!("{year:02}{month:02}{day:02}{hour:02}{minute:02}{second:02}Z");
    der(UTC_TIME, &[text.as_bytes()])
}

/// A name with another type of text, `PrintableString` and not `UTF8String`. The real
/// lists differ from the certificates of their signers in this way.
fn printed(name: &[u8]) -> Vec<u8> {
    let (mut left, mut found) = (name, Vec::new());
    while let Some((tag, content, rest)) = item(left) {
        found.extend(match tag {
            // A sequence or a set.
            0x30 | 0x31 => der(tag, &[&printed(content)]),
            0x0c => der(0x13, &[content]),
            _ => der(tag, &[content]),
        });
        left = rest;
    }
    found
}

/// The list of certificates that were taken back, with one in it that somebody else than
/// the signer of the list had issued (RFC 5280, section 5.3.3), as the real one has them.
fn revoked_list(signer: &Party, revoked: &Party, days: u16) -> Result<String, Error> {
    let damaged = || Error::new("a certificate of the emulation cannot be read");
    let own = certificate::read(&signer.der).ok_or_else(damaged)?;
    let taken_back = certificate::read(&revoked.der).ok_or_else(damaged)?;
    let now = OffsetDateTime::now_utc();
    let algorithm = der(SEQUENCE, &[&der(OBJECT_ID, &[b"\x2a\x86\x48\xce\x3d\x04\x03\x02"])]);
    let critical = [0x01, 0x01, 0xff];
    let extension = |id: u8, value: &[u8]| {
        let id = der(OBJECT_ID, &[&[0x55, 0x1d, id]]);
        der(SEQUENCE, &[&der(SEQUENCE, &[&id, &critical, &der(OCTETS, &[value])])])
    };
    let issuer = der(SEQUENCE, &[&der(0xa4, &[&printed(taken_back.issuer().as_raw())])]);
    let entry = der(
        SEQUENCE,
        &[&der(INTEGER, &[taken_back.raw_serial()]), &utc(now), &extension(29, &issuer)],
    );
    // "This list has certificates of other issuers."
    let is_indirect = der(SEQUENCE, &[&der(0x84, &[&[0xff]])]);
    let list = der(
        SEQUENCE,
        &[
            &der(INTEGER, &[&[1]]),
            &algorithm,
            &printed(own.subject().as_raw()),
            &utc(now - time::Duration::hours(1)),
            &utc(now + time::Duration::days(i64::from(days))),
            &der(SEQUENCE, &[&entry]),
            &der(0xa0, &[&extension(28, &is_indirect)]),
        ],
    );
    let signature = sign(&ECDSA_P256_SHA256_ASN1_SIGNING, &signer.key, &list)?;
    let whole = der(SEQUENCE, &[&list, &algorithm, &der(BITS, &[&[0], &signature])]);
    Ok(crate::crypto::to_pem("X509 CRL", &whole))
}

/// The files with the certificate and the key of each provider.
fn provider(case: TestCase) -> &'static str {
    match case {
        TestCase::UnknownAuthority => "unknown",
        TestCase::Revoked => "revoked",
        _ => "provider",
    }
}

/// Makes the authority of an emulation, its lists and its service providers, in a new
/// directory. Their certificates will be at `url`, such as `https://localhost:8446`,
/// where [`serve_certificates`] has them. Everything is good for `days` days.
///
/// # Errors
///
/// If the directory is not empty or cannot be written, or if `url` is not on this
/// machine.
pub fn create(directory: &Path, url: &str, days: u16) -> Result<(), Error> {
    let url = url.trim_end_matches('/');
    if !url.starts_with("https://localhost:") || !(1..=397).contains(&days) {
        return Err(Error::new(
            "an emulation has its certificates at https://localhost:PORT, for 1 to 397 days",
        ));
    }
    files::create_directory(directory)?;
    let made = |name: &str, role: &Role, by: Option<&Party>| {
        Party::new(name, role, days, by)
            .map_err(|error| Error::new(format!("the emulation: {error}")))
    };
    let administrator = made("administrator", &Role::Authority(0), None)?;
    let list_signer = made("list", &Role::ListSigner, Some(&administrator))?;
    let revoked_signer = made("revoked list", &Role::ListSigner, Some(&administrator))?;
    let root = made("authority", &Role::Authority(1), None)?;
    let issuing = made("issuing authority", &Role::Authority(0), Some(&root))?;
    let good = made("provider", &Role::Provider(None), Some(&issuing))?;
    let revoked = made("provider, revoked", &Role::Provider(None), Some(&issuing))?;
    let other = made("authority that nobody knows", &Role::Authority(0), None)?;
    let unknown = made("provider of nobody", &Role::Provider(None), Some(&other))?;

    let end = OffsetDateTime::now_utc().unix_timestamp() + i64::from(days) * DAY_S;
    let header = json!({"alg": "ES256", "typ": "JWT", "x5u": format!("{url}/list.pem")});
    let list = json!({"version": "1.0", "sequence": 1, "exp": end, "trustList": [root.pem]});
    let list = jws(&list_signer.key, &header.to_string(), &list.to_string())?;
    let list = json!({"status": "success", "caList": list}).to_string();
    let write = |name: &str, text: &str, mode| files::write_new(&directory.join(name), text, mode);
    write(ADMINISTRATOR, &administrator.pem, 0o644)?;
    write(LIST, &list, 0o644)?;
    write(LIST_SIGNER, &(list_signer.pem.clone() + &administrator.pem), 0o644)?;
    write(REVOKED, &revoked_list(&revoked_signer, &revoked, days)?, 0o644)?;
    write(REVOKED_SIGNER, &(revoked_signer.pem.clone() + &administrator.pem), 0o644)?;
    write("url", url, 0o644)?;
    for (name, party, by) in [
        ("provider", &good, &issuing),
        ("revoked", &revoked, &issuing),
        ("unknown", &unknown, &other),
    ] {
        write(&format!("{name}.pem"), &(party.pem.clone() + &by.pem), 0o644)?;
        write(&format!("{name}-key.pem"), &party.key_pem, 0o600)?;
    }
    let names = ["localhost".to_owned()];
    make_certificate(&directory.join("tls"), &names, days, MadeCertificates::Both)
}

/// The value of an `Identity` header with a token of an emulation.
///
/// # Errors
///
/// If `directory` has no emulation, or if a number is not one.
pub fn identity(directory: &Path, token: &TestToken<'_>) -> Result<String, Error> {
    let number = |text: &str| {
        let digits = text.strip_prefix('+').unwrap_or(text);
        let good = (7..=15).contains(&digits.len()) && digits.bytes().all(|b| b.is_ascii_digit());
        good.then(|| digits.to_owned())
            .ok_or_else(|| Error::new(format!("{text}: this is no telephone number")))
    };
    // Nothing here signs with a certificate that has not the name of an emulation.
    let administrator = certificates(&files::read(&directory.join(ADMINISTRATOR))?);
    let is_test = administrator.iter().flatten().any(|one| {
        certificate::read(one).is_some_and(|one| one.subject().to_string().contains(TEST_NAME))
    });
    if !is_test {
        return Err(Error::new(format!("{}: this is no emulation", directory.display())));
    }
    let who = provider(token.case);
    let url = format!("{}/{who}.pem", files::read(&directory.join("url"))?.trim());
    let path = directory.join(format!("{who}-key.pem"));
    let key = PrivateKeyDer::from_pem_slice(files::read_private(&path)?.as_bytes())
        .map_err(|error| of_file(&path)(files::pem_error(&error)))?;
    let mut iat = OffsetDateTime::now_utc().unix_timestamp();
    if token.case == TestCase::Expired {
        iat -= 3600;
    }
    let id = random::<16>()?;
    let hex: Vec<_> = id.iter().map(|byte| format!("{byte:02x}")).collect();
    let id = [&hex[..4], &hex[4..6], &hex[6..8], &hex[8..10], &hex[10..]].map(<[_]>::concat);
    let header = json!({"alg": "ES256", "ppt": "shaken", "typ": "passport", "x5u": url});
    // The names are in order, as RFC 8225 section 9 asks for.
    let claims = json!({
        "attest": letter(token.attestation),
        "dest": {"tn": [number(token.to)?]},
        "iat": iat,
        "orig": {"tn": number(token.from)?},
        "origid": id.join("-"),
    });
    let mut signed = jws(key.secret_der(), &header.to_string(), &claims.to_string())?;
    if token.case == TestCase::BrokenSignature {
        let last = signed.rfind('.').map_or(0, |dot| dot + 1);
        let other = if signed[last..].starts_with('A') { "B" } else { "A" };
        signed.replace_range(last..=last, other);
    }
    Ok(format!("{signed};info=<{url}>;alg=ES256;ppt=shaken"))
}

/// Has the certificates of an emulation for whoever asks, over HTTPS, until the process
/// ends.
///
/// # Errors
///
/// If `directory` has no emulation, or if `listener` is not on a loopback address.
pub fn serve_certificates(directory: &Path, listener: &TcpListener) -> Result<(), Error> {
    let network = |error: std::io::Error| Error::new(format!("network: {error}"));
    if !listener.local_addr().map_err(network)?.ip().is_loopback() {
        return Err(Error::new("an emulation is on this machine only"));
    }
    let tls = |name: &str| directory.join("tls").join(name);
    let config = Tls::new(vec![(tls("cert.pem"), tls("key.pem"))]).load()?.config;
    let read =
        |name: &str| files::read(&directory.join(name)).map(|text| (format!("/{name}"), text));
    let pages = ["provider.pem", "revoked.pem", "unknown.pem"].map(read);
    let pages = pages.into_iter().collect::<Result<Vec<_>, _>>()?;
    let pages = &pages;
    std::thread::scope(|scope| {
        for stream in listener.incoming() {
            let config = config.clone();
            scope.spawn(move || {
                // Whoever breaks off has seen enough.
                let answer = || -> std::io::Result<()> {
                    let mut stream = stream?;
                    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                    let mut tls =
                        rustls::ServerConnection::new(config).map_err(std::io::Error::other)?;
                    let mut tls = rustls::Stream::new(&mut tls, &mut stream);
                    let mut line = String::new();
                    let mut lines = BufReader::new(&mut tls);
                    lines.read_line(&mut line)?;
                    let mut rest = String::new();
                    while lines.read_line(&mut rest)? > 2 && rest.len() < 8192 {}
                    drop(lines);
                    let path = line.split(' ').nth(1).unwrap_or_default();
                    let found = pages.iter().find(|(name, _)| name == path);
                    let (status, body) = match (found, path) {
                        (Some((_, body)), _) => ("200 OK", body.as_str()),
                        // For the test that nobody follows it.
                        (None, "/moved.pem") => ("302 Found\r\nlocation: /provider.pem", ""),
                        (None, _) => ("404 Not Found", ""),
                    };
                    write!(
                        tls,
                        "HTTP/1.1 {status}\r\ncontent-length: {}\r\ncontent-type: \
                         application/pem-certificate-chain\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    )?;
                    tls.conn.send_close_notify();
                    tls.flush()
                };
                drop(answer());
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::Reason;
    use super::super::trust::Trust;
    use super::*;

    /// An authority that renews its key is on the list twice for a while.
    #[test]
    fn of_authorities_with_one_name_the_one_that_signed_is_found() {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let now = u64::try_from(now).expect("a time");
        let authority =
            |name: &str| Party::new(name, &Role::Authority(1), 2, None).expect("an authority");
        let (root, renewed, other) =
            (authority("authority"), authority("authority"), authority("other"));
        let own = Party::new("provider", &Role::Provider(None), 2, Some(&root)).expect("made");
        let check = |roots: &[&[u8]]| {
            let trust = Trust::for_test(roots.iter().map(|der| der.to_vec()).collect());
            let chain = [own.der.clone()];
            certificate::check_path(&chain, &trust, now, "12025550100").map(|_| ())
        };
        assert_eq!(check(&[b"none", &other.der, &renewed.der, &root.der]), Ok(()));
        let missing = check(&[b"none", &other.der, &renewed.der]);
        assert_eq!(missing, Err(Reason::UnknownAuthority));
    }

    /// A company whose certificate may sign some claims only must not sign as if it could
    /// sign all.
    #[test]
    fn a_certificate_with_limits_that_nobody_reads_is_refused() {
        let now = OffsetDateTime::now_utc().unix_timestamp();
        let now = u64::try_from(now).expect("a time");
        let root = Party::new("authority", &Role::Authority(1), 2, None).expect("made");
        let trust = Trust::for_test(vec![root.der.clone()]);
        let check = |more: Option<CustomExtension>| {
            let own = Party::new("provider", &Role::Provider(more), 2, Some(&root));
            let chain = [own.expect("made").der];
            certificate::check_path(&chain, &trust, now, "12025550100").map(|_| ())
        };
        assert_eq!(check(None), Ok(()));
        for last in [27, 33] {
            let id = [1, 3, 6, 1, 5, 5, 7, 1, last];
            let limit = CustomExtension::from_oid_content(&id, der(SEQUENCE, &[]));
            assert_eq!(check(Some(limit)), Err(Reason::BadCertificate), "{last}");
        }
    }
}
