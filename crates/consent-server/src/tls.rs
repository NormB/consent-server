// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{cipher_suite, default_provider, kx_group};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::{CertifiedKey, SigningKey};
use rustls::{NamedGroup, ServerConfig, SignatureScheme};
use x509_parser::certificate::X509Certificate;
use x509_parser::x509::X509Version;

use crate::stir::certificate::{comparable, read};
use crate::{Error, files};

const ML_DSA: [SignatureScheme; 3] =
    [SignatureScheme::ML_DSA_44, SignatureScheme::ML_DSA_65, SignatureScheme::ML_DSA_87];

/// For each kind of certificate the time at which it, or one that vouches for it, ends first, in
/// seconds since 1970.
pub(crate) type Ends = Vec<(&'static str, u64)>;

/// From how many days before its end the server warns of a certificate.
const WARN_DAYS: u64 = 30;
const DAY: u64 = 24 * 60 * 60;

/// What the operator has to hear of certificates that end soon or have ended at `now`.
pub(crate) fn notes_of_ends(ends: &Ends, now: u64) -> impl Iterator<Item = String> {
    ends.iter().filter(move |(_, end)| *end <= now.saturating_add(WARN_DAYS * DAY)).map(
        move |(kind, end)| {
            let (word, verb) = if *end <= now { ("EXPIRED", "ended") } else { ("ENDS", "ends") };
            let time = crate::clock::to_text(end.saturating_mul(1000));
            format!(
                "CERTIFICATE {word}: the {kind} certificate for TLS, or one that vouches for it, \
                 {verb} at {time}. Put a new one in its place, and send the signal SIGHUP"
            )
        },
    )
}

/// What the files say.
pub(crate) struct Loaded {
    pub(crate) config: Arc<ServerConfig>,
    /// What the operator is to hear.
    pub(crate) notes: Vec<String>,
    pub(crate) ends: Ends,
}

/// The certificates of the server with their keys. They are read at the start and at
/// each SIGHUP.
#[derive(Debug, Clone)]
pub struct Tls {
    pairs: Vec<(PathBuf, PathBuf)>,
    allow_classical: bool,
}

impl Tls {
    /// Pairs of PEM files: a certificate with those that vouch for it, and its private
    /// key. There can be two certificates, one with a key for ML-DSA
    /// ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)) and a classical one, in
    /// files of their own or one after the other in the same two files. A client that can
    /// check the first gets it, and every other client gets the classical one.
    #[must_use]
    pub const fn new(pairs: Vec<(PathBuf, PathBuf)>) -> Self {
        Self { pairs, allow_classical: false }
    }

    /// Lets clients in that offer no key exchange with ML-KEM, and TLS 1.2.
    /// **Whoever records such a connection today can read it when a quantum computer
    /// can break elliptic curves.**
    #[must_use]
    pub const fn allow_classical(mut self) -> Self {
        self.allow_classical = true;
        self
    }

    /// Reads the files.
    pub(crate) fn load(&self) -> Result<Loaded, Error> {
        let provider = Arc::new(provider(self.allow_classical));
        let mut pairs: Vec<Pair<'_>> = Vec::new();
        for (certificates, keys) in &self.pairs {
            for pair in read_pairs(certificates, keys, &provider)? {
                if let Some(other) = pairs.iter().find(|other| other.is_ml_dsa == pair.is_ml_dsa) {
                    let kind = if pair.is_ml_dsa { "one with ML-DSA" } else { "a classical one" };
                    let (number, first) = (pair.number, other.number);
                    let text = format!(
                        "certificate {number} is {kind}, and so is certificate {first} in {}. A \
                         listener takes one with ML-DSA (FIPS 204) and a classical one",
                        other.file.display()
                    );
                    return Err(of_file(pair.file, &text));
                }
                pairs.push(pair);
            }
        }
        if pairs.is_empty() {
            return Err(Error::new("there is no certificate for TLS"));
        }
        pairs.sort_by_key(|pair| !pair.is_ml_dsa);
        let groups: Vec<_> =
            provider.kx_groups.iter().map(|group| format!("{:?}", group.name())).collect();
        let versions = if self.allow_classical { "TLS 1.3 and 1.2" } else { "TLS 1.3" };
        let mut notes = vec![format!("{versions} with the key exchanges {}", groups.join(", "))];
        for pair in &pairs {
            let kind = if pair.is_ml_dsa { "post-quantum (ML-DSA, FIPS 204)" } else { "classical" };
            notes.push(format!("a certificate with a key that is {kind}"));
        }
        let versions: &[_] = if self.allow_classical {
            rustls::ALL_VERSIONS
        } else {
            // The groups with ML-KEM are defined for this version only.
            &[&rustls::version::TLS13]
        };
        let kind = |pair: &Pair<'_>| if pair.is_ml_dsa { "ml-dsa" } else { "classical" };
        let ends = pairs.iter().map(|pair| (kind(pair), pair.end)).collect();
        let keys = pairs.into_iter().map(|pair| Arc::new(pair.certified)).collect();
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)
            .map_err(|error| Error::new(format!("TLS: {error}")))?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Certificates(keys)));
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Loaded { config: Arc::new(config), notes, ends })
    }
}

