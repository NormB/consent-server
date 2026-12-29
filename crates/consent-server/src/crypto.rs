// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Random numbers, hashes, sealed fields and signatures. All of it comes from
//! AWS-LC.

use std::collections::HashSet;
use std::fmt;
use std::sync::{Mutex, PoisonError};

use aws_lc_rs::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use aws_lc_rs::encoding::AsDer as _;
use aws_lc_rs::signature::{
    KeyPair as _, ML_DSA_65, ML_DSA_65_SIGNING, ML_DSA_87, ML_DSA_87_SIGNING, PqdsaKeyPair,
    UnparsedPublicKey,
};
use aws_lc_rs::{constant_time, digest, hmac, rand};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};

use crate::Error;

/// The length of a hash and of a code of authentication: SHA-384.
pub(crate) const HASH_LEN: usize = 48;
pub(crate) type Hash = [u8; HASH_LEN];
pub(crate) type SealKey = [u8; 32];

pub(crate) fn random<const N: usize>() -> Result<[u8; N], Error> {
    let bytes = rand::generate(&rand::SystemRandom::new());
    Ok(bytes.map_err(|_| Error::new("there are no random numbers"))?.expose())
}

/// A number below `end`, each as likely as any other.
pub(crate) fn random_below(end: u64) -> Result<u64, Error> {
    // The numbers from here on would make small results more likely.
    let limit = u64::MAX - u64::MAX % end;
    loop {
        let number = u64::from_le_bytes(random()?);
        if number < limit {
            return Ok(number % end);
        }
    }
}

/// A name that nobody can guess: 128 random bits after `prefix`.
pub(crate) fn random_name(prefix: &str) -> Result<String, Error> {
    Ok(format!("{prefix}{}", base64url(&random::<16>()?)))
}

pub(crate) fn base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn from_base64url(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

pub(crate) fn hash(parts: &[&[u8]]) -> Hash {
    let mut context = digest::Context::new(&digest::SHA384);
    for part in parts {
        context.update(part);
    }
    let mut hash = [0; HASH_LEN];
    hash.copy_from_slice(context.finish().as_ref());
    hash
}

/// HMAC with SHA-384.
pub(crate) fn mac(key: &[u8], parts: &[&[u8]]) -> Hash {
    let mut context = hmac::Context::with_key(&hmac::Key::new(hmac::HMAC_SHA384, key));
    for part in parts {
        context.update(part);
    }
    let mut tag = [0; HASH_LEN];
    tag.copy_from_slice(context.sign().as_ref());
    tag
}

/// Compares in a time that does not say where the first difference is.
pub(crate) fn is_equal(one: &[u8], other: &[u8]) -> bool {
    constant_time::verify_slices_are_equal(one, other).is_ok()
}

/// Encrypts with AES-256-GCM. `place` says what this is, so that a sealed field
/// cannot be put in the place of another one.
pub(crate) fn seal(key: &SealKey, place: &str, plain: &[u8]) -> Result<Vec<u8>, Error> {
    let failed = |_| Error::new("a field could not be encrypted");
    let nonce: [u8; NONCE_LEN] = random()?;
    let key = LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).map_err(failed)?);
    let mut sealed = plain.to_vec();
    let nonce_ = Nonce::assume_unique_for_key(nonce);
    key.seal_in_place_append_tag(nonce_, Aad::from(place), &mut sealed).map_err(failed)?;
    Ok([&nonce, &sealed[..]].concat())
}

pub(crate) fn unseal(key: &SealKey, place: &str, sealed: &[u8]) -> Result<Vec<u8>, Error> {
    let failed = || Error::new("a sealed field is damaged, or the store key is another one");
    let (nonce, sealed) = sealed.split_first_chunk::<NONCE_LEN>().ok_or_else(failed)?;
    let key = UnboundKey::new(&AES_256_GCM, key).map_err(|_| failed())?;
    let mut plain = sealed.to_vec();
    let nonce = Nonce::assume_unique_for_key(*nonce);
    let len = LessSafeKey::new(key)
        .open_in_place(nonce, Aad::from(place), &mut plain)
        .map_err(|_| failed())?
        .len();
    plain.truncate(len);
    Ok(plain)
}

/// The keys that come from the one secret of the store.
pub(crate) struct StoreKeys {
    /// Seals the fields that belong to no person, and the keys of the persons.
    pub(crate) fields: SealKey,
    /// Finds a number, a code or a reference without storing it.
    search: Hash,
    /// Chains the lines of the stop log.
    pub(crate) stops: Hash,
}

