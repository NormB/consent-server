// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The connection to the server.

use std::fmt;
use std::io::Read as _;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use rustls::RootCertStore;
use rustls::SignatureScheme;
use rustls::crypto::aws_lc_rs::{cipher_suite, default_provider, kx_group};
use rustls::crypto::{CryptoProvider, WebPkiSupportedAlgorithms};
use serde::Serialize;
use serde_json::{Value, json};
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig, parse_pem};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, http};

use crate::answer::is_test;
use crate::may_keep::CALL_DATA;
use crate::{Answer, MayKeep, boot_time};

/// The longest wait for a whole answer.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The longest answer, in bytes.
const MAX_ANSWER: u64 = 16 << 20;

/// Why there is no answer. A program must take it as a no as soon as the yes that it
/// holds has ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The settings cannot be used.
    Settings(String),
    /// The server could not be reached, or did not answer in time.
    NoAnswer(String),
    /// The server refused the request. A stop in it can count all the same.
    #[non_exhaustive]
    Refused {
        /// The status of HTTP.
        status: u16,
        /// The fixed name of the reason.
        code: String,
        /// The reason, for people.
        detail: String,
        /// If something in it counts all the same: what a good answer says of that, such as
        /// `records`, `reached` and `second_copy`.
        filed: Option<Value>,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Settings(text) => f.write_str(text),
            Self::NoAnswer(text) => write!(f, "no answer: {text}"),
            Self::Refused { status, code, detail, .. } => write!(f, "{status} {code}: {detail}"),
        }
    }
}

impl std::error::Error for Error {}

/// What a refusal says beside its reason.
fn filed(mut refusal: Value) -> Option<Value> {
    let all = refusal.as_object_mut()?;
    for name in ["type", "title", "status", "code", "detail", "instance", "test"] {
        all.remove(name);
    }
    (!all.is_empty()).then_some(refusal)
}

/// How to reach the server.
#[derive(Debug, Clone, Default)]
#[expect(clippy::exhaustive_structs, clippy::struct_excessive_bools, reason = "plain settings")]
pub struct Settings {
    /// Certificates in PEM. Only these are trusted, and not those of the system.
    pub ca: Option<String>,
    /// Allow TLS without ML-KEM, and TLS 1.2.
    pub allow_classical_tls: bool,
    /// Take only certificates with ML-DSA, FIPS 204, also from those that vouch for the
    /// server.
    pub require_post_quantum_certificate: bool,
    /// Allow an http URL, for a server on this machine only.
    pub allow_http: bool,
    /// Take a yes of a server that emulates signed numbers, for tests. Without this it is
    /// a no with the reason `test`: it says nothing about anybody.
    pub allow_test: bool,
}

/// What is asked.
#[derive(Debug, Clone, Copy, Serialize)]
#[non_exhaustive]
pub struct Question<'a> {
    /// The use, such as `record`.
    pub purpose: &'a str,
    /// The conversation, by the name that the server gave it.
    pub session: &'a str,
    /// The program that will use the yes.
    pub used_by: &'a str,
    /// For sharing: with whom.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recipient: Option<&'a str>,
    /// `summary` or `full`, which is the default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<&'a str>,
}

impl<'a> Question<'a> {
    /// About all of a conversation, with no recipient.
    #[must_use]
    pub const fn new(purpose: &'a str, session: &'a str, used_by: &'a str) -> Self {
        Self { purpose, session, used_by, recipient: None, detail: None }
    }
}

/// A connection to one server with one token.
pub struct Client {
    agent: Agent,
    url: String,
    token: String,
    allow_test: bool,
}

/// Its name only.
impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

/// Finds addresses, and refuses all of them if one is not of this machine. The
/// connection goes to an address that was looked at here.
#[derive(Debug)]
struct ThisMachine(DefaultResolver);

impl Resolver for ThisMachine {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.0.resolve(uri, config, timeout)?;
        if found.iter().all(|address| address.ip().to_canonical().is_loopback()) {
            return Ok(found);
        }
        Err(ureq::Error::Other("http is only for a server on this machine".into()))
    }
}

impl Client {
    /// The server at `url`, such as `https://localhost:8445`.
    ///
    /// # Errors
    ///
    /// [`Error::Settings`] if the URL or a certificate is wrong.
    pub fn new(url: &str, token: &str, settings: &Settings) -> Result<Self, Error> {
        let config = Agent::config_builder()
            .http_status_as_error(false)
            // A redirect is an answer like any other, and never followed.
            .max_redirects(0)
            .max_redirects_will_error(false)
            // Otherwise the library reads HTTPS_PROXY and its like.
            .proxy(None)
            .user_agent(concat!("consent-client/", env!("CARGO_PKG_VERSION")));
        let wrong = |text: &str| Error::Settings(format!("the address of the server: {text}"));
        let agent = if url.starts_with("https://") {
            let tls = TlsConfig::builder()
                .root_certs(roots(settings.ca.as_deref())?)
                .unversioned_rustls_crypto_provider(Arc::new(provider(settings)))
                .build();
            config.https_only(true).tls_config(tls).build().new_agent()
        } else if url.starts_with("http://") && settings.allow_http {
            if settings.require_post_quantum_certificate {
                return Err(wrong("http has no certificate"));
            }
            let connector = DefaultConnector::default();
            Agent::with_parts(config.build(), connector, ThisMachine(DefaultResolver::default()))
        } else {
            return Err(wrong("it begins with https://"));
        };
        if !token.bytes().all(|byte| byte.is_ascii_graphic()) || token.is_empty() {
            return Err(Error::Settings("the token has 1 or more visible characters".to_owned()));
        }
        Ok(Self {
            agent,
            url: url.trim_end_matches('/').to_owned(),
            token: token.to_owned(),
            allow_test: settings.allow_test,
        })
    }

