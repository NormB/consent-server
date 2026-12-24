// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Fetches the certificate of a token. Its address comes from outside, so this is a way
//! into the inner network for whoever sends a token, unless all of this holds: https
//! only, a host that the operator named, its usual ports, only public addresses, and no
//! redirect.

use std::collections::HashMap;
use std::fmt;
use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rustls::pki_types::DnsName;
use ureq::Agent;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::tls::{Certificate, RootCerts, TlsConfig};
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};

use super::{Reason, Stir, trust};
use crate::{Error, files, tls};

const TIMEOUT: Duration = Duration::from_secs(5);
/// The most bytes of a file with certificates, and the most certificates in it.
const MAX_LEN: u64 = 65_536;
const MAX_CERTIFICATES: usize = 8;
/// How long a certificate is kept, in seconds: a day, or shorter if the answer says so.
const KEEP_S: u64 = 24 * 60 * 60;
/// The most addresses whose certificates are kept.
const MAX_KEPT: usize = 4096;

/// The address of a certificate, of a host that is allowed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Address(String);

impl Address {
    pub(super) fn read(text: &str, settings: &Stir) -> Result<Self, Reason> {
        let rest = text.strip_prefix("https://").ok_or(Reason::HostNotAllowed)?;
        let good = |byte: u8| byte.is_ascii_graphic() && !b"@?#\\\"<>^`{|}%".contains(&byte);
        if text.len() > 1024 || !rest.bytes().all(good) {
            return Err(Reason::HostNotAllowed);
        }
        let host = rest.split('/').next().unwrap_or_default();
        let (host, port) = host.split_once(':').map_or((host, None), |(h, p)| (h, Some(p)));
        let port = match port {
            None => Some(443),
            Some(port) => port.parse::<u16>().ok(),
        };
        // An emulation has its certificates at any port of this machine.
        let is_port = port.is_some_and(|port| settings.is_test || port == 443 || port == 8443);
        let host = host.to_ascii_lowercase();
        let is_host = host.parse::<IpAddr>().is_err()
            && DnsName::try_from(host.as_str()).is_ok()
            && settings.hosts.iter().any(|one| one.eq_ignore_ascii_case(&host));
        if is_port && is_host { Ok(Self(text.to_owned())) } else { Err(Reason::HostNotAllowed) }
    }
}

/// Whether anybody on the internet can have this address: none of a private or special
/// network (RFC 6890 and the registries that it names).
fn is_public(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => is_public_v6(v6),
    }
}

const fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    !(address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_documentation()
        || a == 0
        || a >= 240
        // Shared by the customers of a provider, protocols, tests of speed.
        || (a == 100 && b >= 64 && b < 128)
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19)))
}

const fn is_public_v6(address: Ipv6Addr) -> bool {
    let [first, second, ..] = address.segments();
    // Of what is given out at all, 2000::/3: not documentation, and not the ways that
    // lead to an IPv4 address or into a tunnel.
    first & 0xe000 == 0x2000
        && !(first == 0x2001 && second < 0x0200)
        && !(first == 0x2001 && second == 0x0db8)
        && first != 0x2002
        && !(first == 0x3fff && second < 0x1000)
}

/// Finds the addresses of a host, and refuses all of them if one is not of the right
/// kind. The connection goes to an address that was looked at here.
#[derive(Debug)]
struct Checked {
    resolver: DefaultResolver,
    /// An emulation is on this machine, and everything else is public.
    is_test: bool,
}

impl Resolver for Checked {
    fn resolve(
        &self,
        uri: &Uri,
        config: &Config,
        timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let found = self.resolver.resolve(uri, config, timeout)?;
        let good = |ip: IpAddr| if self.is_test { ip.is_loopback() } else { is_public(ip) };
        if !found.is_empty() && found.iter().all(|address| good(address.ip())) {
            return Ok(found);
        }
        Err(ureq::Error::Other("the address is not one of the kind that is allowed".into()))
    }
}

type Chain = Vec<Vec<u8>>;

pub(super) struct Fetcher {
    agent: Agent,
    kept: Mutex<HashMap<String, (Chain, u64)>>,
}

impl fmt::Debug for Fetcher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Fetcher(..)")
    }
}

