// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Level 1: the check of a signed calling number, STIR/SHAKEN. The tokens are those of
//! RFC 8225 and RFC 8588, sent as RFC 8224 says, with certificates of RFC 8226. The
//! order of the checks follows ATIS-1000074, section 5.3.1.
//!
//! These signatures are ES256: the standard fixes that. They are not post-quantum.

pub(crate) mod certificate;
mod der;
mod emulate;
mod fetch;
#[cfg(fuzzing)]
pub(crate) mod fuzz;
mod passport;
mod trust;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use consent::Attestation;

pub use emulate::{
    TestCase, TestToken, create as create_test_authority, identity, serve_certificates,
};
use fetch::Fetcher;
pub(crate) use passport::Passport;
use trust::Trust;
pub use trust::describe as describe_trust;

use crate::Error;

/// A token is good for so long before and after the call arrived, in seconds.
const FRESH_S: u64 = 60;

/// Why a number does not count as signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reason {
    /// The call came without a token.
    NoToken,
    /// It is no token of SHAKEN in its full form, or it is there twice.
    BadForm,
    /// It has another type or another algorithm than SHAKEN with ES256.
    Unsupported,
    /// It is for another calling number.
    OtherNumber,
    /// It is for another called number.
    OtherCalled,
    /// The call was forwarded.
    Diverted,
    /// It is older than a minute, or from the future.
    Stale,
    /// Its certificate is at an address that the operator does not allow.
    HostNotAllowed,
    /// The certificate could not be fetched.
    NoCertificate,
    /// The certificate is wrong, has ended, or is not one for telephone numbers.
    BadCertificate,
    /// Nobody on the trust list vouches for the certificate.
    UnknownAuthority,
    /// The certificate, or one that vouches for it, was taken back.
    Revoked,
    /// The trust list or the list of certificates that were taken back is missing, wrong
    /// or too old.
    NoTrustList,
    /// The signature does not fit.
    BadSignature,
}

impl Reason {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::NoToken => "no-token",
            Self::BadForm => "bad-form",
            Self::Unsupported => "unsupported",
            Self::OtherNumber => "other-number",
            Self::OtherCalled => "other-called-number",
            Self::Diverted => "diverted",
            Self::Stale => "stale",
            Self::HostNotAllowed => "host-not-allowed",
            Self::NoCertificate => "no-certificate",
            Self::BadCertificate => "bad-certificate",
            Self::UnknownAuthority => "unknown-authority",
            Self::Revoked => "revoked",
            Self::NoTrustList => "no-trust-list",
            Self::BadSignature => "bad-signature",
        }
    }
}

/// A call, as the switchboard saw it.
#[derive(Debug)]
pub(crate) struct Call<'a> {
    /// The value of each `Identity` header.
    pub(crate) identity: &'a [String],
    /// The number in P-Asserted-Identity, or in From if there is none. Digits only.
    pub(crate) from: &'a str,
    /// The number in To.
    pub(crate) to: &'a str,
    /// The number in the Request-URI. The caller can write any number in To.
    pub(crate) request: &'a str,
    /// When it arrived, in seconds since 1970.
    pub(crate) arrived: u64,
}

/// Where the lists are and which certificates may be fetched.
#[derive(Debug, Clone)]
pub struct Stir {
    directory: PathBuf,
    hosts: Vec<String>,
    is_test: bool,
    allow_classical: bool,
}

impl Stir {
    /// The lists in `directory`, and the hosts from which certificates are fetched.
    #[must_use]
    pub const fn new(directory: PathBuf, hosts: Vec<String>) -> Self {
        Self { directory, hosts, is_test: false, allow_classical: false }
    }

    /// **An emulation, for tests and laboratories.** The lists of an authority that
    /// [`create_test_authority`] made. Every answer and every record is marked as a test.
    /// Certificates come from this machine only.
    #[must_use]
    pub fn emulated(directory: PathBuf) -> Self {
        let hosts = vec!["localhost".to_owned()];
        Self { directory, hosts, is_test: true, allow_classical: false }
    }

    /// Fetches certificates also from hosts without ML-KEM. A certificate is public.
    #[must_use]
    pub const fn allow_classical_tls(mut self) -> Self {
        self.allow_classical = true;
        self
    }

    /// Whether this is an emulation.
    #[must_use]
    pub const fn is_test(&self) -> bool {
        self.is_test
    }
}

/// Checks tokens.
#[derive(Debug)]
pub(crate) struct Checker {
    settings: Stir,
    fetcher: Fetcher,
    trust: Mutex<Loaded>,
}

/// The lists with the times of their files, to see when somebody has put new ones there.
#[derive(Debug, Default)]
struct Loaded {
    changed: Option<Vec<SystemTime>>,
    trust: Option<Arc<Trust>>,
}

