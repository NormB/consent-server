// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Faults in a JSON text.

use serde_json::Error;
use serde_json::error::Category;

/// What is said of a name that nothing here has.
pub(crate) const UNKNOWN: &str = "a member has a name that is not known here";

/// The kind of the fault, with its line and column if they are known.
pub(crate) fn problem(error: &Error) -> String {
    problem_in(error, &[])
}

/// The same for a fault in `source`, with the name of the member. A value is never repeated: it
/// can be a number or a name of somebody.
pub(crate) fn problem_in(error: &Error, source: &[u8]) -> String {
    let text = error.to_string();
    if error.classify() != Category::Data {
        return text;
    }
    let place = format!(" at line {} column {}", error.line(), error.column());
    let (text, place) =
        text.strip_suffix(&place).map_or((text.as_str(), ""), |text| (text, place.as_str()));
    let quoted = |start: &str| text.strip_prefix(start)?.strip_suffix('`');
    let what = if let Some(name) = quoted("missing field `") {
        format!("the member `{name}` is missing")
    } else if let Some(rest) = text.strip_prefix("unknown field `") {
        // The name comes from the request, and what is known after it.
        let (name, known) = rest.rsplit_once("`, expected ").unwrap_or_default();
        let known = if known.is_empty() { String::new() } else { format!(", expected {known}") };
        format!("{}{known}", unknown(name))
    } else if let Some(name) = quoted("duplicate field `") {
        format!("the member `{name}` is there twice")
    } else {
        let member = member_before(source, error).map(|name| format!("{name}: "));
        let expected = text.rsplit_once(", expected ").map(|(_, what)| what);
        // The name of a type says nothing to anybody else.
        let expected = expected.map(|what| {
            let what = if what.starts_with("struct ") { "an object" } else { what };
            format!(", expected {what}")
        });
        format!(
            "{}a value has the wrong type or form{}",
            member.unwrap_or_default(),
            expected.unwrap_or_default()
        )
    };
    what + place
}

/// Says that this name is not known. It is repeated only if it looks like one of ours, so it is no
/// number and no name of a person that came to a wrong place.
pub(crate) fn unknown(name: &str) -> String {
    if is_word(name) { format!("{UNKNOWN}: `{name}`") } else { UNKNOWN.to_owned() }
}

fn is_word(name: &str) -> bool {
    (1..=40).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
}

/// The last name of a member before the fault.
fn member_before<'a>(source: &'a [u8], error: &Error) -> Option<&'a str> {
    let line = source.split_inclusive(|b| *b == b'\n').take(error.line().checked_sub(1)?);
    let end = line.map(<[u8]>::len).sum::<usize>() + error.column();
    let mut before = &source[..end.min(source.len())];
    while let Some(colon) = before.iter().rposition(|b| *b == b':') {
        before = &before[..colon];
        // In a text each quotation mark has a backslash before it, so this one ends a name.
        if let Some(name) = before.trim_ascii_end().strip_suffix(b"\"")
            && name.last() != Some(&b'\\')
        {
            let start = name.iter().rposition(|b| *b == b'"')?;
            return str::from_utf8(&name[start + 1..]).ok().filter(|name| is_word(name));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::problem_in;

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields)]
    #[expect(dead_code, reason = "only what is wrong is read")]
    struct Call {
        session: String,
        days: Option<u8>,
        inner: Option<Inner>,
    }

    #[derive(Debug, Deserialize)]
    #[serde(deny_unknown_fields, rename_all = "kebab-case")]
    enum Inner {
        KeyPress,
        Voice,
    }

    fn said(source: &str) -> String {
        let error = serde_json::from_str::<Call>(source).expect_err("wrong");
        problem_in(&error, source.as_bytes())
    }

    #[test]
    fn a_fault_names_the_member_and_what_is_expected() {
        for (source, expected) in [
            (
                r#"{"ses_on": "a"}"#,
                "a member has a name that is not known here: `ses_on`, expected one of `session`, `days`, `inner` at line 1 column 9",
            ),
            ("{}", "the member `session` is missing at line 1 column 2"),
            (
                r#"{"session": "a", "session": "b"}"#,
                "the member `session` is there twice at line 1 column 26",
            ),
            (
                "{\n\"session\": \"12:30\",\n\"days\": true}",
                "days: a value has the wrong type or form, expected u8 at line 3 column 12",
            ),
            (
                r#"{"session": 7}"#,
                "session: a value has the wrong type or form, expected a string at line 1 column 13",
            ),
        ] {
            assert_eq!(said(source), expected, "{source}");
        }
        let said = said(r#"{"session": "a", "inner": "key"}"#);
        assert!(said.starts_with("inner: "), "{said}");
        assert!(said.contains(", expected `key-press` or `voice`"), "{said}");
    }

    #[test]
    fn nothing_that_somebody_sent_comes_back() {
        for source in [
            r#"{"+12025550123": 1}"#,
            r#"{"John Doe": 1}"#,
            r#"{"+12025550123`, expected `x": 1}"#,
            r#"{"session": "a", "days": "+12025550123"}"#,
            r#"{"session": "a", "days": "+12025550123, expected x"}"#,
            r#"{"session": "a", "inner": "+12025550123"}"#,
        ] {
            let said = said(source);
            assert!(!said.contains("2025550123") && !said.contains("John"), "{source}: {said}");
        }
    }
}
