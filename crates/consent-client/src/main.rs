// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The program `consent-client`: see the README of the crate.

mod arguments;
mod gate;

use std::ffi::OsString;
use std::fs;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use consent_client::{Answer, Client, Error, HeldYes, Question, Settings, boot_time};
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};

const STATUS: &str = "\
Exit status: 0 yes or done, 1 no or refused, 2 a wrong command line, 3 no answer. \
A yes means that consent of the quality that the rules ask for is on file. It does \
not make the act lawful.";

/// Between two looks at whether a command has ended.
const POLL: Duration = Duration::from_millis(100);
/// How long a command that is told to end can take.
const END: Duration = Duration::from_secs(5);

/// Asks consent-server before a conversation is recorded, used, shared or kept.
#[derive(Debug, Parser)]
#[command(name = "consent-client", version, after_help = STATUS)]
struct Arguments {
    #[command(subcommand)]
    command: Task,
}

#[derive(Debug, Subcommand)]
enum Task {
    /// Ask "may I?" and print the answer.
    Ask {
        #[command(flatten)]
        server: Server,
        #[command(flatten)]
        what: What,
    },
    /// Start a command only after a yes. If the yes has an age limit, it is renewed while
    /// the command runs, and the command is ended when the yes ends.
    Run {
        #[command(flatten)]
        server: Server,
        #[command(flatten)]
        what: What,
        /// The command with its arguments, after --.
        #[arg(last = true, required = true)]
        command: Vec<OsString>,
    },
    /// Let rtpengine record a call only while the server says yes.
    Gate(Gate),
    /// Take back what was agreed to: for a line of a call, or with a reference.
    Withdraw {
        #[command(flatten)]
        server: Server,
        /// The conversation, for somebody who is on the line.
        #[arg(long, requires = "party", conflicts_with = "reference")]
        session: Option<String>,
        /// The place of the line in the conversation, from 0.
        #[arg(long, requires = "session")]
        party: Option<usize>,
        /// The ten digits that were given in the call.
        #[arg(long, requires = "date", required_unless_present = "session")]
        reference: Option<String>,
        /// The day of the call, as 2026-12-23.
        #[arg(long, requires = "reference")]
        date: Option<String>,
        /// The recordings of the conversation are to be deleted too.
        #[arg(long, requires = "reference")]
        delete: bool,
    },
    /// Send any request of the interface, and print the answer.
    Request {
        #[command(flatten)]
        server: Server,
        /// GET, POST, PUT or DELETE.
        method: String,
        /// The address after the name of the server, such as /v1/sessions.
        path: String,
        /// The body, in JSON.
        #[arg(default_value = "{}")]
        body: String,
    },
}

/// How to reach the server.
#[derive(Debug, Args)]
#[expect(clippy::struct_excessive_bools, reason = "each one is an option")]
struct Server {
    #[arg(long, help = "The server, for example https://localhost:8445")]
    url: String,
    /// A file with the token, which only its owner can read.
    #[arg(long, value_name = "FILE")]
    token_file: PathBuf,
    /// Trust only the certificates in this PEM file, and not the authorities of the
    /// system. The file ca.pem of `consent-server cert create` is one.
    #[arg(long, value_name = "PEM")]
    ca: Option<PathBuf>,
    /// Allow TLS without ML-KEM (FIPS 203), and TLS 1.2. Whoever records such a
    /// connection may read it one day with a quantum computer.
    #[arg(long)]
    allow_classical_tls: bool,
    /// Take only certificates with ML-DSA (FIPS 204): that of the server and those that
    /// vouch for it. As far as we know no public authority issues them, so this goes
    /// with --ca.
    #[arg(long)]
    require_post_quantum_certificate: bool,
    /// Allow an http URL, for a server on this machine only. While the server is down,
    /// any local program can take its port and say yes in its place.
    #[arg(long)]
    allow_http: bool,
    /// FOR TESTS ONLY: take a yes of a server that runs with an emulation of signed
    /// numbers (`consent-server serve --stir-test-trust`). It says nothing about anybody.
    /// Without this it is a no with the reason `test`.
    #[arg(long)]
    allow_test: bool,
}

#[derive(Debug, Args)]
struct What {
    /// The use, such as record or share.
    #[arg(long)]
    purpose: String,
    /// The conversation, by the name that the server gave it.
    #[arg(long)]
    session: String,
    /// The program that will use the yes. It is in the list of who relied on it.
    #[arg(long, default_value = "consent-client")]
    used_by: String,
    /// For sharing: with whom.
    #[arg(long)]
    recipient: Option<String>,
    /// A summary is enough.
    #[arg(long)]
    summary: bool,
}

