// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The arguments of a command. Both programs have this file.

use clap::Parser;
use clap::error::{ContextKind, ContextValue, Error, ErrorKind};

/// Reads them, or ends the process as `Parser::parse` does. A message names the option and
/// the rule.
pub(crate) fn read<T: Parser>() -> T {
    // What follows -- is a command of somebody else.
    let mut own = std::env::args_os().take_while(|argument| argument != "--");
    if own.any(|argument| is_no_name(argument.as_encoded_bytes())) {
        T::command()
            .error(ErrorKind::ValueValidation, "an argument is not the name of a file")
            .exit();
    }
    T::try_parse().unwrap_or_else(|error| short(error).exit())
}

/// Whether this is PEM or a token, and not the name of a file with one.
fn is_no_name(argument: &[u8]) -> bool {
    const BEGIN: &[u8] = b"-----BEGIN ";
    const TOKEN: &[u8] = b"cst_";
    let is_of_token = |byte: &u8| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_');
    argument.windows(BEGIN.len()).any(|part| part == BEGIN)
        || argument
            .windows(TOKEN.len() + 43)
            .any(|part| part.strip_prefix(TOKEN).is_some_and(|rest| rest.iter().all(is_of_token)))
}

fn short(mut error: Error) -> Error {
    let (context, is_name): (_, fn(&str) -> bool) = match error.kind() {
        ErrorKind::UnknownArgument => {
            (ContextKind::InvalidArg, |text| text.starts_with("--") || text.len() == 2)
        }
        ErrorKind::InvalidSubcommand => (ContextKind::InvalidSubcommand, |_| false),
        // An empty one says that there is none.
        _ => (ContextKind::InvalidValue, str::is_empty),
    };
    if matches!(error.get(context), Some(ContextValue::String(text)) if !is_name(text)) {
        error.insert(context, ContextValue::String("...".to_owned()));
        error.remove(ContextKind::Suggested);
    }
    error
}
