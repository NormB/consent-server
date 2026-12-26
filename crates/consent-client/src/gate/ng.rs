// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The control protocol "ng" of rtpengine: one datagram with a cookie and a bencoded
//! dictionary, and one back.

use std::fmt;
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Duration;

/// How long to wait for an answer, and how often to ask.
const WAIT: Duration = Duration::from_millis(400);
const TRIES: u32 = 3;

/// Why rtpengine did not do what it was told.
#[derive(Debug)]
pub(super) enum NgError {
    /// It has no such call, so it records none.
    UnknownCall,
    /// It refused.
    Refused(String),
    /// It did not answer, so nobody knows what it does.
    NoAnswer(String),
}

impl fmt::Display for NgError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownCall => f.write_str("rtpengine does not know the call"),
            Self::Refused(text) => write!(f, "rtpengine refused: {text}"),
            Self::NoAnswer(text) => write!(f, "rtpengine did not answer: {text}"),
        }
    }
}

/// An rtpengine at this address.
#[derive(Debug)]
pub(super) struct Rtpengine {
    address: SocketAddr,
}

impl Rtpengine {
    pub(super) const fn new(address: SocketAddr) -> Self {
        Self { address }
    }

    pub(super) fn start(&self, call_id: &str) -> Result<(), NgError> {
        self.command("start recording", call_id)
    }

    pub(super) fn stop(&self, call_id: &str) -> Result<(), NgError> {
        self.command("stop recording", call_id)
    }

    /// Whether it has this call.
    pub(super) fn has(&self, call_id: &str) -> Result<bool, NgError> {
        match self.command("query", call_id) {
            Ok(()) => Ok(true),
            Err(NgError::UnknownCall) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Whether it answers at all.
    pub(super) fn ping(&self) -> Result<(), NgError> {
        self.send("d7:command4:pinge").map(|_| ())
    }

    fn command(&self, command: &str, call_id: &str) -> Result<(), NgError> {
        // The names of a dictionary are in order.
        let text =
            format!("d7:call-id{}:{call_id}7:command{}:{command}e", call_id.len(), command.len());
        outcome(&self.send(&text)?)
    }

    fn send(&self, text: &str) -> Result<Vec<u8>, NgError> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let failed = |error: std::io::Error| NgError::NoAnswer(error.to_string());
        let any: SocketAddr =
            if self.address.is_ipv4() { ([0, 0, 0, 0], 0).into() } else { ([0; 16], 0).into() };
        let socket = UdpSocket::bind(any).map_err(failed)?;
        // From now on only what comes from there arrives.
        socket.connect(self.address).map_err(failed)?;
        socket.set_read_timeout(Some(WAIT)).map_err(failed)?;
        // The same cookie at each try: rtpengine does a command once for each.
        let cookie = format!("{}_{}_{}", std::process::id(), COUNT.fetch_add(1, Relaxed), stamp());
        let message = format!("{cookie} {text}");
        let mut last = "time is up".to_owned();
        let mut buffer = vec![0; 65_536];
        for _ in 0..TRIES {
            if let Err(error) = socket.send(message.as_bytes()) {
                last = error.to_string();
            }
            match socket.recv(&mut buffer) {
                Ok(len) => {
                    let answer = buffer[..len].strip_prefix(cookie.as_bytes());
                    if let Some([b' ', answer @ ..]) = answer {
                        return Ok(answer.to_vec());
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                    last = error.to_string();
                    std::thread::sleep(WAIT);
                }
                Err(_) => {}
            }
        }
        Err(NgError::NoAnswer(last))
    }
}

/// So that no two runs of the gate have the same cookies.
fn stamp() -> u128 {
    consent_client::boot_time().as_nanos()
}

/// What an answer says about a command.
pub(super) fn outcome(answer: &[u8]) -> Result<(), NgError> {
    match find(answer, b"result") {
        Some(b"ok") => Ok(()),
        _ => match find(answer, b"error-reason") {
            Some(b"Unknown call-id") => Err(NgError::UnknownCall),
            reason => {
                let reason = reason.unwrap_or(answer);
                Err(NgError::Refused(String::from_utf8_lossy(reason).into_owned()))
            }
        },
    }
}

/// How deep lists and dictionaries can be in each other. rtpengine needs a few levels.
const MAX_DEPTH: u32 = 32;

/// The first item of a bencoded text, and what comes after it.
fn item(text: &[u8], depth: u32) -> Option<(&[u8], &[u8])> {
    match text {
        [b'i', ..] => {
            let end = text.iter().position(|byte| *byte == b'e')?;
            Some(text.split_at(end + 1))
        }
        [b'l' | b'd', rest @ ..] => {
            let depth = depth.checked_sub(1)?;
            let mut left = rest;
            while *left.first()? != b'e' {
                left = item(left, depth)?.1;
            }
            Some(text.split_at(text.len() - left.len() + 1))
        }
        [b'0'..=b'9', ..] => {
            let colon = text.iter().position(|byte| *byte == b':')?;
            let len: usize = std::str::from_utf8(&text[..colon]).ok()?.parse().ok()?;
            let end = (colon + 1).checked_add(len)?;
            (end <= text.len()).then(|| text.split_at(end))
        }
        _ => None,
    }
}

/// The text of an item that is one.
fn string(item: &[u8]) -> Option<&[u8]> {
    let colon = item.iter().position(|byte| *byte == b':')?;
    item.first()?.is_ascii_digit().then(|| &item[colon + 1..])
}

/// The text with this name in a dictionary.
fn find<'a>(text: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let mut left = text.strip_prefix(b"d")?;
    while *left.first()? != b'e' {
        let (key, rest) = item(left, MAX_DEPTH)?;
        let (value, rest) = item(rest, MAX_DEPTH)?;
        if string(key)? == name {
            return string(value);
        }
        left = rest;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_found_beside_everything_else() {
        let text = b"d3:onei-7e4:listl2:okd1:xi1eee6:result2:ok3:two0:e";
        assert_eq!(find(text, b"result"), Some(&b"ok"[..]));
        assert_eq!(find(text, b"two"), Some(&b""[..]));
        assert_eq!(find(text, b"one"), None);
        assert_eq!(find(text, b"x"), None);
        for damaged in [&b""[..], b"d", b"d6:result", b"d6:result9:ok", b"d99999999999999999999:"] {
            assert_eq!(find(damaged, b"result"), None);
        }
    }

    #[test]
    fn an_answer_that_is_nested_too_deeply_is_refused() {
        let nested = |levels: usize| {
            [b"d1:a", &b"l".repeat(levels)[..], &b"e".repeat(levels), b"6:result2:oke"].concat()
        };
        assert_eq!(find(&nested(32), b"result"), Some(&b"ok"[..]));
        // As much as one datagram holds, and with less room than any thread has.
        let small = std::thread::Builder::new().stack_size(256 * 1024);
        let look = move || {
            for text in [nested(33), nested(32_000), b"l".repeat(65_000), b"d1:a".repeat(16_000)] {
                assert_eq!(find(&text, b"result"), None);
            }
        };
        small.spawn(look).expect("a thread").join().expect("it does not end the process");
    }
}
