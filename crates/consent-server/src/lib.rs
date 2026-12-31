// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The parts of the program `consent-server`, for its tests and for those of
//! programs that ask it. The [README](https://github.com/NormB/consent-server/blob/main/crates/consent-server/README.md)
//! says how to run it.
//!
//! **This library makes no promise about its names:** what is stable is the command
//! and the interface over HTTPS.

mod basis;
mod certificate;
mod clock;
mod crypto;
mod error;
mod files;
#[cfg(fuzzing)]
#[doc(hidden)]
pub mod fuzzing;
mod http;
mod json_error;
mod members;
mod messages;
mod metrics;
mod model;
mod place;
mod rules_file;
mod service;
mod stir;
mod stop_log;
mod store;
mod tls;
mod tokens;
#[cfg(feature = "witness")]
mod witness;

pub use certificate::{MadeCertificates, make_certificate};
pub use clock::Clock;
pub use crypto::SigningAlgorithm;
pub use error::Error;
pub use http::{Options, serve};
pub use messages::{Message, MessageCommand, Messages};
pub use rules_file::RulesFile;
pub use service::{Places, Service};
pub use stir::{
    Stir, TestCase, TestToken, create_test_authority, describe_trust, identity, serve_certificates,
};
pub use store::{Verified, init, verify};
pub use tls::Tls;
pub use tokens::{Right, create_token};
