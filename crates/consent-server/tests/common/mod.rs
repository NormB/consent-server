// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! A server for a test: over HTTPS, with a clock that the test moves and contacts whose
//! messages the test reads.
#![allow(dead_code, reason = "each test file uses a part of it")]

use std::collections::BTreeMap;
use std::fs::Permissions;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use consent_client::{Client, Error, Settings};
use consent_server::{
    Clock, MadeCertificates, Message, Messages, Options, Places, Right, Service, SigningAlgorithm,
    Stir, Tls, create_token, init, make_certificate, serve,
};
use serde_json::{Value, json};
use tokio::sync::watch;

pub const SECOND: i64 = 1000;
pub const MINUTE: i64 = 60 * SECOND;
pub const HOUR: i64 = 60 * MINUTE;
pub const DAY: i64 = 24 * HOUR;

pub const JOHN: &str = "per_john";
pub const JOHNS_NUMBER: &str = "+12025550123";
pub const JANES_NUMBER: &str = "+12025550199";

/// Recording needs the line. The rest needs the person, at level 2.
pub const RULES: &str = "
version = 1
operator = 'Example Bank'
[purpose.record]
about = 'participant'
[purpose.share]
about = 'person'
text = 'share this recording'
[purpose.train]
about = 'person'
[recipient.acme]
name = 'Acme Ltd'
";

/// A new directory of this test.
pub fn directory(name: &str) -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let number = COUNT.fetch_add(1, SeqCst);
    let place = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let place = place.join(format!("{name}-{}-{number}", std::process::id()));
    let _ = std::fs::remove_dir_all(&place);
    std::fs::create_dir_all(&place).expect("a directory");
    // Whatever the umask is: the program refuses a directory in which others can write.
    std::fs::set_permissions(&place, Permissions::from_mode(0o700)).expect("the rights");
    place
}

/// The certificates of all servers of this process.
pub fn certificates() -> &'static Path {
    static PLACE: OnceLock<PathBuf> = OnceLock::new();
    PLACE.get_or_init(|| {
        let place = directory("tls").join("made");
        let names = ["localhost".to_owned()];
        make_certificate(&place, &names, 2, MadeCertificates::Both).expect("certificates");
        place
    })
}

pub fn tls() -> Tls {
    let place = certificates();
    Tls::new(vec![(place.join("cert.pem"), place.join("key.pem"))])
}

pub fn settings() -> Settings {
    let ca = std::fs::read_to_string(certificates().join("ca.pem")).expect("the authority");
    Settings { ca: Some(ca), ..Settings::default() }
}

/// The telephones of everybody. Nothing is sent anywhere.
#[derive(Debug, Clone, Default)]
pub struct Phones(pub Arc<Mutex<Vec<Message>>>);

impl Messages for Phones {
    fn send(&self, message: &Message) -> Result<(), String> {
        self.0.lock().expect("the messages").push(message.clone());
        Ok(())
    }
}

pub struct Files {
    pub place: PathBuf,
    pub tokens: BTreeMap<&'static str, String>,
}

/// Who has which rights.
const ROLES: [(&str, &[Right]); 7] = [
    ("switchboard", &[Right::Evidence, Right::Stop]),
    ("messages", &[Right::Reply]),
    ("recorder", &[Right::Ask, Right::Record]),
    ("asker", &[Right::Ask]),
    ("website", &[Right::Stop]),
    ("customers", &[Right::Contacts]),
    ("staff", &[Right::Resolve, Right::Audit]),
];

impl Files {
    pub fn new(name: &str, rules: &str) -> Self {
        let place = directory(name);
        init(&place.join("data"), &place.join("stop-log"), SigningAlgorithm::MlDsa65)
            .expect("the directories");
        std::fs::write(place.join("rules.toml"), rules).expect("the rules");
        let path = place.join("tokens.toml");
        let token = |(name, rights): &(&'static str, &[Right])| {
            (*name, create_token(&path, name, rights, false).expect("a token"))
        };
        let tokens = ROLES.iter().map(token).collect();
        Self { place, tokens }
    }

    pub fn places(&self) -> Places {
        Places {
            data: self.place.join("data"),
            stop_log: self.place.join("stop-log"),
            rules: self.place.join("rules.toml"),
            tokens: self.place.join("tokens.toml"),
        }
    }

    /// Copies the database, as a backup does.
    pub fn back_up(&self) -> PathBuf {
        let to = directory("backup").join("data");
        copy(&self.place.join("data"), &to);
        to
    }

    /// Puts a backup in the place of the database. The stop log stays.
    pub fn restore(&self, backup: &Path) {
        std::fs::remove_dir_all(self.place.join("data")).expect("removed");
        copy(backup, &self.place.join("data"));
    }
}

pub fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in from.read_dir().expect("a directory") {
        let entry = entry.expect("an entry");
        std::fs::copy(entry.path(), to.join(entry.file_name())).expect("copied");
    }
}