    /// Sends any request of the interface. `path` begins with a slash.
    ///
    /// # Errors
    ///
    /// [`Error::Refused`] with the reason of the server, or [`Error::NoAnswer`].
    pub fn request(&self, method: &str, path: &str, body: &Value) -> Result<Value, Error> {
        self.send(method, path, body, TIMEOUT)
    }

    /// The same, with an answer `within` this time.
    fn send(
        &self,
        method: &str,
        path: &str,
        body: &Value,
        within: Duration,
    ) -> Result<Value, Error> {
        let no_answer = |error: String| Error::NoAnswer(error);
        let has_body = !matches!(method, "GET" | "DELETE");
        let request = http::Request::builder()
            .method(method)
            .uri(format!("{}{path}", self.url))
            .header("authorization", format!("Bearer {}", self.token));
        let wrong = |error: http::Error| Error::Settings(error.to_string());
        let mut response = if has_body {
            let request = request.header("content-type", "application/json");
            let request = request.body(body.to_string()).map_err(wrong)?;
            let request = self.agent.configure_request(request);
            self.agent.run(request.timeout_global(Some(within)).build())
        } else {
            let request = self.agent.configure_request(request.body(()).map_err(wrong)?);
            self.agent.run(request.timeout_global(Some(within)).build())
        }
        .map_err(|error| no_answer(error.to_string()))?;
        let mut text = String::new();
        let body = response.body_mut().as_reader();
        body.take(MAX_ANSWER)
            .read_to_string(&mut text)
            .map_err(|error| no_answer(error.to_string()))?;
        let status = response.status().as_u16();
        let value: Value = serde_json::from_str(&text)
            .map_err(|_| no_answer(format!("status {status}, and no JSON")))?;
        if status == 200 {
            return Ok(value);
        }
        let text = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
        let (code, detail) = (text("code"), text("detail"));
        let filed = filed(value);
        Err(Error::Refused { status, code, detail, filed })
    }

    /// May I? With the answer comes the time at which the question was sent, for
    /// [`HeldYes::new`](crate::HeldYes::new).
    ///
    /// # Errors
    ///
    /// As [`request`](Self::request). None of them is a yes.
    pub fn ask(&self, question: &Question<'_>) -> Result<(Answer, Duration), Error> {
        self.answer("/v1/decisions", &json!(question), TIMEOUT)
    }

    /// What may be kept of the data about a call, such as who called and for how long. The
    /// answer comes `within` this time, and in 10 seconds at most.
    ///
    /// # Errors
    ///
    /// As [`request`](Self::request). None of them allows anything or ends a hold: ask again, and
    /// keep nothing new and remove nothing on hold until there is an answer.
    pub fn may_keep(
        &self,
        session: &str,
        used_by: &str,
        within: Duration,
    ) -> Result<MayKeep, Error> {
        let question = json!(Question::new(CALL_DATA, session, used_by));
        let (answer, sent) = self.answer("/v1/decisions", &question, within.min(TIMEOUT))?;
        Ok(MayKeep::of(&answer, sent))
    }

    /// The same question again, for a long act.
    ///
    /// # Errors
    ///
    /// As [`request`](Self::request). None of them is a yes.
    pub fn renew(&self, decision: &str) -> Result<(Answer, Duration), Error> {
        self.renew_within(decision, TIMEOUT)
    }

    /// The same, with an answer `within` this time, and in 10 seconds at most. So there is time to
    /// ask once more before the yes that is held ends.
    ///
    /// # Errors
    ///
    /// As [`request`](Self::request). None of them is a yes.
    pub fn renew_within(
        &self,
        decision: &str,
        within: Duration,
    ) -> Result<(Answer, Duration), Error> {
        let path = format!("/v1/decisions/{decision}/renew");
        self.answer(&path, &json!({}), within.min(TIMEOUT))
    }

    /// Whether what a server says counts here. What one with an emulation of signed numbers
    /// says does only with [`Settings::allow_test`].
    #[must_use]
    pub fn takes(&self, answer: &Value) -> bool {
        self.allow_test || !is_test(answer)
    }

    /// Says that the yes is used no more.
    ///
    /// # Errors
    ///
    /// As [`request`](Self::request).
    pub fn end(&self, decision: &str) -> Result<(), Error> {
        self.request("POST", &format!("/v1/decisions/{decision}/end"), &json!({})).map(|_| ())
    }