impl StoreKeys {
    pub(crate) fn new(secret: &[u8; 32]) -> Self {
        let derive = |what: &str| mac(secret, &[b"consent-server ", what.as_bytes()]);
        let mut fields = [0; 32];
        fields.copy_from_slice(&derive("fields")[..32]);
        Self { fields, search: derive("search"), stops: derive("stops") }
    }

    /// What is stored in the place of `parts`. `what` is their kind.
    pub(crate) fn search(&self, what: &str, parts: &[&str]) -> Hash {
        let mut text = vec![what.as_bytes()];
        for part in parts {
            // No two lists of parts give the same bytes.
            text.extend([&b"\0"[..], part.as_bytes()]);
        }
        mac(&self.search, &text)
    }
}

impl fmt::Debug for StoreKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("StoreKeys(..)")
    }
}

/// The algorithm that signs the records: ML-DSA, FIPS 204.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SigningAlgorithm {
    /// ML-DSA-65.
    MlDsa65,
    /// ML-DSA-87.
    MlDsa87,
}

impl SigningAlgorithm {
    /// Its name in a signature, as in RFC 9964.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MlDsa65 => "ML-DSA-65",
            Self::MlDsa87 => "ML-DSA-87",
        }
    }
}

/// How many good signatures are remembered at least, once there were so many. Twice as many are
/// at most, which is about 13 MB.
const REMEMBERED: usize = 1 << 16;

/// The hashes of signed texts whose signature was good. Whether it is depends on the text and the
/// key alone, so a text with the same hash needs no second check.
struct Good {
    new: HashSet<Hash>,
    /// Those from before `new` was full. One that is used again goes back to `new`.
    old: HashSet<Hash>,
    limit: usize,
}

impl Good {
    fn new(limit: usize) -> Self {
        Self { new: HashSet::new(), old: HashSet::new(), limit }
    }

    fn has(&mut self, text: &Hash) -> bool {
        if self.new.contains(text) {
            return true;
        }
        let is_old = self.old.contains(text);
        if is_old {
            self.add(*text);
        }
        is_old
    }

    fn add(&mut self, text: Hash) {
        if self.new.len() >= self.limit {
            self.old = std::mem::take(&mut self.new);
        }
        self.new.insert(text);
    }
}

/// The key that signs the records and the checkpoints.
pub(crate) struct Signer {
    key: PqdsaKeyPair,
    public: PublicKey,
    good: Mutex<Good>,
}

impl Signer {
    /// A new key, and its PEM text.
    pub(crate) fn generate(algorithm: SigningAlgorithm) -> Result<(Self, String), Error> {
        let failed = |_| Error::new("the signing key could not be made");
        let key = PqdsaKeyPair::generate(match algorithm {
            SigningAlgorithm::MlDsa65 => &ML_DSA_65_SIGNING,
            SigningAlgorithm::MlDsa87 => &ML_DSA_87_SIGNING,
        })
        .map_err(failed)?;
        let der = key.to_pkcs8v1().map_err(failed)?;
        let pem = to_pem(PRIVATE_KEY, der.as_ref());
        Ok((Self::new(key, algorithm)?, pem))
    }

    pub(crate) fn from_pem(pem: &str) -> Result<Self, Error> {
        let wrong = || Error::new("this is no private key for ML-DSA-65 or ML-DSA-87 in PEM");
        let der = from_pem(PRIVATE_KEY, pem).ok_or_else(wrong)?;
        [
            (&ML_DSA_65_SIGNING, SigningAlgorithm::MlDsa65),
            (&ML_DSA_87_SIGNING, SigningAlgorithm::MlDsa87),
        ]
        .into_iter()
        .find_map(|(kind, algorithm)| Some((PqdsaKeyPair::from_pkcs8(kind, &der).ok()?, algorithm)))
        .ok_or_else(wrong)
        .and_then(|(key, algorithm)| Self::new(key, algorithm))
    }

    fn new(key: PqdsaKeyPair, algorithm: SigningAlgorithm) -> Result<Self, Error> {
        let spki = key.public_key().as_der();
        let spki = spki.map_err(|_| Error::new("the public key cannot be written"))?;
        let raw = key.public_key().as_ref().to_vec();
        let public = PublicKey::new(algorithm, raw, spki.as_ref().to_vec());
        Ok(Self { key, public, good: Mutex::new(Good::new(REMEMBERED)) })
    }

    pub(crate) const fn public(&self) -> &PublicKey {
        &self.public
    }

    /// What [`PublicKey::open`] says. It checks the signature of a text once, and later only
    /// that the text is the same.
    pub(crate) fn open(&self, kind: &str, signed: &str) -> Option<String> {
        let parts = self.public.split(kind, signed)?;
        let text = hash(&[signed.as_bytes()]);
        let good = || self.good.lock().unwrap_or_else(PoisonError::into_inner);
        let is_known = good().has(&text);
        if !is_known {
            self.public.check(&parts)?;
            good().add(text);
        }
        parts.payload()
    }