/// Copies a directory with the directories in it.
pub fn copy_files(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in from.read_dir().expect("a directory") {
        let entry = entry.expect("an entry");
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_files(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).expect("copied");
        }
    }
}

/// What a request gives: the answer, or the status and the fixed name of the reason.
pub type Outcome = Result<Value, (u16, String)>;

/// What ends a server when it is dropped, and its thread.
type Running = (watch::Sender<()>, JoinHandle<Result<(), consent_server::Error>>);

pub struct Server {
    pub files: Files,
    pub url: String,
    pub phones: Phones,
    offset: Arc<AtomicI64>,
    /// How often it makes a checkpoint, from its next start on.
    pub checkpoints: Duration,
    /// How signed numbers are checked.
    pub stir: Option<Stir>,
    /// It listens without TLS, which is faster.
    is_plain: bool,
    clients: BTreeMap<&'static str, Client>,
    running: Option<Running>,
}

impl Server {
    pub fn start(name: &str) -> Self {
        Self::with_rules(name, RULES)
    }

    pub fn with_rules(name: &str, rules: &str) -> Self {
        Self::on(Files::new(name, rules), 0)
    }

    /// A server on these files, whose clock is so many milliseconds ahead.
    pub fn on(files: Files, ahead: i64) -> Self {
        Self::with_stir(files, ahead, None)
    }

    /// A server without TLS, for a test with very many requests.
    pub fn plain(name: &str, rules: &str) -> Self {
        Self::with(Files::new(name, rules), 0, None, true)
    }

    pub fn with_stir(files: Files, ahead: i64, stir: Option<Stir>) -> Self {
        Self::with(files, ahead, stir, false)
    }

    fn with(files: Files, ahead: i64, stir: Option<Stir>, is_plain: bool) -> Self {
        let offset = Arc::new(AtomicI64::new(ahead));
        let mut server = Self {
            files,
            url: String::new(),
            phones: Phones::default(),
            offset,
            checkpoints: Duration::from_secs(600),
            stir,
            is_plain,
            clients: BTreeMap::new(),
            running: None,
        };
        server.run();
        server
    }

    fn clock(&self) -> Clock {
        let offset = Arc::clone(&self.offset);
        Clock::new(move || now(offset.load(SeqCst)))
    }

    fn run(&mut self) {
        let phones = Box::new(self.phones.clone());
        let service =
            Service::open(&self.files.places(), Some(phones), self.clock(), self.stir.clone());
        let service = service.expect("a service");
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let port = listener.local_addr().expect("a port").port();
        let (options, settings, scheme) = if self.is_plain {
            let settings = Settings { allow_http: true, ..Settings::default() };
            (Options::plain_http(), settings, "http")
        } else {
            (Options::https(tls()), settings(), "https")
        };
        self.url = format!("{scheme}://localhost:{port}");
        let (stop, stopped) = watch::channel(());
        let options = options.checkpoints_every(self.checkpoints).until(stopped);
        let thread = std::thread::spawn(move || serve(service, listener, options));
        self.running = Some((stop, thread));
        self.clients = self
            .files
            .tokens
            .iter()
            .map(|(name, token)| {
                (*name, Client::new(&self.url, token, &settings).expect("a client"))
            })
            .collect();
    }

    pub fn stop(&mut self) {
        self.clients.clear();
        if let Some((stop, thread)) = self.running.take() {
            drop(stop);
            thread.join().expect("no panic").expect("a good end");
        }
    }

    /// Stops the server, does something to its files, and starts it again.
    pub fn restart(&mut self, between: impl FnOnce(&Files)) {
        self.stop();
        between(&self.files);
        self.run();
    }

    pub fn advance(&self, ms: i64) {
        self.offset.fetch_add(ms, SeqCst);
    }

    /// Lets more than a week pass, in which the server was silent. If what is stored has an end,
    /// somebody has to confirm the time then.
    pub fn advance_and_confirm(&self, ms: i64) {
        self.advance(ms);
        self.confirm_time();
    }

    pub fn confirm_time(&self) {
        let body = json!({"by": "A. Clerk", "reason": "the clock is right"});
        self.post("staff", "/v1/release", &body).expect("the server opens");
    }

    pub fn now(&self) -> u64 {
        now(self.offset.load(SeqCst))
    }

    /// The time of the server, as the switchboard writes it.
    pub fn time(&self) -> String {
        text(self.now())
    }

    pub fn client(&self, role: &str) -> &Client {
        &self.clients[role]
    }

    pub fn send(&self, role: &str, method: &str, path: &str, body: &Value) -> Outcome {
        self.client(role).request(method, path, body).map_err(|error| match error {
            Error::Refused { status, code, .. } => (status, code),
            other => panic!("{method} {path}: {other}"),
        })
    }

    pub fn post(&self, role: &str, path: &str, body: &Value) -> Outcome {
        self.send(role, "POST", path, body)
    }

    pub fn get(&self, role: &str, path: &str) -> Value {
        self.send(role, "GET", path, &Value::Null).expect(path)
    }

