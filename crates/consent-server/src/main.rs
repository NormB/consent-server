// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The program `consent-server`: see the README of the crate.

mod arguments;

use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use consent::{About, Attestation, Level, Parties, PurposeRule, Rules};
use consent_server::{
    Clock, MadeCertificates, MessageCommand, Messages, Options, Places, Right, RulesFile, Service,
    SigningAlgorithm, Stir, TestCase, TestToken, Tls, create_test_authority, create_token,
    describe_trust, identity, init, make_certificate, serve, serve_certificates, verify,
};

#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

const LIMITS: &str = "\
A yes means that consent of the quality that the rules ask for is on file. It \
does not make a recording lawful.";

const NO_CERTIFICATE: &str = "\
there is no certificate for TLS. For a first try, make one, and add it to this command:
  consent-server cert create --name localhost --dir ./tls
  --tls-cert ./tls/cert.pem --tls-key ./tls/key.pem
Behind a proxy with TLS on this machine, add --allow-http instead: while the server is down, any \
local program can then take its port and say yes in its place.";

/// Answers "may I?" before a conversation is recorded, used, shared or kept.
#[derive(Debug, Parser)]
#[command(version, after_help = LIMITS)]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Read a file of rules, say what each purpose asks for, and warn about
    /// weak ones.
    CheckRules {
        /// The rules, in TOML.
        file: PathBuf,
    },
    /// Make the database, the keys and the stop log.
    Init {
        #[command(flatten)]
        directories: Directories,
        /// The algorithm of FIPS 204 that signs every record.
        #[arg(long, value_enum, default_value = "ml-dsa-65")]
        algorithm: Algorithm,
    },
    /// Answer questions until the process gets SIGINT or SIGTERM. At a SIGHUP the
    /// certificates, the rules and the tokens are read again.
    Serve(Box<ServeOptions>),
    /// Check the journal and its signatures, and change nothing. The server must be
    /// stopped.
    Verify {
        /// The directory with the database.
        #[arg(long, value_name = "DIR")]
        data: PathBuf,
        /// The directory of the stop log, to compare it too. This needs the store key.
        #[arg(long, value_name = "DIR")]
        stop_log: Option<PathBuf>,
        /// The public key of the server in PEM, from another place than beside the
        /// database: whoever can change both could sign everything anew.
        #[arg(long, value_name = "PEM")]
        public_key: Option<PathBuf>,
    },
    /// Say what the trust lists for signed numbers are: who keeps them, and until when
    /// they are good.
    CheckTrust {
        /// The directory with the lists.
        dir: PathBuf,
    },
    /// An emulation of signed numbers (STIR/SHAKEN), for tests and laboratories: an
    /// authority of our own, which no telephone company knows.
    #[command(subcommand)]
    StirTest(StirTestCommand),
    /// Make tokens for the programs that talk to the server.
    #[command(subcommand)]
    Token(TokenCommand),
    /// Make a certificate for TLS, for a first try or a private network.
    #[command(subcommand)]
    Cert(CertCommand),
}

#[derive(Debug, Args)]
struct Directories {
    /// The directory with the database and the keys.
    #[arg(long, value_name = "DIR")]
    data: PathBuf,
    /// The directory of the stop log. It belongs on another volume, which is not in the
    /// backup of the database: with it the server sees that a database is an old copy.
    #[arg(long, value_name = "DIR")]
    stop_log: PathBuf,
}