    /// Signs `payload` as a JWS (RFC 7515) in its compact form, with the names of
    /// RFC 9964. `kind` keeps a signature on one kind of thing from passing for
    /// one on another kind.
    pub(crate) fn sign(&self, kind: &str, payload: &str) -> Result<String, Error> {
        let mut text = self.public.header(kind);
        text.push('.');
        text += &base64url(payload.as_bytes());
        let mut signature = vec![0; self.key.algorithm().signature_len()];
        let len = self
            .key
            .sign(text.as_bytes(), &mut signature)
            .map_err(|_| Error::new("the signature could not be made"))?;
        text.push('.');
        text += &base64url(&signature[..len]);
        Ok(text)
    }
}

impl fmt::Debug for Signer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signer").field("algorithm", &self.public.algorithm).finish_non_exhaustive()
    }
}

/// The public part of the key that signs the records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublicKey {
    algorithm: SigningAlgorithm,
    raw: Vec<u8>,
    spki: Vec<u8>,
    id: String,
}

/// The parts of a JWS in its compact form.
struct Parts<'a> {
    /// What is signed: the header and the payload.
    text: &'a str,
    payload: &'a str,
    signature: &'a str,
}

impl Parts<'_> {
    fn payload(&self) -> Option<String> {
        String::from_utf8(from_base64url(self.payload)?).ok()
    }
}

impl PublicKey {
    fn new(algorithm: SigningAlgorithm, raw: Vec<u8>, spki: Vec<u8>) -> Self {
        // The thumbprint of RFC 7638 with the members of RFC 9964, section 6.
        let (alg, public) = (algorithm.name(), base64url(&raw));
        let text = format!(r#"{{"alg":"{alg}","kty":"AKP","pub":"{public}"}}"#);
        let id = base64url(digest::digest(&digest::SHA256, text.as_bytes()).as_ref());
        Self { algorithm, raw, spki, id }
    }

    pub(crate) const fn algorithm(&self) -> SigningAlgorithm {
        self.algorithm
    }

    pub(crate) fn to_pem(&self) -> String {
        to_pem("PUBLIC KEY", &self.spki)
    }

    /// The name of the key: its thumbprint.
    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    /// Reads what [`to_pem`](Self::to_pem) wrote. Such a key has one form only: a fixed
    /// beginning with the name of the algorithm (RFC 9881), and the key.
    pub(crate) fn from_pem(pem: &str) -> Option<Self> {
        const START: usize = 22;
        const NAME: &[u8] = b"\x30\x0b\x06\x09\x60\x86\x48\x01\x65\x03\x04\x03";
        let spki = from_pem("PUBLIC KEY", pem)?;
        let algorithm = match (spki.len(), spki.get(16)?) {
            (1974, 0x12) => SigningAlgorithm::MlDsa65,
            (2614, 0x13) => SigningAlgorithm::MlDsa87,
            _ => return None,
        };
        (spki[4..16] == *NAME).then(|| Self::new(algorithm, spki[START..].to_vec(), spki))
    }

    /// The key as a JWK (RFC 7517, RFC 9964).
    pub(crate) fn to_jwk(&self) -> Value {
        let alg = self.algorithm.name();
        json!({"kty": "AKP", "alg": alg, "kid": self.id(), "pub": base64url(&self.raw)})
    }

    fn header(&self, kind: &str) -> String {
        let header = json!({"alg": self.algorithm.name(), "kid": self.id(), "typ": kind});
        base64url(header.to_string().as_bytes())
    }

    /// What was signed, if this key signed it as a thing of this `kind`.
    pub(crate) fn open(&self, kind: &str, signed: &str) -> Option<String> {
        let parts = self.split(kind, signed)?;
        self.check(&parts)?;
        parts.payload()
    }

    /// The parts of a text that says of itself that this key signed it as a thing of this `kind`.
    fn split<'a>(&self, kind: &str, signed: &'a str) -> Option<Parts<'a>> {
        let (text, signature) = signed.rsplit_once('.')?;
        let (header, payload) = text.split_once('.')?;
        // Only the one header that this key writes, so no algorithm is taken from it.
        (header == self.header(kind)).then_some(Parts { text, payload, signature })
    }

    /// `None` if the signature is not one of this key.
    fn check(&self, parts: &Parts<'_>) -> Option<()> {
        let algorithm = match self.algorithm {
            SigningAlgorithm::MlDsa65 => &ML_DSA_65,
            SigningAlgorithm::MlDsa87 => &ML_DSA_87,
        };
        UnparsedPublicKey::new(algorithm, &self.raw)
            .verify(parts.text.as_bytes(), &from_base64url(parts.signature)?)
            .ok()
    }
}

