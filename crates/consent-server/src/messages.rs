// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! Messages to the contacts of people. The server ties nobody to a company that
//! sends them: a program of the operator does it.

use std::fmt;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// The longest time that the program of the operator can take.
const TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(10);

/// One message to one contact. The code that is spoken in the call is never in it.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Message {
    /// `app`, `text-message` or `new-call`. In a new call the text is read out.
    pub channel: &'static str,
    /// The number, or the address in the app.
    pub contact: String,
    /// What to show or to read out.
    pub text: String,
}

/// Without the contact and the text, so that no log has them.
impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message").field("channel", &self.channel).finish_non_exhaustive()
    }
}

/// Something that sends messages.
pub trait Messages: fmt::Debug + Send + Sync {
    /// Hands `message` on. It returns when somebody has taken it, and not when it has
    /// arrived.
    ///
    /// # Errors
    ///
    /// Why nobody took it, for the operator. It must not name the contact.
    fn send(&self, message: &Message) -> Result<(), String>;
}

/// A program of the operator. It is started for each message without a shell and
/// without arguments, and gets one JSON object with `channel`, `contact` and `text` on
/// standard input. Exit status 0 means that it took the message.
#[derive(Debug, Clone)]
pub struct MessageCommand {
    program: PathBuf,
}

impl MessageCommand {
    /// The program at this path.
    #[must_use]
    pub const fn new(program: PathBuf) -> Self {
        Self { program }
    }

    fn wait(child: &mut Child) -> Result<(), String> {
        let end = Instant::now() + TIMEOUT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(status)) => return Err(format!("it ended with {status}")),
                Ok(None) if Instant::now() < end => thread::sleep(POLL),
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("it did not end within {} s", TIMEOUT.as_secs()));
                }
                Err(error) => return Err(error.to_string()),
            }
        }
    }
}

impl Messages for MessageCommand {
    fn send(&self, message: &Message) -> Result<(), String> {
        let Message { channel, contact, text } = message;
        let input = serde_json::json!({"channel": channel, "contact": contact, "text": text});
        let run = || {
            let mut child = Command::new(&self.program)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .map_err(|error| error.to_string())?;
            if let Some(mut stdin) = child.stdin.take() {
                // It is shorter than a pipe holds, so this does not wait. A program that
                // does not read it is judged by its exit status.
                let _ = stdin.write_all(input.to_string().as_bytes());
            }
            Self::wait(&mut child)
        };
        run().map_err(|error| format!("the message command {}: {error}", self.program.display()))
    }
}