#[derive(Debug, Args)]
struct Gate {
    #[command(flatten)]
    server: Server,
    /// The name of this gate. The switchboard gives it with each call, as `recorder`.
    #[arg(long)]
    recorder: String,
    /// The address of the control protocol "ng" of rtpengine.
    #[arg(long, default_value = "127.0.0.1:2223")]
    rtpengine: SocketAddr,
    /// The recording-dir of rtpengine, on this machine. Its recording-method is pcap.
    #[arg(long, value_name = "DIR")]
    recording_dir: PathBuf,
    /// Where recordings go, with only what the needed consent covers.
    #[arg(long, value_name = "DIR")]
    out: PathBuf,
    /// The purpose to ask for.
    #[arg(long, default_value = "record")]
    purpose: String,
    /// Allow an rtpengine that is not on this machine. The protocol ng has no
    /// protection: anybody on the way can start and stop recordings.
    #[arg(long)]
    allow_ng_on_network: bool,
    /// Only stop the recordings that an earlier gate left open, and end. For the service
    /// manager, after the gate has ended.
    #[arg(long)]
    stop_only: bool,
}

/// Why the program ends without a yes.
enum Failure {
    /// The answer was printed.
    No,
    Refused(String),
    NoAnswer(String),
    Wrong(String),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match &error {
            Error::Refused { .. } => Self::Refused(error.to_string()),
            Error::Settings(_) => Self::Wrong(error.to_string()),
            _ => Self::NoAnswer(error.to_string()),
        }
    }
}

fn main() -> ExitCode {
    let (status, text) = match run(arguments::read::<Arguments>().command) {
        Ok(()) => return ExitCode::SUCCESS,
        Err(Failure::No) => return ExitCode::from(1),
        Err(Failure::Refused(text)) => (1, text),
        Err(Failure::Wrong(text)) => (2, text),
        Err(Failure::NoAnswer(text)) => (3, text),
    };
    eprintln!("consent-client: {text}");
    ExitCode::from(status)
}

impl Server {
    fn client(&self) -> Result<Client, Failure> {
        let read = |path: &Path| {
            fs::read_to_string(path)
                .map_err(|error| Failure::Wrong(format!("{}: {error}", path.display())))
        };
        let token = read(&self.token_file)?;
        let mode = self.token_file.metadata().map_or(0, |found| found.permissions().mode());
        if mode & 0o077 != 0 {
            let path = self.token_file.display();
            let text = format!("{path}: others can use this token: chmod 600 {path}");
            return Err(Failure::Wrong(text));
        }
        if self.allow_classical_tls {
            eprintln!("warning: --allow-classical-tls: the connection may have no ML-KEM");
        }
        if self.allow_http && self.url.starts_with("http://") {
            eprintln!("warning: --allow-http: nothing proves that this is the server");
        }
        if self.allow_test {
            eprintln!("warning: --allow-test: THIS IS A TEST. A yes can come from an emulation");
        }
        let settings = Settings {
            ca: self.ca.as_deref().map(read).transpose()?,
            allow_classical_tls: self.allow_classical_tls,
            require_post_quantum_certificate: self.require_post_quantum_certificate,
            allow_http: self.allow_http,
            allow_test: self.allow_test,
        };
        Ok(Client::new(&self.url, token.trim(), &settings)?)
    }
}

impl What {
    fn question(&self) -> Question<'_> {
        let mut question = Question::new(&self.purpose, &self.session, &self.used_by);
        question.recipient = self.recipient.as_deref();
        question.detail = self.summary.then_some("summary");
        question
    }
}

fn run(task: Task) -> Result<(), Failure> {
    match task {
        Task::Ask { server, what } => match server.client()?.ask(&what.question())?.0 {
            Answer::Yes(yes) => {
                println!("{}", yes.json);
                Ok(())
            }
            Answer::No(no) => {
                println!("{}", no.json);
                Err(Failure::No)
            }
        },
        Task::Run { server, what, command } => {
            run_command(&Arc::new(server.client()?), &what, &command)
        }
        Task::Gate(gate) => run_gate(gate),
        Task::Withdraw { server, session, party, reference, date, delete } => {
            let body = match reference {
                Some(reference) => {
                    json!({"reference": reference, "call_date": date, "delete": delete})
                }
                None => json!({"session": session, "party": party}),
            };
            send(&server.client()?, "POST", "/v1/withdrawals", body)
        }
        Task::Request { server, method, path, body } => {
            let body = serde_json::from_str(&body)
                .map_err(|error| Failure::Wrong(format!("the body: {error}")))?;
            send(&server.client()?, &method, &path, body)
        }
    }
}

