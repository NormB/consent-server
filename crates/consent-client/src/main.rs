// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The program `consent-client`: see the README of the crate.

mod arguments;
mod gate;
mod watch;

use std::ffi::OsString;
use std::fs;
use std::io::{Read as _, Write as _};
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use clap::{Args, Parser, Subcommand};
use consent_client::{Answer, Client, Error, HeldYes, Question, Settings, boot_time};
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use serde_json::{Value, json};
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};

const STATUS: &str = "\
Exit status: 0 yes or done, 1 no or refused, 2 a wrong command line, 3 no answer. \
A yes means that consent of the quality that the rules ask for is on file. It does \
not make the act lawful.";

/// Between two looks at whether a command has ended.
const POLL: Duration = Duration::from_millis(100);
/// A server gets at least this time for its answer, however short a yes lives.
const SHORTEST: Duration = Duration::from_millis(500);
/// How soon a question that got no answer is asked again, or sooner if the yes is a short one.
const AGAIN: Duration = Duration::from_secs(1);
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
    /// Ends the command of `run` if that is gone.
    #[command(hide = true)]
    Guard,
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
    /// Tell the program that keeps the recordings which of them have to go, stay or be looked at.
    Watch(Watch),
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
    /// Say whether the server can answer yes to anybody, for a script or a monitor. It needs no
    /// token.
    Ready {
        #[command(flatten)]
        address: Address,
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
struct Address {
    #[arg(long, help = "The server, for example https://localhost:8445")]
    url: String,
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
}

/// A server, and who asks it.
#[derive(Debug, Args)]
struct Server {
    #[command(flatten)]
    address: Address,
    /// A file with the token, which only its owner can read.
    #[arg(long, value_name = "FILE")]
    token_file: PathBuf,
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

#[derive(Debug, Args)]
struct Watch {
    #[command(flatten)]
    server: Server,
    /// The name of the server, as its option --name gives it. Nothing is done at the word of another one.
    #[arg(long = "server", value_name = "NAME")]
    server_name: String,
    /// The name of the recorder, as the reports of its calls give it. The token has to be for it.
    #[arg(long)]
    recorder: String,
    /// The purpose to ask about before a file goes.
    #[arg(long, default_value = "record")]
    purpose: String,
    /// The file that keeps how far the list was read and what is not done yet.
    #[arg(long, value_name = "FILE")]
    state: PathBuf,
    /// Read the list from its beginning, as after a backup of the recordings was put back.
    #[arg(long)]
    from_start: bool,
    /// Go on after the database of the server was restored, when somebody has looked: a yes that was said
    /// after the backup is lost, and the list begins again. The message names the EPOCH.
    #[arg(long, value_name = "EPOCH", allow_hyphen_values = true)]
    after_restore: Option<String>,
    /// Look once and end. The exit status is 1 if something is left to do.
    #[arg(long)]
    once: bool,
    /// The program for a call in which somebody was erased. It gets the session, and on standard input
    /// a JSON object with `intervals` and the lines in `erased`. Without it such a call is reported.
    #[arg(long, value_name = "PROGRAM")]
    on_erased: Option<PathBuf>,
    /// The command with its arguments, after --. It gets two more: deleted, held or check, and
    /// the session. Exit status 0 says that it is done.
    #[arg(last = true, required = true)]
    command: Vec<OsString>,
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

fn read(path: &Path) -> Result<String, Failure> {
    fs::read_to_string(path).map_err(|error| Failure::Wrong(format!("{}: {error}", path.display())))
}

impl Address {
    fn client(&self, token: &str, allow_test: bool) -> Result<Client, Failure> {
        if self.allow_classical_tls {
            eprintln!("warning: --allow-classical-tls: the connection may have no ML-KEM");
        }
        if self.allow_http && self.url.starts_with("http://") {
            eprintln!("warning: --allow-http: nothing proves that this is the server");
        }
        let settings = Settings {
            ca: self.ca.as_deref().map(read).transpose()?,
            allow_classical_tls: self.allow_classical_tls,
            require_post_quantum_certificate: self.require_post_quantum_certificate,
            allow_http: self.allow_http,
            allow_test,
        };
        Ok(Client::new(&self.url, token, &settings)?)
    }
}

impl Server {
    fn client(&self) -> Result<Client, Failure> {
        let token = read(&self.token_file)?;
        let mode = self.token_file.metadata().map_or(0, |found| found.permissions().mode());
        if mode & 0o077 != 0 {
            let path = self.token_file.display();
            let text = format!("{path}: others can use this token: chmod 600 {path}");
            return Err(Failure::Wrong(text));
        }
        if self.allow_test {
            eprintln!("warning: --allow-test: THIS IS A TEST. A yes can come from an emulation");
        }
        self.address.client(token.trim(), self.allow_test)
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
        Task::Guard => {
            guard();
            Ok(())
        }
        Task::Gate(gate) => run_gate(gate),
        Task::Watch(watch) => {
            let client = watch.server.client()?;
            let ends = told_to_end(&[SIGINT, SIGTERM, SIGHUP]).map_err(Failure::Wrong)?;
            let options = watch::Options {
                server: watch.server_name,
                recorder: watch.recorder,
                purpose: watch.purpose,
                state: watch.state,
                from_start: watch.from_start,
                after_restore: watch.after_restore,
                once: watch.once,
                on_erased: watch.on_erased,
                command: watch.command,
            };
            watch::run(&client, &options, &ends).map_err(Failure::Refused)
        }
        Task::Withdraw { server, session, party, reference, date, delete } => {
            let body = match reference {
                Some(reference) => {
                    json!({"reference": reference, "call_date": date, "delete": delete})
                }
                None => json!({"session": session, "party": party}),
            };
            send(&server.client()?, "POST", "/v1/withdrawals", body)
        }
        // The library wants a token, and this request has no use for one.
        Task::Ready { address } => {
            send(&address.client("none", false)?, "GET", "/ready", Value::Null)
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
    let answer = client.request(method, path, &body);
    match &answer {
        Ok(good) => println!("{good}"),
        // A stop in it can count all the same.
        Err(Error::Refused { filed: Some(filed), .. }) => println!("{filed}"),
        Err(_) => {}
    }
    answer?;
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

/// Asks again and again, and gives each answer with the time at which the question was sent.
/// Whoever holds the yes does not wait for this. One question without an answer leaves time for
/// others before the yes ends.
fn renewals(
    client: &Arc<Client>,
    decision: &str,
    max_age: Duration,
) -> mpsc::Receiver<Result<(Answer, Duration), Error>> {
    let (sender, answers) = mpsc::channel();
    let (client, decision) = (Arc::clone(client), decision.to_owned());
    let within = (max_age / 8).max(SHORTEST);
    thread::spawn(move || {
        thread::sleep(max_age / 2);
        loop {
            let answer = client.renew_within(&decision, within);
            let pause = if answer.is_ok() { max_age / 4 } else { AGAIN.min(max_age / 16) };
            if sender.send(answer).is_err() {
                break;
            }
            thread::sleep(pause);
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
    let wrong = |error: std::io::Error| Failure::Wrong(format!("the guard: {error}"));
    let is_told = told_to_end(&[SIGINT, SIGTERM, SIGHUP]).map_err(Failure::Wrong)?;
    let mut guard = Guard::start().map_err(wrong)?;
    let mut child = Command::new(&command[0])
        .args(&command[1..])
        // What the command starts is ended with it.
        .process_group(0)
        .spawn()
        .map_err(|error| Failure::Wrong(format!("{}: {error}", command[0].to_string_lossy())))?;
    let failed = |error: std::io::Error| Failure::Refused(error.to_string());
    if let Err(error) = guard.watch(&child) {
        end_command(&mut child, boot_time() + END);
        return Err(wrong(error));
    }
    let max_age = Duration::from_secs(given.max_age_s);
    // A yes for one act was for its start.
    let answers = (!max_age.is_zero()).then(|| renewals(client, &given.decision, max_age));
    // The command gets this time to end by itself, before the yes has ended.
    let grace = END.min(max_age / 8);
    let mut limit = boot_time() + yes.left(boot_time());
    // A yes for one act has no end.
    let latest = |limit: Duration| {
        let at = boot_time() + END;
        if max_age.is_zero() { at } else { at.min(limit) }
    };
    let status = loop {
        if let Some(status) = child.try_wait().map_err(failed)? {
            break status;
        }
        if is_told.load(SeqCst) {
            end_command(&mut child, latest(limit));
            guard.end();
            return Err(Failure::Refused("told to end, and the command was ended".to_owned()));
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
                guard.end();
                let text = "the yes has ended, and the command was ended";
                return Err(Failure::Refused(text.to_owned()));
            }
        }
        thread::sleep(POLL);
    };
    // What it left behind has no yes of its own.
    end_command(&mut child, latest(limit));
    guard.end();
    let _ = client.end(&given.decision);
    if status.success() {
        Ok(())
    } else {
        Err(Failure::Refused(format!("the command ended with {status}")))
    }
}

/// Set when the process is told to end by one of these signals.
fn told_to_end(signals: &[i32]) -> Result<Arc<AtomicBool>, String> {
    let flag = Arc::new(AtomicBool::new(false));
    for signal in signals {
        signal_hook::flag::register(*signal, Arc::clone(&flag)).map_err(|e| e.to_string())?;
    }
    Ok(flag)
}

/// Tells a command and all that it started to end, and ends what is still there `at` this time.
fn end_command(child: &mut Child, at: Duration) {
    let group = Pid::from_child(child);
    end_group(group, at, || matches!(child.try_wait(), Ok(None)));
    let _ = child.wait();
}

fn end_group(group: Pid, at: Duration, mut is_running: impl FnMut() -> bool) {
    let _ = kill_process_group(group, Signal::TERM);
    while boot_time() < at && (is_running() || test_kill_process_group(group).is_ok()) {
        thread::sleep(POLL.min(at.saturating_sub(boot_time())));
    }
    let _ = kill_process_group(group, Signal::KILL);
}

/// A second process that ends the command if this one is gone and could not do it.
struct Guard {
    process: Child,
    input: ChildStdin,
}

impl Guard {
    fn start() -> std::io::Result<Self> {
        let mut process = Command::new(std::env::current_exe()?)
            .arg("guard")
            .stdin(Stdio::piped())
            // A signal of the terminal is for the first one.
            .process_group(0)
            .spawn()?;
        let input = process.stdin.take().ok_or_else(|| std::io::Error::other("no pipe"))?;
        Ok(Self { process, input })
    }

    fn watch(&mut self, child: &Child) -> std::io::Result<()> {
        writeln!(self.input, "{}", child.id())
    }

    /// The command and all that it started has ended.
    fn end(mut self) {
        let _ = writeln!(self.input, "{DONE}");
        drop(self.input);
        let _ = self.process.wait();
    }
}

/// What the guard reads when it has nothing more to do.
const DONE: &str = "done";

/// Reads the group of a command, and ends that when nobody can write any more.
fn guard() {
    let mut text = String::new();
    let _ = std::io::stdin().read_to_string(&mut text);
    let mut lines = text.lines();
    let group = lines.next().and_then(|line| line.parse().ok()).and_then(Pid::from_raw);
    if let Some(group) = group.filter(|_| lines.next() != Some(DONE)) {
        end_group(group, boot_time() + END, || false);
    }
}
