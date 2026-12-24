// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The token of a call: a `PASSporT` (RFC 8225) of the type SHAKEN (RFC 8588) in an
//! `Identity` header (RFC 8224).

use aws_lc_rs::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use consent::Attestation;
use serde::Deserialize;

use super::Reason;
use crate::crypto::from_base64url;

/// The longest header value that is read, in bytes. One of SHAKEN has under 1,000.
const MAX_LEN: usize = 8192;
const MAX_CALLED: usize = 32;

/// Names that are not here change nothing: RFC 7515 says that a reader ignores them,
/// except for those that `crit` names.
#[derive(Deserialize)]
struct Header {
    alg: String,
    ppt: String,
    typ: String,
    x5u: String,
    crit: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Claims {
    attest: String,
    dest: Called,
    iat: u64,
    orig: Calling,
}

#[derive(Deserialize)]
struct Calling {
    tn: String,
}

#[derive(Deserialize)]
struct Called {
    tn: Vec<String>,
}

/// A token of which nothing has been checked but its form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Passport {
    pub(crate) attestation: Attestation,
    pub(super) orig: String,
    pub(super) dest: Vec<String>,
    pub(super) iat: u64,
    pub(super) x5u: String,
    /// What was signed. It names a token better than the signature: of one with ECDSA
    /// anybody can make a second one that is good too.
    pub(crate) signed: String,
    signature: Vec<u8>,
}

/// A number as it is in a token: digits without a plus.
fn number(text: &str) -> Result<String, Reason> {
    let good = (1..=15).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit());
    good.then(|| text.to_owned()).ok_or(Reason::BadForm)
}

/// A value without the quotation marks that a parameter can have.
fn plain(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('"').and_then(|text| text.strip_suffix('"')).unwrap_or(text)
}

impl Passport {
    /// The one token of SHAKEN among the values of the `Identity` headers. Those of
    /// another type say nothing about the calling number, and are left out.
    pub(super) fn of_call(values: &[String]) -> Result<Self, Reason> {
        if values.is_empty() {
            return Err(Reason::NoToken);
        }
        let mut found = Vec::new();
        for value in values {
            match Self::read(value) {
                Err(Reason::Unsupported) => {}
                read => found.push(read),
            }
        }
        let first = found.pop().ok_or(Reason::Unsupported)?;
        // Which of two would be the right one?
        if found.is_empty() { first } else { Err(Reason::BadForm) }
    }

    fn read(value: &str) -> Result<Self, Reason> {
        if value.len() > MAX_LEN {
            return Err(Reason::BadForm);
        }
        let mut parts = value.split(';');
        let token = parts.next().unwrap_or_default().trim();
        let (mut info, mut alg, mut ppt) = (None, None, None);
        for part in parts {
            let (name, value) = part.split_once('=').ok_or(Reason::BadForm)?;
            let place = match name.trim().to_ascii_lowercase().as_str() {
                "info" => &mut info,
                "alg" => &mut alg,
                "ppt" => &mut ppt,
                _ => continue,
            };
            if place.replace(plain(value)).is_some() {
                return Err(Reason::BadForm);
            }
        }
        let bytes = |text: &str| from_base64url(text).ok_or(Reason::BadForm);
        let (signed, signature) = token.rsplit_once('.').ok_or(Reason::BadForm)?;
        let (header, claims) = signed.split_once('.').ok_or(Reason::BadForm)?;
        let header: Header =
            serde_json::from_slice(&bytes(header)?).map_err(|_| Reason::BadForm)?;
        // RFC 8588, section 4, and RFC 8225, section 4. SHAKEN has no other algorithm.
        let is_shaken = header.alg == "ES256"
            && header.ppt == "shaken"
            && header.typ == "passport"
            && header.crit.is_none()
            && alg.is_none_or(|alg| alg == "ES256");
        if !is_shaken {
            return Err(Reason::Unsupported);
        }
        // The header says the same as the token, RFC 8224 section 4.
        let info = info.and_then(|info| info.strip_prefix('<')?.strip_suffix('>'));
        if info != Some(&header.x5u) || ppt.is_none_or(|ppt| ppt != "shaken") {
            return Err(Reason::BadForm);
        }
        let claims: Claims =
            serde_json::from_slice(&bytes(claims)?).map_err(|_| Reason::BadForm)?;
        let attestation = match claims.attest.as_str() {
            "A" => Attestation::Full,
            "B" => Attestation::Partial,
            "C" => Attestation::Gateway,
            _ => return Err(Reason::BadForm),
        };
        if claims.dest.tn.is_empty() || claims.dest.tn.len() > MAX_CALLED {
            return Err(Reason::BadForm);
        }
        Ok(Self {
            attestation,
            orig: number(&claims.orig.tn)?,
            dest: claims.dest.tn.iter().map(|tn| number(tn)).collect::<Result<_, _>>()?,
            iat: claims.iat,
            x5u: header.x5u,
            signed: signed.to_owned(),
            signature: bytes(signature)?,
        })
    }