/// A certificate with those that vouch for it, and its key.
struct Pair<'a> {
    file: &'a Path,
    /// The place of the certificate among those of the file, from 1.
    number: usize,
    is_ml_dsa: bool,
    /// When the first one of its chain ends, in seconds since 1970.
    end: u64,
    certified: CertifiedKey,
}

fn of_file(path: &Path, text: &str) -> Error {
    Error::new(format!("{}: {text}", path.display()))
}

/// Reads the certificates of one file and their keys of another, in any order. A pair is
/// the certificate of a key and its chain: whatever in the file vouches for it.
fn read_pairs<'a>(
    file: &'a Path,
    key_file: &Path,
    provider: &CryptoProvider,
) -> Result<Vec<Pair<'a>>, Error> {
    let certificates = CertificateDer::pem_file_iter(file)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|error| of_file(file, &files::pem_error(&error)))?;
    if certificates.is_empty() {
        return Err(of_file(file, "there is no certificate in it"));
    }
    let mut parsed = Vec::with_capacity(certificates.len());
    for (at, certificate) in certificates.iter().enumerate() {
        let unreadable = || of_file(file, &format!("certificate {} cannot be read", at + 1));
        parsed.push(read(certificate).ok_or_else(unreadable)?);
    }

    let pem = files::read_private(key_file)?;
    let private = PrivateKeyDer::pem_slice_iter(pem.as_bytes()).collect::<Result<Vec<_>, _>>();
    let private = private.map_err(|error| of_file(key_file, &files::pem_error(&error)))?;
    if private.is_empty() {
        return Err(of_file(key_file, "there is no private key in it"));
    }
    // The key of each certificate that has one.
    let mut keys: Vec<Option<Arc<dyn SigningKey>>> = vec![None; parsed.len()];
    for (at, key) in private.into_iter().enumerate() {
        let wrong = |text: String| of_file(key_file, &format!("private key {}{text}", at + 1));
        let key = provider.key_provider.load_private_key(key);
        let key = key.map_err(|error| wrong(format!(": {error}")))?;
        let public = key.public_key();
        let mut has_certificate = false;
        for (of_certificate, certificate) in keys.iter_mut().zip(&parsed) {
            let its_own = public.as_ref().is_some_and(|key| **key == *certificate.public_key().raw);
            if its_own && of_certificate.is_none() {
                *of_certificate = Some(Arc::clone(&key));
                has_certificate = true;
            }
        }
        if !has_certificate {
            let text = format!(" has no certificate of its own in {}", file.display());
            return Err(wrong(text));
        }
    }

    let mut in_a_chain = vec![false; parsed.len()];
    let mut pairs = Vec::new();
    for (own, key) in keys.into_iter().enumerate() {
        let Some(key) = key else { continue };
        let mut chain = vec![own];
        let mut next = 0;
        while let Some(&below) = chain.get(next) {
            for (at, one) in parsed.iter().enumerate() {
                if !chain.contains(&at) && can_vouch(one, &parsed[below], provider) {
                    chain.push(at);
                }
            }
            next += 1;
        }
        for at in &chain {
            in_a_chain[*at] = true;
        }
        let ends = chain.iter().map(|at| parsed[*at].validity().not_after.timestamp());
        let end = ends.min().and_then(|end| u64::try_from(end).ok()).unwrap_or_default();
        let chain = chain.into_iter().map(|at| certificates[at].clone()).collect();
        pairs.push(Pair {
            file,
            number: own + 1,
            is_ml_dsa: key.choose_scheme(&ML_DSA).is_some(),
            end,
            certified: CertifiedKey::new(chain, key),
        });
    }
    if let Some(at) = in_a_chain.iter().position(|is_in_one| !is_in_one) {
        let text = format!(
            "certificate {} has no private key in {}, and is in the chain of no certificate that \
             has one",
            at + 1,
            key_file.display()
        );
        return Err(of_file(file, &text));
    }
    Ok(pairs)
}