#[derive(Debug, Args)]
#[expect(clippy::struct_excessive_bools, reason = "each one is an option")]
struct ServeOptions {
    #[command(flatten)]
    directories: Directories,
    /// The rules, in TOML.
    #[arg(long, value_name = "FILE")]
    rules: PathBuf,
    /// The file of tokens that `token create` writes.
    #[arg(long, value_name = "FILE")]
    tokens: PathBuf,
    /// The address to listen on.
    #[arg(long, default_value = "127.0.0.1:8445")]
    listen: SocketAddr,
    /// Serve numbers about the server at /metrics on this loopback address, over plain HTTP. No
    /// person and no call is in them.
    #[arg(long, value_name = "ADDRESS")]
    metrics: Option<SocketAddr>,
    /// The certificate of the server in PEM, with those that vouch for it. The file can
    /// have two, one with ML-DSA (FIPS 204) and a classical one, or the option is there
    /// twice. Each client gets the one that it can check.
    #[arg(long, value_name = "PEM", requires = "tls_key")]
    tls_cert: Vec<PathBuf>,
    /// The private key of each certificate in the file of --tls-cert. Only its owner can
    /// read this file. The option is there as often as --tls-cert, in the same order.
    #[arg(long, value_name = "PEM", requires = "tls_cert")]
    tls_key: Vec<PathBuf>,
    /// Let clients in that offer no key exchange with ML-KEM (FIPS 203), and TLS 1.2.
    /// Whoever records such a connection may read it one day with a quantum computer.
    #[arg(long)]
    allow_classical_tls: bool,
    /// Serve plain HTTP, on a loopback address only, for a proxy with TLS on this
    /// machine. While the server is down, any local program can take its port and say
    /// yes in its place.
    #[arg(long, conflicts_with_all = ["tls_cert", "tls_key", "allow_classical_tls"])]
    allow_http: bool,
    /// The program that sends a message to a contact. It gets a JSON object with
    /// `channel`, `contact` and `text` on standard input. Without it nothing reaches
    /// level 2 but staff.
    #[arg(long, value_name = "PROGRAM")]
    message_command: Option<PathBuf>,
    /// Check signed calling numbers (STIR/SHAKEN) with the trust lists in this directory.
    /// The README says which files it has and where they come from.
    #[arg(long, value_name = "DIR", requires = "stir_cert_host")]
    stir_trust: Option<PathBuf>,
    /// A host from which the certificates of signers are fetched, over https. Can be
    /// repeated. No other one is asked.
    #[arg(long, value_name = "HOST", requires = "stir_trust")]
    stir_cert_host: Vec<String>,
    /// Fetch these certificates also from hosts without ML-KEM. They are public, and
    /// checked against the trust list.
    #[arg(long, requires = "stir_trust")]
    allow_classical_tls_to_cert_hosts: bool,
    /// FOR TESTS ONLY: check signed numbers with the lists that `stir-test create` made.
    /// They say nothing about anybody. Every answer and every record is marked as a test,
    /// and no yes of it counts for a server without this option.
    #[arg(long, value_name = "DIR", conflicts_with = "stir_trust")]
    stir_test_trust: Option<PathBuf>,
    /// The name of this server, for whoever deletes files at its word. It has to be another one for each
    /// copy of the data, so give it here and nowhere in the data. Without it there is no list of changes.
    #[arg(long, value_name = "NAME")]
    name: Option<String>,
    /// Start although the stop log is on the volume of the database. A restored backup
    /// of that volume can then bring back what was withdrawn.
    #[arg(long)]
    allow_stop_log_on_same_volume: bool,
    /// How often to sign how far the journal is, in seconds.
    #[arg(long, value_name = "SECONDS", default_value_t = 600,
        value_parser = clap::value_parser!(u64).range(1..=86_400))]
    checkpoint_interval: u64,
}