    /// Puts John on file with his mobile number, and lets a month pass.
    pub fn john_is_known(&self) {
        self.put(JOHN, &json!([{"kind": "personal-mobile", "value": JOHNS_NUMBER}]));
        self.advance(30 * DAY);
    }

    pub fn put(&self, person: &str, contacts: &Value) {
        let path = format!("/v1/people/{person}");
        let body = json!({"contacts": contacts});
        self.send("customers", "PUT", &path, &body).expect("a person");
    }

    /// A call with one person and a program. Returns its name.
    pub fn call(&self, taken_for: Option<&str>, number: &str) -> String {
        let person = json!({"kind": "human", "taken_for": taken_for, "number": number});
        self.call_of(&json!([person, {"kind": "machine"}]))
    }

    pub fn call_of(&self, parties: &Value) -> String {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let call_id = format!("a84b4c76e66710-{}@192.0.2.1", COUNT.fetch_add(1, SeqCst));
        let body = json!({"call_ids": [call_id], "parties": parties});
        let answer = self.post("switchboard", "/v1/sessions", &body).expect("a session");
        answer["session"].as_str().expect("a name").to_owned()
    }

    /// Somebody presses 1 or 0. Returns the answer of the server.
    pub fn press(&self, session: &str, party: usize, answers: &Value) -> Outcome {
        self.post(
            "switchboard",
            &format!("/v1/sessions/{session}/evidence"),
            &json!({
                "party": party,
                "answers": answers,
                "by": "key-press",
                "at": self.time(),
                "prompt": {"id": "record-en", "version": 3, "language": "en"},
            }),
        )
    }

    pub fn ask(&self, session: &str, purpose: &str) -> Value {
        self.ask_for(session, purpose, None)
    }

    pub fn ask_for(&self, session: &str, purpose: &str, recipient: Option<&str>) -> Value {
        self.post(
            "recorder",
            "/v1/decisions",
            &json!({
                "purpose": purpose, "session": session, "recipient": recipient, "used_by": "a test",
            }),
        )
        .expect("an answer")
    }

    pub fn is_yes(&self, session: &str, purpose: &str) -> bool {
        self.ask(session, purpose)["allow"].as_bool().expect("yes or no")
    }

    /// The names of the reasons for a no.
    pub fn why(&self, session: &str, purpose: &str) -> Vec<String> {
        why(&self.ask(session, purpose))
    }

    /// Asks John's contact for something. Returns the code that is spoken in the call.
    pub fn confirm(&self, session: &str, body: &Value) -> Result<String, (u16, String)> {
        let path = format!("/v1/sessions/{session}/confirmations");
        let answer = self.post("switchboard", &path, body)?;
        Ok(answer["code"].as_str().expect("a code").to_owned())
    }

    pub fn last_message(&self) -> Message {
        self.phones.0.lock().expect("the messages").last().expect("a message").clone()
    }

    /// The word that only the last message has.
    pub fn word(&self) -> String {
        let text = self.last_message().text;
        let (_, rest) = text.split_once("reply ").expect("a word");
        rest[..4].to_owned()
    }

    /// Somebody sends a text message. Returns what the server made of it.
    pub fn reply(&self, from: &str, text: &str) -> String {
        let body = json!({"channel": "text-message", "from": from, "text": text});
        let answer = self.post("messages", "/v1/replies", &body).expect("an answer");
        answer["result"].as_str().expect("a result").to_owned()
    }

    /// John gets the message and sends back its word and the code of the call.
    pub fn john_confirms(&self, session: &str, body: &Value) {
        let code = self.confirm(session, body).expect("a code");
        let text = format!("{} {code}", self.word());
        assert_eq!(self.reply(JOHNS_NUMBER, &text), "confirmed");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // Not while a test fails: its message is the one that counts.
        if !std::thread::panicking() {
            self.stop();
            let _ = std::fs::remove_dir_all(&self.files.place);
        }
    }
}

pub fn why(answer: &Value) -> Vec<String> {
    let reasons = answer["reasons"].as_array().expect("a no").iter();
    reasons.map(|reason| reason["code"].as_str().expect("a name").to_owned()).collect()
}

/// The request to share this conversation with Acme.
pub fn receipts(server: &Server, kind: &str, value: &str) -> Vec<Value> {
    let body = json!({"call_date": &server.time()[..10], kind: value});
    let found = server.post("staff", "/v1/receipts", &body).expect("an answer");
    found["receipts"].as_array().expect("a list").clone()
}

pub fn share() -> Value {
    json!({"party": 0, "items": [{"purpose": "share", "recipient": "acme"}]})
}

pub fn now(offset: i64) -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or(Duration::ZERO);
    let now = i64::try_from(now.as_millis()).expect("a time");
    u64::try_from(now + offset).expect("a time after 1970")
}

/// A time as RFC 3339 has it.
pub fn text(ms: u64) -> String {
    let time = time::OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000);
    let format = &time::format_description::well_known::Rfc3339;
    time.expect("a time").format(format).expect("a text")
}