// In two parts, so that a search for private keys does not find this file.
const PRIVATE_KEY: &str = concat!("PRIVATE", " KEY");

pub(crate) fn to_pem(label: &str, der: &[u8]) -> String {
    let mut pem = format!("-----BEGIN {label}-----\n");
    for line in STANDARD.encode(der).as_bytes().chunks(64) {
        pem.extend(line.iter().copied().map(char::from));
        pem.push('\n');
    }
    pem + &format!("-----END {label}-----\n")
}

fn from_pem(label: &str, pem: &str) -> Option<Vec<u8>> {
    let body = pem
        .trim()
        .strip_prefix(&format!("-----BEGIN {label}-----"))?
        .strip_suffix(&format!("-----END {label}-----"))?;
    STANDARD.decode(body.split_ascii_whitespace().collect::<String>()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_is_good_for_its_key_its_kind_and_its_text_only() {
        for algorithm in [SigningAlgorithm::MlDsa65, SigningAlgorithm::MlDsa87] {
            let (signer, pem) = Signer::generate(algorithm).expect("a key");
            let again = Signer::from_pem(&pem).expect("the same key");
            assert_eq!(again.public(), signer.public());
            assert_eq!(
                PublicKey::from_pem(&signer.public().to_pem()).as_ref(),
                Some(signer.public())
            );
            let jws = again.sign("record", r#"{"a":1}"#).expect("a signature");
            let public = signer.public();
            assert_eq!(public.open("record", &jws).as_deref(), Some(r#"{"a":1}"#));
            assert_eq!(public.open("checkpoint", &jws), None);
            let (other, _) = Signer::generate(algorithm).expect("a key");
            assert_eq!(other.public().open("record", &jws), None);
            let changed = jws.replace(&base64url(br#"{"a":1}"#), &base64url(br#"{"a":2}"#));
            assert_ne!(changed, jws);
            assert_eq!(public.open("record", &changed), None);
        }
    }

    #[test]
    fn a_text_that_was_good_before_lets_no_other_one_pass() {
        let (signer, _) = Signer::generate(SigningAlgorithm::MlDsa65).expect("a key");
        let jws = signer.sign("record", r#"{"a":1}"#).expect("a signature");
        let other = signer.sign("record", r#"{"a":2}"#).expect("a signature");
        let (text, signature) = jws.rsplit_once('.').expect("a signature");
        let (other_text, _) = other.rsplit_once('.').expect("a signature");
        let mut texts = vec![
            jws.clone(),
            other.clone(),
            format!("{other_text}.{signature}"),
            text.to_owned(),
            format!("{jws}="),
            format!("{jws}.{signature}"),
            String::new(),
        ];
        // One character is another one, in each part.
        for place in (0..jws.len()).step_by(97) {
            let new = if jws.as_bytes()[place] == b'A' { "B" } else { "A" };
            let mut changed = jws.clone();
            changed.replace_range(place..=place, new);
            texts.push(changed);
        }
        // Before the good ones are known, right after that, and once more.
        for _ in 0..3 {
            for text in texts.iter().rev() {
                for kind in ["record", "checkpoint"] {
                    assert_eq!(signer.open(kind, text), signer.public().open(kind, text), "{text}");
                }
            }
        }
        assert_eq!(signer.open("record", &jws).as_deref(), Some(r#"{"a":1}"#));
    }

    #[test]
    fn what_is_used_stays_remembered_and_the_rest_goes() {
        let mut good = Good::new(4);
        good.add([0; HASH_LEN]);
        for number in 1..100 {
            good.add([number; HASH_LEN]);
            assert!(good.has(&[0; HASH_LEN]) && good.has(&[number; HASH_LEN]), "{number}");
            assert!(good.new.len() <= 4 && good.old.len() <= 4, "{number}");
        }
        assert!(!good.has(&[1; HASH_LEN]));
    }

    #[test]
    fn a_sealed_field_opens_with_its_key_in_its_place_only() {
        let key = [7; 32];
        let sealed = seal(&key, "contact", b"+12025550123").expect("sealed");
        assert_eq!(unseal(&key, "contact", &sealed).expect("open"), b"+12025550123");
        assert!(unseal(&key, "call", &sealed).is_err());
        assert!(unseal(&[8; 32], "contact", &sealed).is_err());
        assert_ne!(seal(&key, "contact", b"+12025550123").expect("sealed"), sealed);
    }
}
