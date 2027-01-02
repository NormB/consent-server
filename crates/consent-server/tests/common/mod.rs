// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! A server for a test: over HTTPS, with a clock that the test moves and contacts whose
//! messages the test reads.
#![allow(dead_code, reason = "each test file uses a part of it")]

pub mod contract;
pub mod cut;

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, Permissions};
use std::io::{Read as _, Seek as _, Write as _};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering::SeqCst};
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
pub const ROLES: [(&str, &[Right]); 8] = [
    ("switchboard", &[Right::Evidence, Right::Stop]),
    ("messages", &[Right::Reply]),
    ("recorder", &[Right::Ask, Right::Record]),
    ("asker", &[Right::Ask]),
    ("files", &[Right::Record]),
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
            let recorder = (*name == "files").then_some("relay-1");
            (*name, create_token(&path, name, rights, false, recorder).expect("a token"))
        };
        let tokens = ROLES.iter().map(token).collect();
        Self { place, tokens }
    }

    /// The files that an earlier version made, with tokens of this one. If they have the list of what
    /// was said to that one, the witness goes on with it.
    pub fn made_by(name: &str, version: &str) -> Self {
        let made =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/made-by-".to_owned() + version);
        let rules = std::fs::read_to_string(made.join("rules.toml")).expect("the rules");
        let files = Self::new(name, &rules);
        // Only the content: the modes are those of the files that are there.
        let put = |from: &str, to: &str| {
            let content = std::fs::read(made.join(from)).expect(from);
            std::fs::write(files.place.join(to), content).expect(to);
        };
        put("data/consent.sqlite", "data/consent.sqlite");
        put("data/store-key", "data/store-key");
        put("data/signing-public-key", "data/signing-public-key.pem");
        for path in ["stops.log", "position", "checkpoints.log"] {
            put(&format!("stop-log/{path}"), &format!("stop-log/{path}"));
        }
        // Before 0.4 there was no such file.
        std::fs::remove_file(files.place.join("stop-log/repeated.log")).expect("removed");
        let key = std::fs::read_to_string(made.join("data/signing-key")).expect("the key");
        let line = |word: &str| format!("-----{word} {} KEY-----", "PRIVATE");
        let key = format!("{}\n{key}{}\n", line("BEGIN"), line("END"));
        std::fs::write(files.place.join("data/signing-key.pem"), key).expect("the key");
        if made.join("witness").exists() {
            put("witness", "witness");
        }
        files
    }

    pub fn places(&self) -> Places {
        Places {
            data: self.place.join("data"),
            stop_log: self.place.join("stop-log"),
            rules: self.place.join("rules.toml"),
            tokens: self.place.join("tokens.toml"),
        }
    }

    /// The server as an operator starts it, on a free port.
    pub fn serve_with(&self, program: &str) -> Command {
        let (places, tls) = (self.places(), certificates());
        let mut command = Command::new(program);
        command
            .args(["serve", "--listen", "127.0.0.1:0", "--allow-stop-log-on-same-volume"])
            .arg("--data")
            .arg(places.data)
            .arg("--stop-log")
            .arg(places.stop_log)
            .arg("--rules")
            .arg(places.rules)
            .arg("--tokens")
            .arg(places.tokens)
            .arg("--tls-cert")
            .arg(tls.join("cert.pem"))
            .arg("--tls-key")
            .arg(tls.join("key.pem"))
            .env("CONSENT_SERVER_TEST_WITNESS", self.place.join("witness"));
        command
    }

    /// Copies the database, as a backup does.
    pub fn back_up(&self) -> PathBuf {
        let to = directory("backup").join("data");
        copy(&self.place.join("data"), &to);
        self.tell_witness(&json!({"copy": to}));
        to
    }

    /// Puts a backup in the place of the database. The stop log stays.
    pub fn restore(&self, backup: &Path) {
        std::fs::remove_dir_all(self.place.join("data")).expect("removed");
        copy(backup, &self.place.join("data"));
        self.tell_witness(&json!({"restore": backup}));
    }

    /// Its list is of what was said. What a test does with the files is not in it by itself.
    pub fn tell_witness(&self, what: &Value) {
        let list = OpenOptions::new().create(true).append(true).open(self.place.join("witness"));
        writeln!(list.expect("the list"), "{what}").expect("written");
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
    /// Where its numbers are.
    metrics: SocketAddr,
    pub phones: Phones,
    time: Arc<Time>,
    /// How often it makes a checkpoint, from its next start on.
    pub checkpoints: Duration,
    /// How signed numbers are checked.
    pub stir: Option<Stir>,
    /// It listens without TLS, which is faster.
    is_plain: bool,
    /// Its list, which a test can have removed when it ends.
    list: File,
    clients: BTreeMap<&'static str, Client>,
    running: Option<Running>,
    /// The next request that is no question is kept back instead of sent.
    pub is_slow: AtomicBool,
    pub held: Mutex<Vec<Sent>>,
    /// How many requests there were when somebody last waited after a no.
    waited: AtomicUsize,
    /// How many were sent.
    sent: AtomicUsize,
    /// Cuts each request off, and looks at what is there when it comes again.
    pub cuts: Option<Mutex<cut::Cuts>>,
    /// One of the servers that do that. Its list begins in the middle, so nothing judges it.
    is_beside: bool,
}