/// Whether `one` is of an authority with the name that `other` has for its issuer. One
/// that is signed with its own key needs no other.
fn can_vouch(
    one: &X509Certificate<'_>,
    other: &X509Certificate<'_>,
    provider: &CryptoProvider,
) -> bool {
    // Before version 3 a certificate could not say whether it is an authority.
    (one.is_ca() || one.version() != X509Version::V3)
        && comparable(one.subject()) == comparable(other.issuer())
        && !is_self_signed(other, provider)
}

fn is_self_signed(one: &X509Certificate<'_>, provider: &CryptoProvider) -> bool {
    let key = &one.public_key().subject_public_key.data;
    let (signed, signature) = (one.tbs_certificate.as_ref(), &one.signature_value.data);
    let algorithms = provider.signature_verification_algorithms.all;
    algorithms.iter().any(|algorithm| algorithm.verify_signature(key, signed, signature).is_ok())
}

#[derive(Debug)]
struct Certificates(Vec<Arc<CertifiedKey>>);

impl ResolvesServerCert for Certificates {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let offered = hello.signature_schemes();
        let fits = |key: &&Arc<CertifiedKey>| key.key.choose_scheme(offered).is_some();
        // If none fits, rustls says so to the client.
        self.0.iter().find(fits).or(self.0.last()).cloned()
    }
}

/// The algorithms for TLS. Every key exchange has ML-KEM
/// ([FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)), unless the operator allows
/// classical ones too.
pub(crate) fn provider(allow_classical: bool) -> CryptoProvider {
    let mut kx_groups =
        vec![kx_group::X25519MLKEM768, kx_group::SECP256R1MLKEM768, kx_group::SECP384R1MLKEM1024];
    let mut cipher_suites =
        vec![cipher_suite::TLS13_AES_256_GCM_SHA384, cipher_suite::TLS13_AES_128_GCM_SHA256];
    if allow_classical {
        kx_groups.extend([kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1]);
        cipher_suites.extend([
            cipher_suite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
            cipher_suite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
            cipher_suite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
            cipher_suite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
        ]);
    }
    CryptoProvider { cipher_suites, kx_groups, ..default_provider() }
}

