// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: The consent-server contributors
//! The interface over HTTPS.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::convert::Infallible;
use std::net::{IpAddr, TcpListener};
use std::pin::pin;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use http_body_util::{BodyExt as _, Full, LengthLimitError, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::header::{AUTHORIZATION, CACHE_CONTROL, CONTENT_TYPE, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::{TokioIo, TokioTimer};
use rustls::ServerConfig;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{Semaphore, watch};
use tokio_rustls::TlsAcceptor;

use crate::error::Refusal;
use crate::service::{Outcome, Service, named_in};
use crate::tls::{Loaded, Tls, has_ml_kem, notes_of_ends};
use crate::tokens::{Caller, Right};
use crate::{Error, json_error};

/// The most connections at a time. Others wait.
const MAX_CONNECTIONS: u32 = 1024;
/// The most of them from one address over HTTPS. Others are closed at once, so that whoever
/// takes these leaves room for a withdrawal of somebody else.
const MAX_OF_ADDRESS: u32 = 256;
/// The time in which a handshake, the head of a request and its body must arrive.
const READ_TIME: Duration = Duration::from_secs(10);
/// After this time a connection takes no more requests, and gets `END_TIME` for the
/// last answer.
const CONNECTION_TIME: Duration = Duration::from_secs(300);
const END_TIME: Duration = Duration::from_secs(25);
const MAX_HEAD: usize = 16_384;
const MAX_BODY: usize = 65_536;
/// The time between two notices about clients that TLS refused.
const NOTICE_TIME: Duration = Duration::from_secs(60);

type Answer = Response<Full<Bytes>>;

/// The most connections for the metrics at a time. They have places of their own.
const MAX_METRICS_CONNECTIONS: usize = 8;
/// How often the server looks whether a certificate ends soon.
const DAY: Duration = Duration::from_millis(crate::model::DAY_MS);

/// How [`serve`] listens.
#[derive(Debug)]
pub struct Options {
    tls: Option<Tls>,
    metrics: Option<TcpListener>,
    checkpoints: Duration,
    ready: Option<fn()>,
    stop: Option<watch::Receiver<()>>,
}

impl Options {
    /// HTTPS with these certificates.
    #[must_use]
    pub const fn https(tls: Tls) -> Self {
        Self::new(Some(tls))
    }

    /// Plain HTTP on a loopback address, for a proxy with TLS on this machine. **While
    /// the server is down, any local program can take its port and say yes in its
    /// place.**
    #[must_use]
    pub const fn plain_http() -> Self {
        Self::new(None)
    }

    const fn new(tls: Option<Tls>) -> Self {
        let checkpoints = Duration::from_secs(600);
        Self { tls, metrics: None, checkpoints, ready: None, stop: None }
    }

    /// Serves numbers about the server at `/metrics` on `listener`, always over plain HTTP. It has
    /// to listen on a loopback address.
    #[must_use]
    pub fn metrics(mut self, listener: TcpListener) -> Self {
        self.metrics = Some(listener);
        self
    }

    /// Signs how far the journal is so often, 10 minutes without this.
    #[must_use]
    pub const fn checkpoints_every(mut self, time: Duration) -> Self {
        self.checkpoints = time;
        self
    }

    /// Calls `ready` once, when requests are answered and signals are handled.
    #[must_use]
    pub const fn ready(mut self, ready: fn()) -> Self {
        self.ready = Some(ready);
        self
    }

    /// Ends when the sender is dropped, and not only at a signal.
    #[must_use]
    pub fn until(mut self, stop: watch::Receiver<()>) -> Self {
        self.stop = Some(stop);
        self
    }
}

/// Answers requests on `listener` until the process gets SIGINT or SIGTERM. At a
/// SIGHUP it reads the certificates, the rules and the tokens again.
///
/// # Errors
///
/// If a file for TLS is wrong, or if plain HTTP is to be served on an address that is
/// not of this machine.
pub fn serve(service: Service, listener: TcpListener, options: Options) -> Result<(), Error> {
    let network = |error: std::io::Error| Error::new(format!("network: {error}"));
    let Options { tls, metrics, checkpoints, ready, stop } = options;
    let is_open =
        |one: &TcpListener| Ok::<_, Error>(!one.local_addr().map_err(network)?.ip().is_loopback());
    if tls.is_none() && is_open(&listener)? {
        return Err(Error::new("plain HTTP is served on a loopback address only"));
    }
    if let Some(metrics) = &metrics {
        if is_open(metrics)? {
            return Err(Error::new("metrics are served on a loopback address only"));
        }
        metrics.set_nonblocking(true).map_err(network)?;
    }
    let service = Arc::new(service);
    let warn = || {
        for note in notes_of_ends(&service.numbers.ends(), service.now() / 1000) {
            eprintln!("{note}");
        }
    };
    let load = || -> Result<Option<Arc<ServerConfig>>, Error> {
        let Some(tls) = &tls else { return Ok(None) };
        let Loaded { config, notes, ends } = tls.load()?;
        for note in notes {
            eprintln!("consent-server: {note}");
        }
        service.numbers.set_ends(ends);
        warn();
        Ok(Some(config))
    };
    let first = load()?;
    listener.set_nonblocking(true).map_err(network)?;
    let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build();
    let runtime = runtime.map_err(|error| Error::new(format!("threads: {error}")))?;
    let ended = runtime.block_on(async {
        let listener = tokio::net::TcpListener::from_std(listener).map_err(network)?;
        let metrics = metrics.map(tokio::net::TcpListener::from_std).transpose().map_err(network)?;
        let signal = |kind| signal(kind).map_err(|error| Error::new(format!("signals: {error}")));
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut terminate = signal(SignalKind::terminate())?;
        let mut hangup = signal(SignalKind::hangup())?;
        let (new_config, config) = watch::channel(first);
        let (ending, end) = watch::channel(());
        let places = Arc::new(Semaphore::new(MAX_CONNECTIONS as usize));
        let stopped = async {
            match stop {
                Some(mut stop) => while stop.changed().await.is_ok() {},
                None => std::future::pending().await,
            }
        };
        let mut stopped = pin!(stopped);
        let mut tick = tokio::time::interval_at(
            tokio::time::Instant::now() + checkpoints,
            checkpoints.max(Duration::from_millis(1)),
        );
        let mut daily = tokio::time::interval_at(tokio::time::Instant::now() + DAY, DAY);
        if let Some(ready) = ready {
            ready();
        }
        // On the heap, so that it can be dropped with the place that it holds.
        let mut accept = Box::pin(accept(&listener, &service, &config, &places, &end));
        let mut accept_metrics = Box::pin(accept_metrics(metrics, &service, &end));
        loop {
            tokio::select! {
                () = accept.as_mut() => break,
                () = accept_metrics.as_mut() => break,
                _ = daily.tick() => warn(),
                () = stopped.as_mut() => break,
                _ = interrupt.recv() => break,
                _ = terminate.recv() => break,
                _ = hangup.recv() => {
                    match load() {
                        Ok(config) => drop(new_config.send_replace(config)),
                        Err(error) => eprintln!("consent-server: the old certificate stays: {error}"),
                    }
                    if let Err(error) = service.reload() {
                        eprintln!("consent-server: the old rules and tokens stay: {error}");
                    }
                }
                _ = tick.tick() => {
                    let service = Arc::clone(&service);
                    let done = tokio::task::spawn_blocking(move || service.checkpoint()).await;
                    if let Ok(Err(error)) = done {
                        eprintln!("consent-server: {error}");
                    }
                }
            }
        }
        drop((accept, accept_metrics, ending));
        // All places are free when the last connection has ended.
        let _ = tokio::time::timeout(END_TIME, places.acquire_many(MAX_CONNECTIONS)).await;
        Ok(())
    });
    runtime.shutdown_timeout(READ_TIME);
    ended
}

/// How many connections each address has.
type Addresses = Arc<Mutex<HashMap<IpAddr, u32>>>;

/// One connection of an address, until it is dropped.
struct OfAddress {
    addresses: Addresses,
    address: IpAddr,
}

impl OfAddress {
    /// `None` if the address has as many as it can.
    fn new(addresses: &Addresses, address: IpAddr) -> Option<Self> {
        // Whoever has one address of IPv6 has all of its network.
        let address = match address.to_canonical() {
            IpAddr::V6(address) => {
                let network = u128::from(address) & !u128::from(u64::MAX);
                IpAddr::V6(network.into())
            }
            address @ IpAddr::V4(_) => address,
        };
        let mut counts = addresses.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(address).or_default();
        if *count >= MAX_OF_ADDRESS {
            return None;
        }
        *count += 1;
        drop(counts);
        Some(Self { addresses: Arc::clone(addresses), address })
    }
}

impl Drop for OfAddress {
    fn drop(&mut self) {
        let mut counts = self.addresses.lock().unwrap_or_else(PoisonError::into_inner);
        if let Entry::Occupied(mut count) = counts.entry(self.address) {
            *count.get_mut() -= 1;
            if *count.get() == 0 {
                count.remove();
            }
        }
    }
}

async fn accept(
    listener: &tokio::net::TcpListener,
    service: &Arc<Service>,
    config: &watch::Receiver<Option<Arc<ServerConfig>>>,
    places: &Arc<Semaphore>,
    end: &watch::Receiver<()>,
) {
    let start = Instant::now();
    // The second in which a refused client was last written about, plus one.
    let noticed = Arc::new(AtomicU64::new(0));
    let addresses = Addresses::default();
    loop {
        let Ok(place) = Arc::clone(places).acquire_owned().await else { return };
        let Ok((stream, peer)) = listener.accept().await else {
            // Too many open files, or a client that is gone already.
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let (service, end, noticed) = (Arc::clone(service), end.clone(), Arc::clone(&noticed));
        let Some(config) = config.borrow().clone() else {
            // Behind a proxy all of them have its address.
            tokio::spawn(async move {
                let _place = place;
                let answer = move |request| answer(Arc::clone(&service), request);
                connection(answer, stream, end).await;
            });
            continue;
        };
        let Some(of_address) = OfAddress::new(&addresses, peer.ip()) else {
            note(&noticed, start, "an address has too many connections, and more were closed");
            continue;
        };
        tokio::spawn(async move {
            let _places = (place, of_address);
            let hello = TlsAcceptor::from(config).accept(stream);
            match tokio::time::timeout(READ_TIME, hello).await {
                Ok(Ok(stream)) => {
                    let group = stream.get_ref().1.negotiated_key_exchange_group();
                    if !group.is_some_and(|group| has_ml_kem(group.name())) {
                        note(&noticed, start, "a client came with a classical key exchange");
                    }
                    let answer = move |request| answer(Arc::clone(&service), request);
                    connection(answer, stream, end).await;
                }
                Ok(Err(error)) => {
                    note(&noticed, start, &format!("a client was refused by TLS: {error}"));
                }
                Err(_) => {}
            }
        });
    }
}

/// Lets those in that read the numbers, if there is a listener for them.
async fn accept_metrics(
    listener: Option<tokio::net::TcpListener>,
    service: &Arc<Service>,
    end: &watch::Receiver<()>,
) {
    let Some(listener) = listener else { return std::future::pending().await };
    let places = Arc::new(Semaphore::new(MAX_METRICS_CONNECTIONS));
    loop {
        let Ok(place) = Arc::clone(&places).acquire_owned().await else { return };
        let Ok((stream, _)) = listener.accept().await else {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        let (service, end) = (Arc::clone(service), end.clone());
        tokio::spawn(async move {
            let _place = place;
            let answer = move |request: Request<Incoming>| {
                let (head, _) = request.into_parts();
                metrics(Arc::clone(&service), head.method, head.uri)
            };
            connection(answer, stream, end).await;
        });
    }
}

/// The numbers, without a token: only programs on this machine can ask. And whether the process
/// answers, for whatever starts it again if it does not: that waits for nothing, because a server
/// that is busy must not be started again.
async fn metrics(service: Arc<Service>, method: Method, address: Uri) -> Answer {
    let is_get = method == Method::GET;
    let text = match address.path() {
        "/alive" if is_get => "alive\n".to_owned(),
        "/metrics" if is_get => {
            // It waits for the database.
            let text = tokio::task::spawn_blocking(move || service.metrics()).await;
            let Ok(text) = text else {
                let text = "the numbers could not be read";
                return problem(&Refusal::new(500, "failed", text), false);
            };
            text
        }
        _ => {
            let text = "there is only GET /metrics and GET /alive here";
            return problem(&Refusal::new(404, "not-found", text), false);
        }
    };
    let mut answer = Response::new(Full::new(Bytes::from(text)));
    let kind = HeaderValue::from_static("text/plain; version=0.0.4");
    answer.headers_mut().insert(CONTENT_TYPE, kind);
    answer
}

/// Writes about a client, once a minute at most.
fn note(noticed: &AtomicU64, start: Instant, text: &str) {
    let now = start.elapsed().as_secs() + 1;
    let last = noticed.load(Relaxed);
    if (last == 0 || now >= last + NOTICE_TIME.as_secs())
        && noticed.compare_exchange(last, now, Relaxed, Relaxed).is_ok()
    {
        eprintln!("consent-server: {text}");
    }
}

/// Answers the requests of one connection.
async fn connection<A: Future<Output = Answer>>(
    answer: impl Fn(Request<Incoming>) -> A,
    stream: impl AsyncRead + AsyncWrite + Unpin,
    mut end: watch::Receiver<()>,
) {
    let answer = service_fn(|request| {
        let answer = answer(request);
        async move { Ok::<_, Infallible>(answer.await) }
    });
    let connection = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(READ_TIME)
        .max_buf_size(MAX_HEAD)
        .serve_connection(TokioIo::new(stream), answer);
    let mut connection = pin!(connection);
    // An error of the connection is a client that broke HTTP or went away.
    tokio::select! {
        _ = connection.as_mut() => return,
        () = tokio::time::sleep(CONNECTION_TIME) => {}
        _ = end.changed() => {}
    }
    connection.as_mut().graceful_shutdown();
    let _ = tokio::time::timeout(END_TIME, connection).await;
}

fn respond(status: u16, kind: &'static str, body: &Value) -> Answer {
    let mut answer = Response::new(Full::new(Bytes::from(body.to_string())));
    *answer.status_mut() =
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let headers = answer.headers_mut();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    // An answer can be used for as long as it says, and by nobody else.
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    answer
}

/// A problem document of RFC 9457.
fn problem(refusal: &Refusal, is_test: bool) -> Answer {
    let Refusal { status, code, detail, filed } = refusal;
    let title = StatusCode::from_u16(*status).ok().and_then(|status| status.canonical_reason());
    let mut body = json!({"title": title, "status": status, "code": code, "detail": detail});
    for (name, value) in filed.iter().filter_map(Value::as_object).flatten() {
        body[name] = value.clone();
    }
    respond(*status, "application/problem+json", &marked(body, is_test))
}

/// Says in every answer of a server with an emulation that it is one.
fn marked(mut body: Value, is_test: bool) -> Value {
    if is_test {
        body["test"] = true.into();
    }
    body
}

async fn answer(service: Arc<Service>, request: Request<Incoming>) -> Answer {
    let is_test = service.is_test();
    let numbers = Arc::clone(&service.numbers);
    let done = async {
        let token = request
            .headers()
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "))
            .map(ToOwned::to_owned);
        let (head, body) = request.into_parts();
        let body = Limited::new(body, MAX_BODY).collect();
        let body = match tokio::time::timeout(READ_TIME, body).await {
            Ok(Ok(body)) => body.to_bytes(),
            Ok(Err(error)) if error.is::<LengthLimitError>() => {
                return Err(Refusal::new(413, "too-long", "the request is too long"));
            }
            _ => return Err(Refusal::new(400, "no-body", "the request did not arrive whole")),
        };
        // The database and the program that sends messages make a thread wait.
        let work = move || {
            let asked = Asked {
                service: &service,
                method: &head.method,
                query: head.uri.query().unwrap_or_default(),
                body: &body,
                caller: token.and_then(|token| service.caller(&token)),
            };
            let path = head.uri.path();
            #[cfg(feature = "witness")]
            if let Some(witness) = service.witness() {
                let (method, rules) =
                    (head.method.as_str(), || (service.rules(), service.has_end()));
                let now = service.now();
                let all = head.uri.path_and_query().map_or(path, |all| all.as_str());
                return witness.around(method, all, &body, now, rules, || asked.outcome(path));
            }
            asked.outcome(path)
        };
        tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| {
            Err(Refusal::new(500, "failed", "the server could not finish this request"))
        })
    };
    match done.await {
        Ok(value) => respond(200, "application/json", &marked(value, is_test)),
        Err(refusal) => {
            numbers.refuse(refusal.code);
            problem(&refusal, is_test)
        }
    }
}

fn number(text: &str) -> Result<usize, Refusal> {
    text.parse().map_err(|_| Refusal::new(404, "unknown-party", "a party has a number"))
}

struct Asked<'a> {
    service: &'a Service,
    method: &'a Method,
    query: &'a str,
    body: &'a [u8],
    caller: Option<Caller>,
}

impl Asked<'_> {
    /// The caller, if the token has this right.
    fn by(&self, right: Right) -> Result<&Caller, Refusal> {
        let Some(caller) = &self.caller else {
            return Err(Refusal::new(
                401,
                "no-token",
                "the request has no token, or one that this server does not know",
            ));
        };
        if caller.may(right) {
            Ok(caller)
        } else {
            Err(Refusal::new(
                403,
                "no-right",
                format!("the token does not have the right {right:?}"),
            ))
        }
    }

    /// The body. A name that is not known is refused, so nobody can state a level.
    fn read<T: DeserializeOwned>(&self) -> Result<T, Refusal> {
        serde_json::from_slice(self.body).map_err(|error| {
            Refusal::new(400, "bad-request", json_error::problem_in(&error, self.body))
        })
    }

    fn parameter(&self, name: &str) -> Option<&str> {
        let mut pairs = self.query.split('&').filter_map(|pair| pair.split_once('='));
        pairs.find(|(key, _)| *key == name).map(|(_, value)| value)
    }

    fn outcome(&self, path: &str) -> Outcome {
        self.route(path).map_err(|refusal| self.or_closed(path, refusal))
    }

    /// A closed server cannot say that a call, a line or a reference is not there: it can have begun since
    /// the backup. Whoever takes something back has to know that it was not kept. A question gets no yes
    /// by either answer.
    fn or_closed(&self, path: &str, refusal: Refusal) -> Refusal {
        let is_unknown = matches!(
            refusal.code,
            "unknown-session"
                | "unknown-party"
                | "unknown-reference"
                | "unknown-dispute"
                | "unknown-objection"
        );
        let is_question = path.starts_with("/v1/decisions") || path.ends_with("/agreed");
        if !is_unknown || is_question || self.method != Method::POST || !self.service.is_closed() {
            return refusal;
        }
        let text = "the server is closed, and lacks what came since its backup. Nothing of this request \
                    was kept: send it again after the release";
        Refusal::new(503, "not-ready", text)
    }

    #[expect(clippy::too_many_lines, reason = "one arm for each address")]
    fn route(&self, path: &str) -> Outcome {
        let service = self.service;
        let parts: Vec<_> = path.trim_start_matches('/').split('/').collect();
        let (get, post) = (self.method == Method::GET, self.method == Method::POST);
        if self.caller.is_some() {
            for id in &named_in(&parts, self.body) {
                service.name_session(id);
            }
        }
        match parts[..] {
            ["health"] if get => Ok(service.health()),
            ["ready"] if get => service.ready(),
            ["v1", "keys"] if get => Ok(service.keys()),

            ["v1", "sessions"] if post => {
                let caller = self.by(Right::Evidence)?;
                service.new_session(&caller.name, &self.read()?)
            }
            ["v1", "sessions", id, "parties"] if post => {
                self.by(Right::Evidence)?;
                service.join(id, &self.read()?)
            }
            ["v1", "sessions", id, "parties", place] if post => {
                self.by(Right::Evidence)?;
                service.change_party(id, number(place)?, &self.read()?)
            }
            ["v1", "sessions", id, "parties", place, "left"] if post => {
                self.by(Right::Evidence)?;
                let new = (!self.body.is_empty()).then(|| self.read());
                service.leave(id, number(place)?, new)
            }
            ["v1", "sessions", id, "evidence"] if post => {
                self.by(Right::Evidence)?;
                service.answers(id, &self.read()?)
            }
            ["v1", "sessions", id, "signed-number"] if post => {
                self.by(Right::Evidence)?;
                service.signed_number(id, &self.read()?)
            }
            ["v1", "sessions", id, "confirmations"] if post => {
                self.by(Right::Evidence)?;
                service.confirm(id, &self.read()?)
            }
            ["v1", "sessions", id, "confirmations", confirmation] if get => {
                self.by(Right::Evidence)?;
                service.confirmation(id, confirmation)
            }
            ["v1", "sessions", id, "end"] if post => {
                self.by(Right::Evidence)?;
                service.end_session(id)
            }
            ["v1", "replies"] if post => {
                self.by(Right::Reply)?;
                service.reply(&self.read()?)
            }

            ["v1", "decisions"] if post => {
                let caller = self.by(Right::Ask)?;
                let answer = service.ask(&caller.name, &self.read()?);
                answer.inspect(|answer| service.numbers.count(answer))
            }
            ["v1", "decisions", id, "renew"] if post => {
                self.by(Right::Ask)?;
                let answer = service.renew(id, &self.read()?);
                answer.inspect(|answer| service.numbers.count(answer))
            }
            ["v1", "decisions", id, "end"] if post => {
                self.by(Right::Ask)?;
                service.end_decision(id)
            }
            ["v1", "sessions", id, "agreed"] if post => {
                self.by(Right::Record)?;
                service.agreed(id, &self.read()?)
            }
            ["v1", "recordings"] if get => {
                self.by(Right::Record)?;
                service.recordings(self.parameter("recorder").unwrap_or_default())
            }
            ["v1", "recordings", "changes"] if get => {
                let caller = self.by(Right::Record)?;
                let recorder = self.parameter("recorder").unwrap_or_default();
                service.changes(caller, recorder, self.parameter("after"))
            }
            ["v1", "recordings", id, "done"] if post => {
                let caller = self.by(Right::Record)?;
                service.recording_done(Some(caller), id, &self.read()?)
            }
            ["v1", "recordings", id, "looked-at"] if post => {
                self.by(Right::Resolve)?;
                service.recording_done(None, id, &self.read()?)
            }

            ["v1", "sessions", id, "hold"] if post => {
                self.by(Right::Resolve)?;
                service.hold(id, &self.read()?)
            }
            ["v1", "sessions", id, "delete"] if post => {
                self.by(Right::Resolve)?;
                service.delete_call(id, &self.read()?)
            }
            ["v1", "sessions", id, "hold", "end"] if post => {
                self.by(Right::Resolve)?;
                service.end_hold(id, &self.read()?)
            }
            ["v1", "receipts"] if post => {
                self.by(Right::Audit)?;
                service.receipts(&self.read()?)
            }

            ["v1", "withdrawals"] if post => {
                let caller = self.by(Right::Stop)?;
                service.withdraw(&caller.name, &self.read()?)
            }
            ["v1", "disputes"] if post => {
                self.by(Right::Stop)?;
                service.dispute(&self.read()?)
            }
            ["v1", "holds"] if get => {
                self.by(Right::Audit)?;
                service.holds()
            }
            ["v1", "disputes", id] if get => {
                self.by(Right::Audit)?;
                service.dispute_details(id)
            }
            ["v1", "disputes", id, "close"] if post => {
                self.by(Right::Resolve)?;
                service.close_dispute(id, &self.read()?)
            }
            ["v1", "objections"] if post => {
                let caller = self.by(Right::Stop)?;
                service.object(&caller.name, &self.read()?)
            }
            ["v1", "objections", id] if get => {
                self.by(Right::Audit)?;
                service.objection(id)
            }
            ["v1", "objections", id, "overrule"] if post => {
                self.by(Right::Resolve)?;
                service.overrule(id, &self.read()?)
            }
            ["v1", "release"] if post => {
                self.by(Right::Resolve)?;
                service.release(&self.read()?)
            }

            ["v1", "people", id] if self.method == Method::PUT => {
                self.by(Right::Contacts)?;
                service.put_person(id, &self.read()?)
            }
            ["v1", "people", id] if self.method == Method::DELETE => {
                self.by(Right::Contacts)?;
                service.erase(id, self.parameter("keep") == Some("entries"))
            }

            ["v1", "journal"] if get => {
                self.by(Right::Audit)?;
                let from = self.parameter("from").map_or(Ok(1), str::parse);
                let wrong = |_| Refusal::new(400, "bad-request", "from: it is a number");
                service.journal(from.map_err(wrong)?)
            }
            ["v1", "records", handle, "decisions"] if get => {
                self.by(Right::Audit)?;
                service.relied_on(handle)
            }
            _ => Err(Refusal::new(404, "not-found", "there is no such address and method")),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::task::{Context, Poll, Waker};

    use super::*;
    use crate::{Clock, Places, SigningAlgorithm, create_token, init};

    /// So a server whose database is busy is not started again.
    #[test]
    fn whether_the_server_is_alive_waits_for_nothing() {
        let place = std::env::temp_dir().join(format!("consent-alive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&place).expect("a directory");
        let [data, stop_log, rules, tokens] =
            ["data", "stop-log", "rules.toml", "tokens.toml"].map(|name| place.join(name));
        init(&data, &stop_log, SigningAlgorithm::MlDsa65).expect("the directories");
        let text = "version = 1\n[purpose.record]\nabout = 'participant'\n";
        std::fs::write(&rules, text).expect("the rules");
        create_token(&tokens, "x", &[Right::Ask], false, None).expect("a token");
        let places = Places { data, stop_log, rules, tokens };
        let service = Service::open(&places, None, Clock::default(), None).expect("a service");
        let address = Uri::from_static("/alive");
        let answer = pin!(metrics(Arc::new(service), Method::GET, address));
        // Whatever waits is not done the first time.
        let answer = answer.poll(&mut Context::from_waker(Waker::noop()));
        assert!(matches!(answer, Poll::Ready(answer) if answer.status() == 200));
        std::fs::remove_dir_all(&place).expect("removed");
    }
}