    /// Checks the signature with a key of P-256.
    pub(super) fn verify(&self, key: &[u8]) -> Result<(), Reason> {
        UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, key)
            .verify(self.signed.as_bytes(), &self.signature)
            .map_err(|_| Reason::BadSignature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::base64url;

    const X5U: &str = "https://cert.example/sp.pem";

    fn header(alg: &str, ppt: &str, more: &str) -> String {
        format!(r#"{{"alg":"{alg}","ppt":"{ppt}","typ":"passport","x5u":"{X5U}"{more}}}"#)
    }

    fn value(header: &str, claims: &str, parameters: &str) -> String {
        let (header, claims) = (base64url(header.as_bytes()), base64url(claims.as_bytes()));
        format!("{header}.{claims}.{}{parameters}", base64url(&[1; 64]))
    }

    /// The example of RFC 8588, section 5, but for the names of hosts.
    const CLAIMS: &str = r#"{"attest":"A","dest":{"tn":["12025550101"]},"iat":1443208345,"orig":{"tn":"12025550100"},"origid":"123e4567-e89b-12d3-a456-426655440000"}"#;
    const PARAMETERS: &str = ";info=<https://cert.example/sp.pem>;alg=ES256;ppt=\"shaken\"";

    #[test]
    fn a_token_in_its_full_form_is_read() {
        let good = value(&header("ES256", "shaken", ""), CLAIMS, PARAMETERS);
        let token = Passport::of_call(std::slice::from_ref(&good)).expect("a token");
        assert_eq!(token.attestation, Attestation::Full);
        assert_eq!((token.orig.as_str(), token.iat), ("12025550100", 1_443_208_345));
        assert_eq!(token.dest, ["12025550101"]);
        // One of another type beside it says nothing about the number.
        let other = value(&header("ES256", "div", ""), "{}", ";info=<x>;ppt=div");
        assert_eq!(Passport::of_call(&[other.clone(), good.clone()]), Ok(token));
        assert_eq!(Passport::of_call(&[other]), Err(Reason::Unsupported));
        assert_eq!(Passport::of_call(&[good.clone(), good]), Err(Reason::BadForm));
        assert_eq!(Passport::of_call(&[]), Err(Reason::NoToken));
    }

    #[test]
    fn only_shaken_with_es256_is_taken() {
        let read = |value: String| Passport::of_call(&[value]).expect_err("refused");
        for wrong in [
            header("none", "shaken", ""),
            header("HS256", "shaken", ""),
            header("ES384", "shaken", ""),
            header("ES256", "rph", ""),
            header("ES256", "shaken", r#","crit":["x"]"#),
        ] {
            assert_eq!(read(value(&wrong, CLAIMS, PARAMETERS)), Reason::Unsupported, "{wrong}");
        }
        let good = header("ES256", "shaken", "");
        for parameters in [
            "",
            ";ppt=shaken",
            ";info=<https://other.example/sp.pem>;ppt=shaken",
            ";info=https://cert.example/sp.pem;ppt=shaken",
            ";info=<https://cert.example/sp.pem>",
            ";info=<https://cert.example/sp.pem>;ppt=shaken;ppt=shaken",
        ] {
            assert_eq!(read(value(&good, CLAIMS, parameters)), Reason::BadForm, "{parameters}");
        }
        for (from, to) in [
            (r#""A""#, r#""D""#),
            ("12025550100", "+12025550100"),
            ("12025550100", "john"),
            (r#"["12025550101"]"#, "[]"),
            ("1443208345", "-5"),
            (r#""iat""#, r#""ait""#),
        ] {
            let claims = CLAIMS.replace(from, to);
            assert_eq!(read(value(&good, &claims, PARAMETERS)), Reason::BadForm, "{claims}");
        }
        for text in ["", "a.b", "a.b.c;info=<x>;ppt=shaken", ";;;", "....;="] {
            assert_eq!(read(text.to_owned()), Reason::BadForm, "{text}");
        }
        assert_eq!(read("a".repeat(MAX_LEN + 1)), Reason::BadForm);
    }
}