#[expect(clippy::needless_pass_by_value, reason = "each caller made it for this")]
fn send(client: &Client, method: &str, path: &str, body: Value) -> Result<(), Failure> {
    println!("{}", client.request(method, path, &body)?);
    Ok(())
}

fn run_gate(gate: Gate) -> Result<(), Failure> {
    if !gate.rtpengine.ip().is_loopback() {
        if !gate.allow_ng_on_network {
            let text = "--rtpengine is not on this machine: this needs --allow-ng-on-network";
            return Err(Failure::Wrong(text.to_owned()));
        }
        eprintln!("warning: --allow-ng-on-network: anybody on the way can start a recording");
    }
    let word = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-');
    if gate.recorder.is_empty() || !gate.recorder.bytes().all(word) {
        return Err(Failure::Wrong("--recorder has letters, digits, _, . and -".to_owned()));
    }
    let client = gate.server.client()?;
    let options = gate::Options {
        rtpengine: gate.rtpengine,
        recording_dir: gate.recording_dir,
        out: gate.out,
        recorder: gate.recorder,
        purpose: gate.purpose,
    };
    let done = if gate.stop_only { gate::stop_only(&options) } else { gate::run(client, options) };
    done.map_err(Failure::Wrong)
}

/// Asks again and again, and gives each answer with the time at which the question was sent. The
/// server can take its time: whoever holds the yes does not wait for this.
fn renewals(
    client: &Arc<Client>,
    decision: &str,
    max_age: Duration,
) -> mpsc::Receiver<Result<(Answer, Duration), Error>> {
    let (sender, answers) = mpsc::channel();
    let (client, decision) = (Arc::clone(client), decision.to_owned());
    thread::spawn(move || {
        thread::sleep(max_age / 2);
        while sender.send(client.renew(&decision)).is_ok() {
            thread::sleep(max_age / 4);
        }
    });
    answers
}

/// Runs a command while there is a yes. Exit status 0 of the command is that of this
/// program, and every other one is 1.
fn run_command(client: &Arc<Client>, what: &What, command: &[OsString]) -> Result<(), Failure> {
    let (answer, sent) = client.ask(&what.question())?;
    let given = match &answer {
        Answer::Yes(yes) => yes.clone(),
        Answer::No(no) => {
            eprintln!("consent-client: no: {}", no.reasons.join(", "));
            return Err(Failure::No);
        }
    };
    let ended = || Failure::Refused("the yes ended before the command could start".to_owned());
    let mut yes = HeldYes::new(&answer, sent).ok_or_else(ended)?;
    if !yes.may_use(boot_time()) {
        return Err(ended());
    }
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        // What the command starts is ended with it.
        .process_group(0)
        .spawn()
        .map_err(|error| Failure::Wrong(format!("{}: {error}", command[0].to_string_lossy())))?;
    let failed = |error: std::io::Error| Failure::Refused(error.to_string());
    let max_age = Duration::from_secs(given.max_age_s);
    // A yes for one act was for its start.
    let answers = (!max_age.is_zero()).then(|| renewals(client, &given.decision, max_age));
    // The command gets this time to end by itself, before the yes has ended.
    let grace = END.min(max_age / 8);
    let mut limit = boot_time() + yes.left(boot_time());
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        if let Some(answers) = &answers {
            for answer in answers.try_iter() {
                match answer {
                    Ok((answer, sent)) => yes.renew(&answer, sent),
                    Err(Error::Refused { .. }) => yes.see_epoch(""),
                    // Without an answer the yes that is held lives to its end.
                    Err(_) => {}
                }
            }
            let now = boot_time();
            let left = yes.left(now);
            if !left.is_zero() {
                limit = now + left;
            }
            if left <= grace {
                end_command(&mut child, limit.min(now + END));
                let text = "the yes has ended, and the command was ended";
                return Err(Failure::Refused(text.to_owned()));
            }
        }
        thread::sleep(POLL);
    };
    let _ = client.end(&given.decision);
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Refused(format!("the command ended with {status}")))
    }
}

/// Tells a command to end, and ends it `at` this time if it is still there.
fn end_command(child: &mut Child, at: Duration) {
    let group = Pid::from_child(child);
    let _ = kill_process_group(group, Signal::TERM);
    while boot_time() < at && matches!(child.try_wait(), Ok(None)) {
        thread::sleep(POLL.min(at.saturating_sub(boot_time())));
    }
    // Also what the command left behind.
    let _ = kill_process_group(group, Signal::KILL);
    let _ = child.wait();
}