#[derive(Debug, Subcommand)]
enum TokenCommand {
    /// Make a token, print it, and add its hash to the file. The server reads the file
    /// at its start and at a SIGHUP. To take a token back, remove its entry.
    Create {
        /// The file of tokens.
        #[arg(long, value_name = "FILE")]
        tokens: PathBuf,
        /// Who gets the token. The name is with each decision.
        #[arg(long)]
        name: String,
        /// What it is good for. Can be repeated. No token has evidence and one of
        /// contacts and reply.
        #[arg(long, value_enum, required = true)]
        right: Vec<RightName>,
        /// It is for a program with AI: it can ask and stop, and nothing else.
        #[arg(long)]
        agent: bool,
        /// It is for this recorder alone, by the name that the reports of its calls give. Only with
        /// this it can say that a file is gone.
        #[arg(long, value_name = "NAME")]
        recorder: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum RightName {
    /// Reports calls and key presses. For the switchboard.
    Evidence,
    /// Delivers the answers of contacts.
    Reply,
    /// Asks "may I?".
    Ask,
    /// Sees which calls a gate is to record, and when the needed consent was there.
    Record,
    /// Withdraws and disputes.
    Stop,
    /// Changes contacts, and erases people.
    Contacts,
    /// Closes disputes, and opens the server after a restore.
    Resolve,
    /// Reads the journal, and who relied on a record.
    Audit,
}

impl From<RightName> for Right {
    fn from(name: RightName) -> Self {
        match name {
            RightName::Evidence => Self::Evidence,
            RightName::Reply => Self::Reply,
            RightName::Ask => Self::Ask,
            RightName::Record => Self::Record,
            RightName::Stop => Self::Stop,
            RightName::Contacts => Self::Contacts,
            RightName::Resolve => Self::Resolve,
            RightName::Audit => Self::Audit,
        }
    }
}

#[derive(Debug, Subcommand)]
enum StirTestCommand {
    /// Make a test authority, a service provider that it vouches for, one whose
    /// certificate was taken back, and one of an authority that nobody knows.
    Create {
        /// The directory for the files. It must be empty or not exist.
        #[arg(long)]
        dir: PathBuf,
        /// Where the certificates will be.
        #[arg(long, default_value = "https://localhost:8446")]
        url: String,
        /// For how many days everything is good.
        #[arg(long, default_value_t = 30)]
        days: u16,
    },
    /// Print the value of an Identity header for a call. A real check refuses it.
    Identity {
        /// The directory of the test authority.
        #[arg(long)]
        dir: PathBuf,
        /// The calling number.
        #[arg(long)]
        from: String,
        /// The called number.
        #[arg(long)]
        to: String,
        /// What the signer says about the calling number.
        #[arg(long, value_enum, default_value = "A", ignore_case = true)]
        attestation: Letter,
        /// What is wrong with the token.
        #[arg(long, value_enum, default_value = "good")]
        case: Case,
    },
    /// Have the certificates of the test authority for the server, until the process ends.
    Serve {
        /// The directory of the test authority.
        #[arg(long)]
        dir: PathBuf,
        /// The address, on this machine.
        #[arg(long, default_value = "127.0.0.1:8446")]
        listen: SocketAddr,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Letter {
    /// The company knows its customer and the customer's right to the number.
    #[value(name = "A")]
    A,
    /// It knows its customer, not the right to the number.
    #[value(name = "B")]
    B,
    /// The call only came in through it.
    #[value(name = "C")]
    C,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Case {
    /// Nothing is wrong.
    Good,
    /// It is an hour old.
    Expired,
    /// Its authority is not on the list.
    UnknownAuthority,
    /// Its certificate was taken back.
    Revoked,
    /// One bit of the signature was changed.
    BrokenSignature,
}

#[derive(Debug, Subcommand)]
enum CertCommand {
    /// Write cert.pem for --tls-cert, key.pem for --tls-key, and ca.pem, which clients
    /// take with --ca. Each has two parts: a classical one first, for clients that have
    /// no ML-DSA in TLS, and a post-quantum one, with ML-DSA-65 of FIPS 204. Nobody else
    /// trusts these certificates. The keys that signed them are not kept. A file that is
    /// there already is never overwritten.
    Create {
        /// The name or the IP address of the server, as in its address. Can be
        /// repeated. With localhost the loopback addresses are in it too.
        #[arg(long, required = true)]
        name: Vec<String>,
        /// The directory for the files.
        #[arg(long)]
        dir: PathBuf,
        /// For how many days the certificate is good, at most 825.
        #[arg(long, default_value_t = 90)]
        days: u16,
        /// Which certificates to make.
        #[arg(long, value_enum, default_value = "both")]
        algorithm: CertificateAlgorithm,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum CertificateAlgorithm {
    /// One with ECDSA P-256 and one with ML-DSA-65, in the same files.
    Both,
    /// Post-quantum: ML-DSA-65 (FIPS 204). A client without it cannot connect.
    #[value(name = "ml-dsa-65")]
    MlDsa65,
    /// Post-quantum: ML-DSA-87. A client without it cannot connect.
    #[value(name = "ml-dsa-87")]
    MlDsa87,
    /// Classical: ECDSA with P-256.
    Es256,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Algorithm {
    #[value(name = "ml-dsa-65")]
    MlDsa65,
    #[value(name = "ml-dsa-87")]
    MlDsa87,
}

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn main() -> ExitCode {
    let done = match arguments::read::<Arguments>().command {
        Command::CheckRules { file } => check_rules(&file),
        Command::Init { directories: Directories { data, stop_log }, algorithm } => {
            let algorithm = match algorithm {
                Algorithm::MlDsa65 => SigningAlgorithm::MlDsa65,
                Algorithm::MlDsa87 => SigningAlgorithm::MlDsa87,
            };
            init(&data, &stop_log, algorithm).map_err(Into::into)
        }
        Command::Serve(options) => run(*options),
        Command::Verify { data, stop_log, public_key } => {
            verify(&data, stop_log.as_deref(), public_key.as_deref())
                .map(|found| println!("ok: {found}\nkey: {}", found.key))
                .map_err(Into::into)
        }
        Command::CheckTrust { dir } => {
            describe_trust(&dir, false).map(|text| println!("{text}")).map_err(Into::into)
        }
        Command::StirTest(command) => stir_test(command),
        Command::Token(TokenCommand::Create { tokens, name, right, agent, recorder }) => {
            let rights: Vec<_> = right.into_iter().map(Right::from).collect();
            create_token(&tokens, &name, &rights, agent, recorder.as_deref())
                .map(|token| println!("{token}"))
                .map_err(Into::into)
        }
        Command::Cert(CertCommand::Create { name, dir, days, algorithm }) => {
            let which = match algorithm {
                CertificateAlgorithm::Both => MadeCertificates::Both,
                CertificateAlgorithm::MlDsa65 => MadeCertificates::MlDsa,
                CertificateAlgorithm::MlDsa87 => MadeCertificates::MlDsa87,
                CertificateAlgorithm::Es256 => MadeCertificates::Classical,
            };
            make_certificate(&dir, &name, days, which).map_err(Into::into)
        }
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("consent-server: {error}");
            ExitCode::FAILURE
        }
    }
}

fn warn_of_weak(rules: &Rules) {
    for purpose in rules.weak() {
        let is_claim = rules.get(purpose).is_some_and(|rule| rule.level == Level::Claimed);
        let who = if is_claim { "says a person's name" } else { "has a person's telephone" };
        eprintln!("warning: {purpose}: whoever {who} can agree for them");
    }
}

fn warn_of_gaps(gaps: Vec<String>) {
    for gap in gaps {
        eprintln!("warning: {gap}");
    }
}

fn stir_test(command: StirTestCommand) -> Outcome {
    match command {
        StirTestCommand::Create { dir, url, days } => {
            create_test_authority(&dir, &url, days)?;
            println!("{}", describe_trust(&dir, true)?);
        }
        StirTestCommand::Identity { dir, from, to, attestation, case } => {
            let attestation = match attestation {
                Letter::A => Attestation::Full,
                Letter::B => Attestation::Partial,
                Letter::C => Attestation::Gateway,
            };
            let case = match case {
                Case::Good => TestCase::Good,
                Case::Expired => TestCase::Expired,
                Case::UnknownAuthority => TestCase::UnknownAuthority,
                Case::Revoked => TestCase::Revoked,
                Case::BrokenSignature => TestCase::BrokenSignature,
            };
            println!("{}", identity(&dir, &TestToken { from: &from, to: &to, attestation, case })?);
        }
        StirTestCommand::Serve { dir, listen } => {
            let listener =
                TcpListener::bind(listen).map_err(|error| format!("{listen}: {error}"))?;
            eprintln!("consent-server: TEST certificates at https://{}", listener.local_addr()?);
            serve_certificates(&dir, &listener)?;
        }
    }
    Ok(())
}

fn check_rules(file: &std::path::Path) -> Outcome {
    let file = RulesFile::read(file)?;
    println!("rules, version {}", file.rules().version());
    for (purpose, rule) in file.rules().iter() {
        println!("{purpose}: {}", describe(rule));
    }
    for (id, version, purposes) in file.prompts() {
        let purposes: Vec<_> = purposes.map(ToString::to_string).collect();
        println!("text {id}, version {version}: {}", purposes.join(", "));
    }
    for basis in file.bases() {
        println!("{basis}");
    }
    let (calls, records) = file.keep_days();
    if let Some(days) = calls {
        println!("Call-IDs and codes of numbers end {days} days after the call");
    }
    if let Some(days) = records {
        println!("all else ends {days} days after the last yes or no of a call has ended");
    }
    warn_of_weak(file.rules());
    warn_of_gaps(file.gaps(&Clock::default()));
    Ok(())
}

fn run(options: ServeOptions) -> Outcome {
    let ServeOptions { directories: Directories { data, stop_log }, tls_cert, tls_key, .. } =
        options;
    if tls_cert.len() != tls_key.len() {
        return Err("--tls-cert and --tls-key are there as often as each other".into());
    }
    let network = if options.allow_http {
        eprintln!("warning: --allow-http: nothing proves to a client that this is the server");
        Options::plain_http()
    } else if tls_cert.is_empty() {
        return Err(NO_CERTIFICATE.into());
    } else {
        let tls = Tls::new(tls_cert.into_iter().zip(tls_key).collect());
        Options::https(if options.allow_classical_tls {
            eprintln!(
                "warning: --allow-classical-tls: whoever records a connection without ML-KEM may \
                 read it one day with a quantum computer"
            );
            tls.allow_classical()
        } else {
            tls
        })
    };
    let messages = options
        .message_command
        .map(|program| Box::new(MessageCommand::new(program)) as Box<dyn Messages>);
    let stir = if let Some(directory) = options.stir_test_trust {
        eprintln!(
            "warning: --stir-test-trust: THIS IS A TEST. Signed numbers are checked with an \
             authority of our own, and say nothing about anybody. Every answer and every record is \
             marked as a test"
        );
        Some(Stir::emulated(directory))
    } else {
        options.stir_trust.map(|directory| {
            let stir = Stir::new(directory, options.stir_cert_host);
            if options.allow_classical_tls_to_cert_hosts {
                eprintln!(
                    "warning: --allow-classical-tls-to-cert-hosts: certificates of signers are \
                     fetched without ML-KEM too"
                );
                stir.allow_classical_tls()
            } else {
                stir
            }
        })
    };
    let places = Places { data, stop_log, rules: options.rules, tokens: options.tokens };
    let service = Service::open(&places, messages, Clock::default(), stir)?;
    let service = match options.name {
        Some(name) => service.with_name(name)?,
        None => service,
    };
    #[cfg(feature = "witness")]
    let service = match std::env::var_os("CONSENT_SERVER_TEST_WITNESS") {
        Some(list) => service.with_witness(list.into()),
        None => service,
    };
    if service.stop_log_shares_volume()? {
        if !options.allow_stop_log_on_same_volume {
            return Err(
                "the stop log is on the volume of the database: a restored backup of that \
                        volume can bring back what was withdrawn. Put it on another one, or add \
                        --allow-stop-log-on-same-volume"
                    .into(),
            );
        }
        eprintln!("warning: --allow-stop-log-on-same-volume: one restored volume undoes a stop");
    }
    let rules = service.rules();
    warn_of_weak(&rules);
    warn_of_gaps(service.rule_gaps());
    for basis in service.bases() {
        eprintln!("consent-server: {basis}");
    }
    warn_of_numbers(service.checks_numbers(), &rules);
    if let Some(why) = service.closed() {
        eprintln!(
            "CLOSED: {why}. Every answer is no until a member of staff has looked and sent a \
             release (POST /v1/release)."
        );
    }
    warn_of_holds(&service)?;
    eprintln!(
        "consent-server: whoever joins is in the call from the report on. If it comes late, send \
         since (POST /v1/sessions/ID/parties)"
    );
    eprintln!("consent-server: records are signed with {}", service.signing_algorithm().name());
    let network = if let Some(address) = options.metrics {
        let listener = listen(address)?;
        eprintln!("consent-server: metrics on http://{}/metrics", listener.local_addr()?);
        network.metrics(listener)
    } else {
        network
    };
    let listener = listen(options.listen)?;
    let address = listener.local_addr()?;
    let scheme = if options.allow_http { "http" } else { "https" };
    eprintln!("consent-server: {scheme}://{address}");
    let network = network.checkpoints_every(Duration::from_secs(options.checkpoint_interval));
    Ok(serve(service, listener, network.ready(|| eprintln!("consent-server: ready")))?)
}

fn listen(address: SocketAddr) -> Result<TcpListener, String> {
    TcpListener::bind(address).map_err(|error| format!("{address}: {error}"))
}

/// What waits for the staff.
fn warn_of_holds(service: &Service) -> Outcome {
    if let Some((disputes, holds, oldest)) = service.count_holds()? {
        eprintln!(
            "warning: {disputes} open disputes and {holds} holds, the oldest since {oldest}. \
             Nothing that they reach is deleted before somebody ends them (GET /v1/holds)"
        );
    }
    Ok(())
}

/// How a signed number is checked, or what can never be reached because it is not.
fn warn_of_numbers(checks: Option<bool>, rules: &Rules) {
    match checks {
        Some(false) => eprintln!(
            "consent-server: signed numbers are checked with ES256, which STIR/SHAKEN fixes. It is \
             classical, and not post-quantum"
        ),
        Some(true) => {}
        None => {
            let needs = |rule: &PurposeRule| rule.level == Level::NumberAttested;
            for (purpose, _) in rules.iter().filter(|(_, rule)| needs(rule)) {
                eprintln!(
                    "warning: {purpose}: the rule asks for level 1, and without --stir-trust \
                     nothing reaches it but level 2"
                );
            }
        }
    }
}

fn describe(rule: &PurposeRule) -> String {
    let about = match rule.about {
        About::Participant => "the participant",
        _ => "the person",
    };
    let parties = match rule.parties {
        Parties::One => "one party",
        _ => "all parties",
    };
    let age = match rule.max_age_s {
        0 => "ask before each act".to_owned(),
        seconds => format!("ask again within {seconds} s"),
    };
    let other = if rule.refuse_same_number { ", not by the calling number" } else { "" };
    let from = rule.from.as_ref().map(|source| format!(", made from {source}")).unwrap_or_default();
    format!("about {about}, level {}, {parties}, {age}{other}{from}", rule.level.number())
}
