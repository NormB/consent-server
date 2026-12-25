// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{cipher_suite, default_provider, kx_group};
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{NamedGroup, ServerConfig, SignatureScheme};

use crate::{Error, files};

const ML_DSA: [SignatureScheme; 3] =
    [SignatureScheme::ML_DSA_44, SignatureScheme::ML_DSA_65, SignatureScheme::ML_DSA_87];

/// The certificates of the server with their keys. They are read at the start and at
/// each SIGHUP.
#[derive(Debug, Clone)]
pub struct Tls {
    pairs: Vec<(PathBuf, PathBuf)>,
    allow_classical: bool,
}

impl Tls {
    /// Pairs of PEM files: a certificate with those that vouch for it, and its private
    /// key. A client gets the first that it can check, and those with ML-DSA
    /// ([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)) come first.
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

    /// Reads the files. With the configuration comes what the operator is to hear.
    pub(crate) fn load(&self) -> Result<(Arc<ServerConfig>, Vec<String>), Error> {
        let provider = Arc::new(provider(self.allow_classical));
        let mut keys = Vec::new();
        for (certificate, key) in &self.pairs {
            keys.push(certified(certificate, key, &provider)?);
        }
        if keys.is_empty() {
            return Err(Error::new("there is no certificate for TLS"));
        }
        keys.sort_by_key(|(is_ml_dsa, _)| !is_ml_dsa);
        let groups: Vec<_> =
            provider.kx_groups.iter().map(|group| format!("{:?}", group.name())).collect();
        let versions = if self.allow_classical { "TLS 1.3 and 1.2" } else { "TLS 1.3" };
        let mut notes = vec![format!("{versions} with the key exchanges {}", groups.join(", "))];
        for (is_ml_dsa, _) in &keys {
            let kind = if *is_ml_dsa { "post-quantum (ML-DSA, FIPS 204)" } else { "classical" };
            notes.push(format!("a certificate with a key that is {kind}"));
        }
        let versions: &[_] = if self.allow_classical {
            rustls::ALL_VERSIONS
        } else {
            // The groups with ML-KEM are defined for this version only.
            &[&rustls::version::TLS13]
        };
        let keys = keys.into_iter().map(|(_, key)| Arc::new(key)).collect();
        let mut config = ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(versions)
            .map_err(|error| Error::new(format!("TLS: {error}")))?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Certificates(keys)));
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok((Arc::new(config), notes))
    }
}

/// Reads a certificate and its key. The first part says whether the key is one for
/// ML-DSA.
fn certified(
    certificate: &Path,
    key: &Path,
    provider: &CryptoProvider,
) -> Result<(bool, CertifiedKey), Error> {
    let of_file = |path: &Path, error: String| Error::new(format!("{}: {error}", path.display()));
    let chain = CertificateDer::pem_file_iter(certificate)
        .and_then(Iterator::collect::<Result<Vec<_>, _>>)
        .map_err(|error| of_file(certificate, files::pem_error(&error)))?;
    if chain.is_empty() {
        return Err(of_file(certificate, "there is no certificate in it".to_owned()));
    }
    let pem = files::read_private(key)?;
    let private = PrivateKeyDer::from_pem_slice(pem.as_bytes());
    let private = private.map_err(|error| of_file(key, files::pem_error(&error)))?;
    let private = provider.key_provider.load_private_key(private);
    let private = private.map_err(|error| of_file(key, error.to_string()))?;
    let is_ml_dsa = private.choose_scheme(&ML_DSA).is_some();
    let certified = CertifiedKey::new(chain, private);
    match certified.keys_match() {
        // Of some keys the library does not say the public one.
        Ok(()) | Err(rustls::Error::InconsistentKeys(rustls::InconsistentKeys::Unknown)) => {
            Ok((is_ml_dsa, certified))
        }
        Err(error) => Err(of_file(certificate, format!("with {}: {error}", key.display()))),
    }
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