impl Fetcher {
    pub(super) fn new(settings: &Stir) -> Result<Self, Error> {
        let found: Vec<Vec<u8>> = if settings.is_test {
            let path = settings.directory.join(super::emulate::TLS_AUTHORITY);
            let found = trust::certificates(&files::read(&path)?);
            found
                .ok_or_else(|| super::of_file(&path)("there is no certificate in it".to_owned()))?
        } else {
            rustls_native_certs::load_native_certs().certs.iter().map(|one| one.to_vec()).collect()
        };
        if found.is_empty() {
            return Err(Error::new("this system has no certificate authorities"));
        }
        let roots: Vec<_> = found.iter().map(|one| Certificate::from_der(one).to_owned()).collect();
        let provider = Arc::new(tls::provider(settings.allow_classical));
        let config = Agent::config_builder()
            .http_status_as_error(false)
            .https_only(true)
            // A redirect is an answer like any other, and never followed.
            .max_redirects(0)
            .max_redirects_will_error(false)
            // Otherwise the library reads HTTPS_PROXY and its like.
            .proxy(None)
            .timeout_global(Some(TIMEOUT))
            .user_agent(concat!("consent-server/", env!("CARGO_PKG_VERSION")))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::new_with_certs(&roots))
                    .unversioned_rustls_crypto_provider(provider)
                    .build(),
            )
            .build();
        let resolver = Checked { resolver: DefaultResolver::default(), is_test: settings.is_test };
        let agent = Agent::with_parts(config, DefaultConnector::default(), resolver);
        Ok(Self { agent, kept: Mutex::default() })
    }

    /// The certificates at an address, the one of the signer first.
    pub(super) fn certificates(&self, address: &Address, now: u64) -> Result<Chain, Reason> {
        let kept = || self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((chain, until)) = kept().get(&address.0)
            && now < *until
        {
            return Ok(chain.clone());
        }
        let (chain, keep) = self.fetch(address).map_err(|error| {
            eprintln!("consent-server: signed numbers: {}: {error}", address.0);
            Reason::NoCertificate
        })?;
        let mut kept = kept();
        if kept.len() >= MAX_KEPT {
            kept.clear();
        }
        kept.insert(address.0.clone(), (chain.clone(), now + keep));
        Ok(chain)
    }

    fn fetch(&self, address: &Address) -> Result<(Chain, u64), String> {
        let mut answer = self.agent.get(&address.0).call().map_err(|error| error.to_string())?;
        if answer.status().as_u16() != 200 {
            return Err(format!("status {}", answer.status().as_u16()));
        }
        let cache = answer.headers().get("cache-control").and_then(|value| value.to_str().ok());
        let keep = keep(cache.unwrap_or_default());
        let mut text = String::new();
        let body = answer.body_mut().as_reader();
        body.take(MAX_LEN).read_to_string(&mut text).map_err(|error| error.to_string())?;
        let chain = trust::certificates(&text).filter(|chain| chain.len() <= MAX_CERTIFICATES);
        Ok((chain.ok_or("there is no certificate in PEM")?, keep))
    }
}

/// For how many seconds an answer may be kept.
fn keep(cache: &str) -> u64 {
    let mut keep = KEEP_S;
    for word in cache.split(',').map(str::trim) {
        if word.eq_ignore_ascii_case("no-store") || word.eq_ignore_ascii_case("no-cache") {
            return 0;
        }
        if let Some(age) = word.strip_prefix("max-age=").and_then(|age| age.parse::<u64>().ok()) {
            keep = keep.min(age);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_certificate_comes_from_an_allowed_host_over_https_only() {
        let settings = Stir::new("x".into(), vec!["cert.example".to_owned()]);
        for good in [
            "https://cert.example/sp.pem",
            "https://CERT.example:443/a/b.crt",
            "https://cert.example:8443/",
        ] {
            assert!(Address::read(good, &settings).is_ok(), "{good}");
        }
        for wrong in [
            "http://cert.example/sp.pem",
            "https://other.example/sp.pem",
            "https://cert.example.other.example/sp.pem",
            "https://cert.example:22/sp.pem",
            "https://cert.example:x/sp.pem",
            "https://user@cert.example/sp.pem",
            "https://other.example#@cert.example/",
            "https://cert.example/sp.pem?to=inside",
            "https://cert.example/sp.pem#x",
            "https://cert.example\\@other.example/",
            "https://127.0.0.1/sp.pem",
            "https://[::1]/sp.pem",
            "https:///sp.pem",
            "file:///etc/passwd",
            "",
        ] {
            let read = Address::read(wrong, &settings);
            assert_eq!(read, Err(Reason::HostNotAllowed), "{wrong}");
        }
        // Not even if somebody allowed the address of a machine.
        let settings = Stir::new("x".into(), vec!["127.0.0.1".to_owned()]);
        assert!(Address::read("https://127.0.0.1/sp.pem", &settings).is_err());
    }

    #[test]
    fn a_host_has_public_addresses_only() {
        for inside in [
            Ipv4Addr::new(10, 1, 2, 3),
            Ipv4Addr::new(172, 16, 0, 1),
            Ipv4Addr::new(192, 168, 1, 1),
            Ipv4Addr::new(169, 254, 169, 254),
            Ipv4Addr::new(100, 64, 0, 1),
            Ipv4Addr::new(198, 18, 0, 1),
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::UNSPECIFIED,
            Ipv4Addr::BROADCAST,
        ] {
            assert!(!is_public(inside.into()), "{inside}");
            assert!(!is_public(inside.to_ipv6_mapped().into()), "{inside}");
        }
        for inside in ["::1", "fe80::1", "fd00::1", "64:ff9b::a00:1", "2002:a00:1::", "2001:db8::1"]
        {
            assert!(!is_public(inside.parse().expect("an address")), "{inside}");
        }
        for public in ["2606:4700::1111", "2a00:1450:4001::1"] {
            assert!(is_public(public.parse().expect("an address")), "{public}");
        }
        assert!(is_public(Ipv4Addr::new(8, 8, 8, 8).into()));
    }

    #[test]
    fn an_answer_is_kept_for_a_day_at_most() {
        for (text, expected) in [
            ("", KEEP_S),
            ("max-age=60", 60),
            ("public, max-age=999999", KEEP_S),
            ("max-age=60, no-store", 0),
            ("max-age=x", KEEP_S),
        ] {
            assert_eq!(keep(text), expected, "{text}");
        }
    }
}