impl Checker {
    /// # Errors
    ///
    /// If the lists cannot be used. A list that is too old is no error at the start: the
    /// operator can bring a new one while the server runs.
    pub(crate) fn new(settings: Stir) -> Result<Self, Error> {
        if settings.hosts.is_empty() {
            return Err(Error::new(
                "the check of signed numbers needs the names of the hosts that have certificates",
            ));
        }
        trust::load(&settings.directory, settings.is_test)?;
        let fetcher = Fetcher::new(&settings)?;
        Ok(Self { settings, fetcher, trust: Mutex::default() })
    }

    pub(crate) const fn is_test(&self) -> bool {
        self.settings.is_test
    }

    /// The lists, read again if their files have changed.
    fn trust(&self, now: u64) -> Result<Arc<Trust>, Reason> {
        let changed = trust::times(&self.settings.directory);
        let mut loaded = self.trust.lock().unwrap_or_else(PoisonError::into_inner);
        if loaded.changed != changed || changed.is_none() {
            let trust = trust::load(&self.settings.directory, self.settings.is_test)
                .inspect_err(|error| eprintln!("consent-server: signed numbers: {error}"));
            *loaded = Loaded { changed, trust: trust.ok().map(Arc::new) };
        }
        loaded.trust.clone().filter(|trust| now < trust.until()).ok_or(Reason::NoTrustList)
    }

    /// Checks the token of a call. `now` is the time of the server, in seconds. The first
    /// thing that is wrong is the reason.
    pub(crate) fn check(&self, call: &Call<'_>, now: u64) -> Result<Passport, Reason> {
        let passport = Passport::of_call(call.identity)?;
        if call.request != call.to {
            return Err(Reason::Diverted);
        }
        if passport.orig != call.from {
            return Err(Reason::OtherNumber);
        }
        if !passport.dest.iter().any(|dest| dest == call.to) {
            return Err(Reason::OtherCalled);
        }
        if passport.iat.abs_diff(call.arrived) > FRESH_S {
            return Err(Reason::Stale);
        }
        // Before anything is fetched: without a list nothing can be good.
        let trust = self.trust(now)?;
        let address = fetch::Address::read(&passport.x5u, &self.settings)?;
        let chain = self.fetcher.certificates(&address, now)?;
        let key = certificate::check_path(&chain, &trust, now, &passport.orig)?;
        passport.verify(&key)?;
        Ok(passport)
    }
}

/// The word for an attestation, as it is in a token.
pub(crate) const fn letter(attestation: Attestation) -> &'static str {
    match attestation {
        Attestation::Full => "A",
        Attestation::Partial => "B",
        _ => "C",
    }
}

/// The directory of an error.
fn of_file(path: &Path) -> impl Fn(String) -> Error + use<> {
    let path = path.display().to_string();
    move |text| Error::new(format!("{path}: {text}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_is_too_old_gives_no_answer() {
        let place = std::env::temp_dir().join(format!("consent-stir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        let elsewhere = create_test_authority(&place, "https://cert.example", 2);
        assert!(elsewhere.is_err(), "an emulation is on this machine only");
        create_test_authority(&place, "https://localhost:1", 2).expect("an authority");
        let checker = Checker::new(Stir::emulated(place.clone())).expect("good lists");
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).expect("a time");
        let now = now.as_secs();
        let day = 24 * 60 * 60;
        assert!(checker.trust(now + day).is_ok());
        assert_eq!(checker.trust(now + 3 * day).err(), Some(Reason::NoTrustList));
        // It is asked for before anything is fetched: nobody has the certificates here.
        let token = TestToken {
            from: "+12025550100",
            to: "+12025550101",
            attestation: Attestation::Full,
            case: TestCase::Good,
        };
        let value = [identity(&place, &token).expect("a token")];
        let call = Call {
            identity: &value,
            from: "12025550100",
            to: "12025550101",
            request: "12025550101",
            arrived: now,
        };
        assert_eq!(checker.check(&call, now + 3 * day).err(), Some(Reason::NoTrustList));
        assert_eq!(checker.check(&call, now).err(), Some(Reason::NoCertificate));
        std::fs::remove_dir_all(&place).expect("removed");
    }

    #[test]
    fn a_redirect_is_not_followed() {
        let place = std::env::temp_dir().join(format!("consent-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let url = format!("https://localhost:{port}");
        create_test_authority(&place, &url, 2).expect("an authority");
        let checker = Checker::new(Stir::emulated(place.clone())).expect("good lists");
        let directory = place.clone();
        std::thread::spawn(move || serve_certificates(&directory, &listener));
        let fetch = |name: &str| {
            let address = fetch::Address::read(&format!("{url}/{name}"), &checker.settings);
            checker.fetcher.certificates(&address.expect("an address"), 0)
        };
        assert_eq!(fetch("provider.pem").expect("two certificates").len(), 2);
        assert_eq!(fetch("moved.pem"), Err(Reason::NoCertificate));
        assert_eq!(fetch("other.pem"), Err(Reason::NoCertificate));
        std::fs::remove_dir_all(&place).expect("removed");
    }
}