/// The time of a server.
struct Time {
    /// How far it is ahead of the time of this machine, or the time itself.
    offset: AtomicI64,
    /// It goes on only with each request, so that the same requests always come at the same times.
    is_own: bool,
}

impl Time {
    fn now(&self) -> u64 {
        let offset = self.offset.load(SeqCst);
        if self.is_own { u64::try_from(offset).expect("a time after 1970") } else { now(offset) }
    }

    /// The next request comes up to three milliseconds later, and some come in the same one.
    fn next(&self, count: usize) {
        if self.is_own {
            self.offset.fetch_add([1, 0, 2, 1, 3][count % 5], SeqCst);
        }
    }
}

/// A request: how, where, and with what text.
#[derive(Debug, Clone)]
pub struct Sent {
    pub method: String,
    pub path: String,
    pub body: String,
}

impl Sent {
    /// Whether it can be a no.
    pub fn may_stop(&self) -> bool {
        match self.path.as_str() {
            "/v1/withdrawals" | "/v1/disputes" | "/v1/replies" => true,
            path => path.ends_with("/evidence") && self.body.contains("false"),
        }
    }

    /// Whose token can send it.
    pub fn role(&self) -> &'static str {
        match self.path.trim_start_matches("/v1/").split('/').collect::<Vec<_>>()[..] {
            ["people", ..] => "customers",
            ["replies"] => "messages",
            ["withdrawals" | "objections" | "disputes"] => "website",
            ["sessions", _, "hold", ..] | ["disputes", ..] | ["release"] => "staff",
            _ => "switchboard",
        }
    }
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
        Self::with(Files::new(name, rules), Time { offset: 0.into(), is_own: false }, None, true)
    }

    /// The same on these files, whose clock is so many milliseconds ahead.
    pub fn plain_on(files: Files, ahead: i64) -> Self {
        Self::with(files, Time { offset: ahead.into(), is_own: false }, None, true)
    }

    /// The same with a time of its own, which begins with this one.
    pub fn plain_at(files: Files, begin: i64) -> Self {
        Self::with(files, Time { offset: begin.into(), is_own: true }, None, true)
    }

    pub fn with_stir(files: Files, ahead: i64, stir: Option<Stir>) -> Self {
        Self::with(files, Time { offset: ahead.into(), is_own: false }, stir, false)
    }

    fn with(files: Files, time: Time, stir: Option<Stir>, is_plain: bool) -> Self {
        let depth = std::env::var("CONSENT_CUT").ok().and_then(|depth| depth.parse().ok());
        let mut server = Self::made(files, time, stir, is_plain);
        server.cuts = depth.map(cut::Cuts::from_so_many);
        server.run();
        server
    }

    /// A server that does a request of another one again.
    fn beside(files: Files, time: Time, stir: Option<Stir>, is_plain: bool) -> Self {
        let mut server = Self::made(files, time, stir, is_plain);
        server.is_beside = true;
        server.run();
        server
    }

    fn made(files: Files, time: Time, stir: Option<Stir>, is_plain: bool) -> Self {
        let list = files.place.join("witness");
        let list = OpenOptions::new().create(true).append(true).read(true).open(list);
        let list = list.expect("the list of the witness");
        Self {
            files,
            url: String::new(),
            metrics: (Ipv4Addr::LOCALHOST, 0).into(),
            phones: Phones::default(),
            time: Arc::new(time),
            checkpoints: Duration::from_secs(600),
            stir,
            is_plain,
            list,
            clients: BTreeMap::new(),
            running: None,
            is_slow: AtomicBool::new(false),
            held: Mutex::default(),
            waited: AtomicUsize::new(0),
            sent: AtomicUsize::new(0),
            cuts: None,
            is_beside: false,
        }
    }

    fn clock(&self) -> Clock {
        let time = Arc::clone(&self.time);
        Clock::new(move || time.now())
    }

    fn run(&mut self) {
        let phones = Box::new(self.phones.clone());
        let service =
            Service::open(&self.files.places(), Some(phones), self.clock(), self.stir.clone());
        let service = service.expect("a service");
        // Whether it takes noes only, and why: from then on they are in no stop log.
        self.files.tell_witness(&json!({"start": service.closed().unwrap_or_default()}));
        // For whoever deletes files. A test gives it in a file.
        let service = match std::fs::read_to_string(self.files.place.join("server-name")) {
            Ok(name) => service.with_name(name).expect("a good name"),
            Err(_) => service,
        };
        // Before each yes it reads all that was said again.
        let service = if self.is_beside {
            service
        } else {
            service.with_witness(self.files.place.join("witness"))
        };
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
        let metrics = TcpListener::bind("127.0.0.1:0").expect("a port");
        self.metrics = metrics.local_addr().expect("a port");
        let options = options.checkpoints_every(self.checkpoints).until(stopped).metrics(metrics);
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
        // To a program an alarm is an error, and that is a no. A test must not take it for one.
        let mut said = String::new();
        self.list.rewind().expect("the start");
        self.list.read_to_string(&mut said).expect("the list");
        let alarm = said.lines().find(|line| line.starts_with(r#"{"alarm""#));
        assert!(alarm.is_none() || std::thread::panicking(), "a no was lost: {alarm:?}");
    }

    /// Stops the server, does something to its files, and starts it again.
    pub fn restart(&mut self, between: impl FnOnce(&Files)) {
        self.stop();
        between(&self.files);
        self.run();
    }

    pub fn advance(&self, ms: i64) {
        self.time.offset.fetch_add(ms, SeqCst);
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

    /// Opens a server whose stop log is not good. `database` is what this one is.
    pub fn release(&self, database: &str) -> Value {
        let body = json!({"by": "A. Clerk", "reason": "the disk broke", "database": database});
        self.open(&body).expect("the server opens").0
    }

    /// Staff send a release, and the numbers of the two stories if the server says some. Returns the
    /// answer with these numbers.
    pub fn open(&self, body: &Value) -> Result<(Value, Value), (u16, String)> {
        let refused = match self.post("staff", "/v1/release", body) {
            Ok(answer) => return Ok((answer, Value::Null)),
            Err(refused) => refused,
        };
        if refused != (409, "two-stories".to_owned()) {
            return Err(refused);
        }
        let mut body = body.clone();
        let (_, answer) = self.post_text("staff", "/v1/release", &body.to_string());
        body["two_stories"] = answer["two_stories"].clone();
        let answer = self.post("staff", "/v1/release", &body)?;
        Ok((answer, body["two_stories"].take()))
    }

    pub fn now(&self) -> u64 {
        self.time.now()
    }

    /// The time of the server, as the switchboard writes it.
    pub fn time(&self) -> String {
        text(self.now())
    }

    /// Whoever says yes takes their time.
    pub fn wait_before(&self, answers: &Value) {
        if answers.as_object().is_some_and(|all| all.values().any(|one| *one == true)) {
            self.wait_after_stop();
        }
    }

    /// If somebody has said no a moment ago in another call, a yes needs more than 20 seconds.
    pub fn wait_after_stop(&self) {
        let heard = self.heard();
        let last = &heard[self.waited.swap(heard.len(), SeqCst).min(heard.len())..];
        if last.iter().any(|(sent, _)| sent.may_stop()) {
            self.advance(21 * SECOND);
        }
    }

    pub fn client(&self, role: &str) -> &Client {
        &self.clients[role]
    }

    pub fn send(&self, role: &str, method: &str, path: &str, body: &Value) -> Outcome {
        if method != "GET" && self.is_slow.swap(false, SeqCst) {
            let (method, path, body) = (method.to_owned(), path.to_owned(), body.to_string());
            self.held.lock().expect("the requests").push(Sent { method, path, body });
            return Err((0, "held".to_owned()));
        }
        self.time.next(self.sent.fetch_add(1, SeqCst));
        let sent = self.count_messages();
        let is_question = method == "GET" || path == "/v1/decisions" || path.ends_with("/agreed");
        let cuts = self.cuts.as_ref().filter(|_| !is_question && path != "/v1/release");
        let mut cuts = cuts.map(|cuts| cuts.lock().expect("the cuts"));
        if let Some(cuts) = &mut cuts {
            cuts.before(&self.files);
        }
        let answer = self.client(role).request(method, path, body);
        if let Some(mut cuts) = cuts {
            cuts.after(self, cut::Request { role, method, path, body });
        }
        self.tell_of_messages(sent);
        let compared = match &answer {
            Ok(good) => contract::compare((method, path, body), (200, good)),
            Err(Error::Refused { status, code, detail, filed, .. }) if code != "no-was-lost" => {
                let mut problem = filed.clone().unwrap_or_else(|| json!({}));
                (problem["title"], problem["status"]) = (Value::Null, (*status).into());
                (problem["code"], problem["detail"]) =
                    (code.as_str().into(), detail.as_str().into());
                contract::compare((method, path, body), (*status, &problem))
            }
            Err(_) => Ok(()),
        };
        if let Err(why) = compared {
            panic!("contract/openapi.json: {why}");
        }
        answer.map_err(|error| match error {
            Error::Refused { code, detail, .. } if code == "no-was-lost" => panic!("{detail}"),
            Error::Refused { status, code, .. } => (status, code),
            other => panic!("{method} {path}: {other}"),
        })
    }

    pub fn post(&self, role: &str, path: &str, body: &Value) -> Outcome {
        self.send(role, "POST", path, body)
    }

    /// Sends a text as it is to a server without TLS: no program writes a member twice.
    pub fn post_text(&self, role: &str, path: &str, body: &str) -> (u16, Value) {
        self.send_text(role, "POST", path, body)
    }

    pub fn send_text(&self, role: &str, method: &str, path: &str, body: &str) -> (u16, Value) {
        self.time.next(self.sent.fetch_add(1, SeqCst));
        let sent = self.count_messages();
        let address = self.url.trim_start_matches("http://");
        let mut stream = TcpStream::connect(address).expect("a connection");
        let (token, length) = (&self.files.tokens[role], body.len());
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nContent-Length: {length}\r\n\
             Connection: close\r\n\r\n{body}"
        )
        .expect("sent");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("an answer");
        let (head, body) = answer.split_once("\r\n\r\n").expect("a head");
        let status = head.split(' ').nth(1).and_then(|status| status.parse().ok());
        self.tell_of_messages(sent);
        (status.expect("a status"), serde_json::from_str(body).unwrap_or_default())
    }

    /// The requests that the server got, each with its answer.
    pub fn heard(&self) -> Vec<(Sent, Value)> {
        let list = std::fs::read_to_string(self.files.place.join("witness")).expect("the list");
        let mut heard: Vec<(Sent, Value)> = Vec::new();
        for line in list.lines() {
            let line: Value = serde_json::from_str(line).expect("a line");
            let word = |name: &str| line[name].as_str().unwrap_or_default().to_owned();
            if line["method"].is_string() {
                let sent = Sent { method: word("method"), path: word("path"), body: word("body") };
                heard.push((sent, Value::Null));
            } else if let Some((_, answer)) = heard.last_mut().filter(|_| !line["status"].is_null())
            {
                *answer = line;
            }
        }
        heard
    }

    /// Why no answer can be yes, if that is so.
    pub fn not_ready(&self) -> Option<String> {
        self.time.next(self.sent.fetch_add(1, SeqCst));
        match self.client("recorder").request("GET", "/ready", &Value::Null) {
            Ok(answer) => {
                assert_eq!(answer["ready"], true);
                None
            }
            Err(Error::Refused { status, code, detail, filed, .. }) => {
                assert!(detail.starts_with("every answer is no"), "{detail}");
                let filed = filed.expect("the state");
                assert_eq!(
                    (status, code.as_str(), &filed["ready"]),
                    (503, "not-ready", &json!(false))
                );
                Some(filed["reason"].as_str().expect("a reason").to_owned())
            }
            Err(other) => panic!("{other}"),
        }
    }

    /// Whether an answer can be yes.
    pub fn is_ready(&self) -> bool {
        self.not_ready().is_none()
    }

    /// The numbers for the operator.
    pub fn metrics(&self) -> String {
        self.ask_metrics("/metrics")
    }

    /// An answer at the address of the numbers.
    pub fn ask_metrics(&self, path: &str) -> String {
        let mut stream = TcpStream::connect(self.metrics).expect("a connection");
        let request = format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
        stream.write_all(request.as_bytes()).expect("sent");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("an answer");
        assert!(answer.starts_with("HTTP/1.1 200 "), "{answer}");
        answer.split_once("\r\n\r\n").expect("a head").1.to_owned()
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
        self.wait_before(answers);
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

    /// The witness hears which numbers got a message since there were so many.
    fn tell_of_messages(&self, sent: usize) {
        for message in self.phones.0.lock().expect("the messages").iter().skip(sent) {
            self.files.tell_witness(&json!({"message": message.contact}));
        }
    }

    pub fn count_messages(&self) -> usize {
        self.phones.0.lock().expect("the messages").len()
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
        self.wait_after_stop();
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

/// The other way round.
pub fn ms(value: &Value) -> u64 {
    let format = &time::format_description::well_known::Rfc3339;
    let time = time::OffsetDateTime::parse(value.as_str().expect("a text"), format);
    u64::try_from(time.expect("a time").unix_timestamp_nanos() / 1_000_000).expect("a time")
}