/// Whether the key exchange needs ML-KEM to be broken too.
pub(crate) const fn has_ml_kem(group: NamedGroup) -> bool {
    matches!(
        group,
        NamedGroup::X25519MLKEM768 | NamedGroup::secp256r1MLKEM768 | NamedGroup::secp384r1MLKEM1024
    )
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use rcgen::{
        BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, PKCS_ECDSA_P256_SHA256,
        PKCS_ECDSA_P384_SHA384, PKCS_ML_DSA_65, PKCS_ML_DSA_87, SignatureAlgorithm,
    };
    use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
    use rustls::crypto::aws_lc_rs::default_provider;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::{
        CipherSuite, ClientConfig, ClientConnection, Connection, DigitallySignedStruct,
        ProtocolVersion, ServerConfig, ServerConnection, SignatureScheme, SupportedCipherSuite,
        SupportedProtocolVersion,
    };

    use x509_parser::x509::X509Version;

    use super::{ML_DSA, Tls, can_vouch, has_ml_kem, provider, read};
    use crate::files;

    /// A certificate, the authority between it and the root, the root, and its key.
    struct Made {
        own: rcgen::Certificate,
        middle: rcgen::Certificate,
        root: rcgen::Certificate,
        key: KeyPair,
    }

    fn named(name: &str) -> CertificateParams {
        let mut params = CertificateParams::new(["localhost".to_owned()]).expect("a name");
        params.distinguished_name.push(DnType::CommonName, name);
        params
    }

    fn made(name: &str, algorithm: &'static SignatureAlgorithm) -> Made {
        let new_key = || KeyPair::generate_for(algorithm).expect("a key");
        let authority = |name: String| {
            let mut params = named(&name);
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            params
        };
        let (params, root_key) = (authority(format!("root of {name}")), new_key());
        let root = params.self_signed(&root_key).expect("a root");
        let issuer = Issuer::new(params, root_key);
        let (params, middle_key) = (authority(format!("authority of {name}")), new_key());
        let middle = params.signed_by(&middle_key, &issuer).expect("an authority");
        let key = new_key();
        let own = named(name).signed_by(&key, &Issuer::new(params, middle_key));
        Made { own: own.expect("a certificate"), middle, root, key }
    }

    impl Made {
        fn chain(&self) -> String {
            self.own.pem() + &self.middle.pem()
        }

        fn ders(&self) -> [CertificateDer<'static>; 2] {
            [self.own.der().clone(), self.middle.der().clone()]
        }
    }

    /// Writes files with these certificates and keys.
    fn written(certificates: &str, keys: &str) -> (PathBuf, PathBuf) {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let number = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let name = format!("consent-server-pairs-{}-{number}", std::process::id());
        let place = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&place);
        files::create_directory(&place).expect("a directory");
        let (certificate, key) = (place.join("cert.pem"), place.join("key.pem"));
        files::write_new(&certificate, certificates, 0o644).expect("written");
        files::write_new(&key, keys, 0o600).expect("written");
        (certificate, key)
    }

    fn new_p256() -> KeyPair {
        KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).expect("a key")
    }

    #[test]
    fn a_certificate_is_named_from_30_days_before_the_first_end_of_its_chain() {
        const DAY: u64 = 86_400;
        let now = 1_798_034_551;
        let said = |days: u64| {
            super::notes_of_ends(&vec![("classical", now + days * DAY)], now).collect::<Vec<_>>()
        };
        assert_eq!(said(31), Vec::<String>::new());
        assert!(said(30)[0].starts_with("CERTIFICATE ENDS: the classical "), "{:?}", said(30));
        assert!(said(30)[0].contains("ends at 2027-01-22T14:02:31Z"), "{:?}", said(30));
        assert!(said(0)[0].starts_with("CERTIFICATE EXPIRED: "), "{:?}", said(0));

        // The one between it and the root ends before it.
        let (root_key, middle_key, key) = (new_p256(), new_p256(), new_p256());
        let until = |name: &str, days: u64| {
            let mut params = named(name);
            let end = i64::try_from(now + days * DAY).expect("a time");
            params.not_after = time::OffsetDateTime::from_unix_timestamp(end).expect("a time");
            params
        };
        let (mut root, mut middle) = (until("root", 900), until("middle", 5));
        root.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        middle.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let middle_pem = middle.signed_by(&middle_key, &Issuer::new(root, root_key));
        let own = until("own", 90).signed_by(&key, &Issuer::new(middle, middle_key));
        let chain = own.expect("a certificate").pem() + &middle_pem.expect("an authority").pem();
        let pair = written(&chain, &key.serialize_pem());
        let loaded = Tls::new(vec![pair.clone()]).load().map(|loaded| loaded.ends);
        std::fs::remove_dir_all(pair.0.parent().expect("a directory")).expect("removed");
        assert_eq!(loaded, Ok(vec![("classical", now + 5 * DAY)]));
    }

    /// Loads pairs of files and removes them. A name of a file in an error is short.
    fn load(pairs: &[(PathBuf, PathBuf)]) -> Result<Arc<ServerConfig>, String> {
        let loaded = Tls::new(pairs.to_owned()).allow_classical().load();
        let mut loaded = loaded.map(|loaded| loaded.config).map_err(|error| error.to_string());
        for (number, (certificate, _)) in pairs.iter().enumerate() {
            let place = certificate.parent().expect("a directory");
            let short = format!("{}/", number + 1);
            loaded = loaded.map_err(|text| text.replace(&format!("{}/", place.display()), &short));
            std::fs::remove_dir_all(place).expect("removed");
        }
        loaded
    }

    /// Offers these signatures and takes any certificate.
    #[derive(Debug)]
    struct Offers(Vec<SignatureScheme>);

    impl ServerCertVerifier for Offers {
        fn verify_server_cert(
            &self,
            _: &CertificateDer<'_>,
            _: &[CertificateDer<'_>],
            _: &ServerName<'_>,
            _: &[u8],
            _: UnixTime,
        ) -> Result<ServerCertVerified, rustls::Error> {
            Ok(ServerCertVerified::assertion())
        }

        fn verify_tls12_signature(
            &self,
            message: &[u8],
            certificate: &CertificateDer<'_>,
            signature: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            let algorithms = default_provider().signature_verification_algorithms;
            rustls::crypto::verify_tls12_signature(message, certificate, signature, &algorithms)
        }

        fn verify_tls13_signature(
            &self,
            message: &[u8],
            certificate: &CertificateDer<'_>,
            signature: &DigitallySignedStruct,
        ) -> Result<HandshakeSignatureValid, rustls::Error> {
            let algorithms = default_provider().signature_verification_algorithms;
            rustls::crypto::verify_tls13_signature(message, certificate, signature, &algorithms)
        }

        fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
            self.0.clone()
        }
    }

    /// Without classical algorithms no TLS 1.2 and no key exchange that has no ML-KEM.
    #[test]
    fn a_server_offers_only_what_is_named() {
        for allow_classical in [false, true] {
            let provider = provider(allow_classical);
            let suites: Vec<_> =
                provider.cipher_suites.iter().map(SupportedCipherSuite::suite).collect();
            let mut named =
                vec![CipherSuite::TLS13_AES_256_GCM_SHA384, CipherSuite::TLS13_AES_128_GCM_SHA256];
            if allow_classical {
                named.extend([
                    CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
                    CipherSuite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
                    CipherSuite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
                    CipherSuite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
                ]);
            }
            assert_eq!(suites, named, "{allow_classical}");
            let has_others = provider.kx_groups.iter().any(|group| !has_ml_kem(group.name()));
            assert_eq!(has_others, allow_classical);
        }
    }

    /// The certificates that a client gets, after a whole handshake. It has the cipher
    /// suites of this version only.
    fn presented(
        server: &Arc<ServerConfig>,
        offers: &[SignatureScheme],
        version: &'static SupportedProtocolVersion,
    ) -> Option<Vec<CertificateDer<'static>>> {
        let mut provider = default_provider();
        let is_tls13 = version.version == ProtocolVersion::TLSv1_3;
        provider.cipher_suites.retain(|suite| suite.tls13().is_some() == is_tls13);
        let config = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[version])
            .expect("a version")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(Offers(offers.to_vec())))
            .with_no_client_auth();
        let name = ServerName::try_from("localhost").expect("a name");
        let client = ClientConnection::new(Arc::new(config), name).expect("a client");
        let mut client = Connection::from(client);
        let mut server =
            Connection::from(ServerConnection::new(Arc::clone(server)).expect("a server"));
        while client.is_handshaking() || server.is_handshaking() {
            pass(&mut client, &mut server).ok()?;
            pass(&mut server, &mut client).ok()?;
        }
        client.peer_certificates().map(<[_]>::to_vec)
    }

    /// Gives one end all that the other has to say.
    fn pass(from: &mut Connection, to: &mut Connection) -> Result<(), rustls::Error> {
        let mut bytes = Vec::new();
        while from.wants_write() {
            from.write_tls(&mut bytes).expect("written");
        }
        let mut bytes = bytes.as_slice();
        while !bytes.is_empty() {
            to.read_tls(&mut bytes).expect("read");
            to.process_new_packets()?;
        }
        Ok(())
    }

    const CLASSICAL: [SignatureScheme; 2] =
        [SignatureScheme::ECDSA_NISTP256_SHA256, SignatureScheme::ECDSA_NISTP384_SHA384];

    #[test]
    fn each_client_gets_the_certificate_that_it_can_check() {
        let (classical, ml_dsa) =
            (made("one", &PKCS_ECDSA_P256_SHA256), made("two", &PKCS_ML_DSA_65));
        let both = |first: &Made, second: &Made| first.chain() + &second.chain();
        let keys =
            |first: &Made, second: &Made| first.key.serialize_pem() + &second.key.serialize_pem();
        for pairs in [
            vec![written(&both(&classical, &ml_dsa), &keys(&classical, &ml_dsa))],
            vec![written(&both(&ml_dsa, &classical), &keys(&ml_dsa, &classical))],
            // The keys in another order than their certificates.
            vec![written(&both(&classical, &ml_dsa), &keys(&ml_dsa, &classical))],
            // Files of their own.
            vec![
                written(&classical.chain(), &classical.key.serialize_pem()),
                written(&ml_dsa.chain(), &ml_dsa.key.serialize_pem()),
            ],
        ] {
            let server = load(&pairs).expect("two good pairs");
            let every = [&CLASSICAL[..], &ML_DSA].concat();
            for offers in [&every[..], &ML_DSA] {
                let got = presented(&server, offers, &rustls::version::TLS13);
                assert_eq!(got.expect("a connection"), ml_dsa.ders());
            }
            // A client without ML-DSA, one with another size of it, and one with TLS 1.2,
            // which has none.
            let other_size = [&CLASSICAL[..], &[SignatureScheme::ML_DSA_87]].concat();
            for (offers, version) in [
                (&CLASSICAL[..], &rustls::version::TLS13),
                (&other_size, &rustls::version::TLS13),
                (&every, &rustls::version::TLS12),
            ] {
                let got = presented(&server, offers, version);
                assert_eq!(got.expect("a connection"), classical.ders());
            }
        }
    }

    #[test]
    fn one_pair_is_served_alone() {
        let classical = made("one", &PKCS_ECDSA_P256_SHA256);
        let ml_dsa = made("two", &PKCS_ML_DSA_65);
        for (one, offers, others) in
            [(&classical, &CLASSICAL[..], &ML_DSA[..]), (&ml_dsa, &ML_DSA, &CLASSICAL)]
        {
            let server = load(&[written(&one.chain(), &one.key.serialize_pem())]);
            let server = server.expect("a good pair");
            let got = presented(&server, offers, &rustls::version::TLS13);
            assert_eq!(got.expect("a connection"), one.ders());
            assert_eq!(presented(&server, others, &rustls::version::TLS13), None);
        }
    }

    #[test]
    fn each_certificate_of_a_chain_is_served_in_its_place() {
        let classical = made("one", &PKCS_ECDSA_P256_SHA256);
        let ml_dsa = made("two", &PKCS_ML_DSA_65);
        let keys = classical.key.serialize_pem() + &ml_dsa.key.serialize_pem();
        let [a, b] = [&classical, &ml_dsa].map(|one| [&one.own, &one.middle, &one.root]);
        for order in [
            // One chain with its root after the other, all mixed, and the authorities first.
            [a[0], a[1], a[2], b[0], b[1], b[2]],
            [a[0], b[0], a[2], b[1], b[2], a[1]],
            [b[2], a[2], b[1], a[1], b[0], a[0]],
        ] {
            let certificates: String = order.iter().map(|one| one.pem()).collect();
            let server = load(&[written(&certificates, &keys)]).expect("two good pairs");
            for (offers, chain) in [(&CLASSICAL[..], a), (&ML_DSA, b)] {
                let got = presented(&server, offers, &rustls::version::TLS13);
                assert_eq!(got.expect("a connection"), chain.map(|one| one.der().clone()));
            }
        }

        // An authority with the name of the certificate that it signed.
        let mut params = named("localhost");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let new_key = || KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).expect("a key");
        let (authority_key, key) = (new_key(), new_key());
        let authority = params.self_signed(&authority_key).expect("an authority");
        let own = named("localhost").signed_by(&key, &Issuer::new(params, authority_key));
        let own = own.expect("a certificate");
        let file = written(&(own.pem() + &authority.pem()), &key.serialize_pem());
        let server = load(&[file]).expect("a good pair");
        let got = presented(&server, &CLASSICAL, &rustls::version::TLS13);
        assert_eq!(got.expect("a connection"), [own.der().clone(), authority.der().clone()]);

        // One that does not say that it is an authority. In version 1 it could not.
        let (params, authority_key) = (named("old"), new_key());
        let authority = params.self_signed(&authority_key).expect("a certificate");
        let own = named("localhost").signed_by(&key, &Issuer::new(params, authority_key));
        let own = own.expect("a certificate");
        let [mut authority, own] =
            [authority.der(), own.der()].map(|one| read(one).expect("a certificate"));
        assert!(!can_vouch(&authority, &own, &default_provider()));
        authority.tbs_certificate.version = X509Version::V1;
        assert!(can_vouch(&authority, &own, &default_provider()));
    }

    #[test]
    fn what_is_not_one_pair_of_each_kind_stops_the_start() {
        let classical = made("one", &PKCS_ECDSA_P256_SHA256);
        let classical_too = made("two", &PKCS_ECDSA_P384_SHA384);
        let ml_dsa = made("three", &PKCS_ML_DSA_65);
        let ml_dsa_too = made("four", &PKCS_ML_DSA_87);
        let chains = |of: &[&Made]| of.iter().map(|one| one.chain()).collect::<String>();
        let keys = |of: &[&Made]| of.iter().map(|one| one.key.serialize_pem()).collect::<String>();
        let two = |of: &[&Made]| written(&chains(of), &keys(of));
        let itself = |algorithm| {
            let mut params = named("localhost");
            params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            let key = KeyPair::generate_for(algorithm).expect("a key");
            (params.self_signed(&key).expect("a certificate").pem(), key.serialize_pem())
        };
        let (alone, alone_too) = (itself(&PKCS_ECDSA_P256_SHA256), itself(&PKCS_ML_DSA_65));
        let one_kind = "A listener takes one with ML-DSA (FIPS 204) and a classical one";
        let no_chain = "and is in the chain of no certificate that has one";

        for (pairs, expected) in [
            (
                vec![two(&[&classical, &classical_too])],
                format!(
                    "1/cert.pem: certificate 3 is a classical one, and so is certificate 1 in \
                     1/cert.pem. {one_kind}"
                ),
            ),
            (
                vec![two(&[&ml_dsa, &classical, &ml_dsa_too])],
                format!(
                    "1/cert.pem: certificate 5 is one with ML-DSA, and so is certificate 1 in \
                     1/cert.pem. {one_kind}"
                ),
            ),
            (
                vec![two(&[&classical, &ml_dsa]), two(&[&classical_too])],
                format!(
                    "2/cert.pem: certificate 1 is a classical one, and so is certificate 1 in \
                     1/cert.pem. {one_kind}"
                ),
            ),
            // The same certificate twice.
            (
                vec![written(&chains(&[&classical, &classical]), &keys(&[&classical]))],
                format!(
                    "1/cert.pem: certificate 3 is a classical one, and so is certificate 1 in \
                     1/cert.pem. {one_kind}"
                ),
            ),
            (
                vec![written(&chains(&[&classical]), &keys(&[&classical, &ml_dsa]))],
                "1/key.pem: private key 2 has no certificate of its own in 1/cert.pem".to_owned(),
            ),
            (
                vec![written(&chains(&[&classical]), &keys(&[&classical, &classical]))],
                "1/key.pem: private key 2 has no certificate of its own in 1/cert.pem".to_owned(),
            ),
            (
                vec![written(&chains(&[&classical]), &keys(&[&ml_dsa]))],
                "1/key.pem: private key 1 has no certificate of its own in 1/cert.pem".to_owned(),
            ),
            (
                vec![written(&chains(&[&classical, &ml_dsa]), &keys(&[&classical]))],
                format!("1/cert.pem: certificate 3 has no private key in 1/key.pem, {no_chain}"),
            ),
            (
                vec![written(&chains(&[&classical, &ml_dsa]), &keys(&[&ml_dsa]))],
                format!("1/cert.pem: certificate 1 has no private key in 1/key.pem, {no_chain}"),
            ),
            // Two that vouch for themselves, with one name.
            (
                vec![written(&(alone.0 + &alone_too.0), &alone.1)],
                format!("1/cert.pem: certificate 2 has no private key in 1/key.pem, {no_chain}"),
            ),
            // The authority of another chain.
            (
                vec![written(&(classical.chain() + &ml_dsa.middle.pem()), &keys(&[&classical]))],
                format!("1/cert.pem: certificate 3 has no private key in 1/key.pem, {no_chain}"),
            ),
            (
                vec![written(&chains(&[&classical]), "")],
                "1/key.pem: there is no private key in it".to_owned(),
            ),
            (
                vec![written("", &keys(&[&classical]))],
                "1/cert.pem: there is no certificate in it".to_owned(),
            ),
        ] {
            assert_eq!(load(&pairs).expect_err("refused"), expected);
        }
    }
}