    fn answer(
        &self,
        path: &str,
        body: &Value,
        within: Duration,
    ) -> Result<(Answer, Duration), Error> {
        let sent = boot_time();
        let answer = Answer::read(self.send("POST", path, body, within)?, self.allow_test);
        let answer = answer.ok_or_else(|| Error::NoAnswer("it is not whole".to_owned()))?;
        Ok((answer, sent))
    }
}

fn roots(ca: Option<&str>) -> Result<RootCerts, Error> {
    let wrong = |text: String| Error::Settings(format!("certificate authorities: {text}"));
    let found: Vec<Certificate<'static>> = if let Some(pem) = ca {
        let mut found = Vec::new();
        for item in parse_pem(pem.as_bytes()) {
            match item {
                Ok(PemItem::Certificate(certificate)) => found.push(certificate),
                Ok(_) => return Err(wrong("the PEM text has other things".to_owned())),
                Err(_) => return Err(wrong("this is no PEM that can be read".to_owned())),
            }
        }
        // The library below would leave out a damaged one without a word.
        let mut store = RootCertStore::empty();
        for certificate in &found {
            let added = store.add(certificate.der().to_vec().into());
            added.map_err(|error| wrong(error.to_string()))?;
        }
        found
    } else {
        let found = rustls_native_certs::load_native_certs().certs;
        found.iter().map(|found| Certificate::from_der(found).to_owned()).collect()
    };
    if found.is_empty() {
        return Err(wrong("there is none".to_owned()));
    }
    Ok(RootCerts::new_with_certs(&found))
}

/// Of the signatures in `usual` only those with ML-DSA. `usual` is the same at each
/// call.
fn only_ml_dsa(usual: WebPkiSupportedAlgorithms) -> WebPkiSupportedAlgorithms {
    const ML_DSA: [SignatureScheme; 3] =
        [SignatureScheme::ML_DSA_44, SignatureScheme::ML_DSA_65, SignatureScheme::ML_DSA_87];
    // rustls wants them for as long as the program runs, so they are made once.
    static SET: OnceLock<WebPkiSupportedAlgorithms> = OnceLock::new();
    *SET.get_or_init(|| {
        let mapping: Vec<_> =
            usual.mapping.iter().copied().filter(|(name, _)| ML_DSA.contains(name)).collect();
        let all = mapping.iter().flat_map(|(_, all)| all.iter().copied()).collect();
        WebPkiSupportedAlgorithms { all: Vec::leak(all), mapping: Vec::leak(mapping) }
    })
}

/// The algorithms for TLS: TLS 1.3 with a key exchange that has ML-KEM
/// ([FIPS 203](https://csrc.nist.gov/pubs/fips/203/final)), and classical ones only if
/// the settings allow them. Without a cipher suite for TLS 1.2 rustls does not offer
/// that version.
fn provider(settings: &Settings) -> CryptoProvider {
    let usual = default_provider();
    let mut provider = CryptoProvider {
        cipher_suites: vec![
            cipher_suite::TLS13_AES_256_GCM_SHA384,
            cipher_suite::TLS13_AES_128_GCM_SHA256,
        ],
        kx_groups: vec![
            kx_group::X25519MLKEM768,
            kx_group::SECP256R1MLKEM768,
            kx_group::SECP384R1MLKEM1024,
        ],
        ..usual
    };
    if settings.require_post_quantum_certificate {
        provider.signature_verification_algorithms =
            only_ml_dsa(provider.signature_verification_algorithms);
    }
    if settings.allow_classical_tls {
        provider.cipher_suites.extend([
            cipher_suite::TLS_ECDHE_ECDSA_WITH_AES_256_GCM_SHA384,
            cipher_suite::TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256,
            cipher_suite::TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384,
            cipher_suite::TLS_ECDHE_RSA_WITH_AES_128_GCM_SHA256,
        ]);
        provider.kx_groups.extend([kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1]);
    }
    provider
}

#[cfg(test)]
mod tests {
    use rustls::NamedGroup;

    use super::*;

    /// Without classical algorithms it offers no TLS 1.2 and no key exchange that has no ML-KEM.
    #[test]
    fn a_client_offers_classical_algorithms_only_if_it_may() {
        for allow_classical_tls in [false, true] {
            let provider = provider(&Settings { allow_classical_tls, ..Settings::default() });
            let has_old = provider.cipher_suites.iter().any(|suite| suite.tls13().is_none());
            assert_eq!(has_old, allow_classical_tls, "TLS 1.2");
            let has_ml_kem = |group: NamedGroup| {
                matches!(
                    group,
                    NamedGroup::X25519MLKEM768
                        | NamedGroup::secp256r1MLKEM768
                        | NamedGroup::secp384r1MLKEM1024
                )
            };
            let has_others = provider.kx_groups.iter().any(|group| !has_ml_kem(group.name()));
            assert_eq!(has_others, allow_classical_tls, "key exchange");
        }
    }
}
