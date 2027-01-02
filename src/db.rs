//! The connection to a database.
use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};

use axum::{
    body::{Body, Bytes},
    http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, mpsc},
    time::timeout,
};

use crate::{config::Database, query::SECONDS, ssh};

/// The longest answer passed on to a page.
pub const ANSWER: usize = 32 << 20;
/// The longest answer read here: errors, the version, the name of a point in time.
const SMALL: usize = 256 << 10;
/// Requests of people to one database at the same time; more wait for their turn.
const AT_ONCE: usize = 64;
/// And of one account: nobody takes all the places.
const OF_ONE: usize = 16;
/// Requests of this program itself, for alerts and log files. They never wait for people.
const AT_WORK: usize = 8;
/// So long one waits for a turn: longer than a search may take.
const WAIT: Duration = Duration::from_secs(30);
/// A page that takes nothing of an answer for so long does not get the rest.
const STALLED: Duration = Duration::from_secs(20);

#[derive(Clone)]
pub struct Db {
    pub name: String,
    /// What it was made of.
    pub of: Arc<Database>,
    way: Arc<Way>,
    /// The user of the config file: everyone reads as this one.
    pub fixed: Option<HeaderValue>,
    turns: Arc<Turns>,
    pub door: Arc<Door>,
    /// Asked by this program itself, and not by people.
    working: bool,
    /// Things in it may be changed, and not only read.
    pub manage: bool,
    /// So long it has to begin with its answer.
    within: Option<Duration>,
    /// Why it cannot be reached is written in the log and not told on the page: the names of servers and of accounts on them
    /// are no matter of everyone who opens it. What was written last is not written again.
    quiet: Option<Arc<Mutex<String>>>,
}

enum Way {
    Straight(Arc<Client>),
    /// The client is a new one for each tunnel, whose end is in another place each time.
    Through(Box<(Settings, ssh::Way<Client>)>),
}

struct Client {
    http: reqwest::Client,
    url: String,
}

/// A client, and the tunnel it needs for as long as an answer comes.
#[derive(Clone)]
struct Line {
    client: Arc<Client>,
    tunnel: Option<Arc<ssh::Tunnel>>,
}

/// What an answer holds on to until it is passed on.
type Held = (Turn, Line);

#[derive(Clone)]
struct Settings {
    url: reqwest::Url,
    certs: Option<Vec<reqwest::Certificate>>,
}

impl Settings {
    /// The address and the certificate stay those of the database, also when the connection is made to a tunnel.
    fn client(&self, tunnel: Option<&ssh::End>) -> Result<Client, String> {
        let mut http = reqwest::Client::builder()
            // (a redirect or a proxy would take the password to another address)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(4)
            .tcp_nodelay(true);
        if let Some(certs) = &self.certs {
            http = http.tls_certs_only(certs.clone());
        }
        #[cfg_attr(unix, allow(unused_mut))]
        let mut url = self.url.clone();
        #[cfg(unix)]
        if let Some(at) = tunnel {
            http = http.unix_socket(at.socket.as_path());
        }
        #[cfg(not(unix))]
        if let Some(ssh::End { port: at }) = tunnel {
            match url.domain().map(String::from) {
                Some(name) => http = http.resolve(&name, *at),
                None => url.set_ip_host(at.ip()).expect("it has a host"),
            }
            url.set_port(Some(at.port())).expect("it has a host");
        }
        let url = url.as_str().trim_end_matches('/').to_string();
        let http = http.build().map_err(|e| why(&e))?;
        Ok(Client { http, url })
    }
}

struct Turns {
    people: Arc<Semaphore>,
    work: Arc<Semaphore>,
    /// Of each account that is asking something now.
    each: Mutex<HashMap<HeaderValue, Weak<Semaphore>>>,
}

/// A place among the requests of a database, until the answer is passed on.
type Turn = (Option<OwnedSemaphorePermit>, OwnedSemaphorePermit);

impl Turns {
    fn new() -> Self {
        Self {
            people: Arc::new(Semaphore::new(AT_ONCE)),
            work: Arc::new(Semaphore::new(AT_WORK)),
            each: Mutex::default(),
        }
    }

    /// The places of one account.
    fn of(&self, auth: &HeaderValue) -> Arc<Semaphore> {
        let mut each = self.each.lock().unwrap();
        if let Some(one) = each.get(auth).and_then(Weak::upgrade) {
            return one;
        }
        each.retain(|_, one| one.strong_count() > 0);
        let one = Arc::new(Semaphore::new(OF_ONE));
        each.insert(auth.clone(), Arc::downgrade(&one));
        one
    }

    /// None when it took too long.
    async fn next(&self, auth: Option<&HeaderValue>, working: bool) -> Option<Turn> {
        let take = async |s: Arc<Semaphore>| s.acquire_owned().await.expect("never closed");
        let both = async {
            if working {
                return (None, take(self.work.clone()).await);
            }
            let mine = match auth {
                Some(auth) => Some(take(self.of(auth)).await),
                None => None,
            };
            (mine, take(self.people.clone()).await)
        };
        timeout(WAIT, both).await.ok()
    }
}

#[derive(Debug)]
pub struct Error {
    pub status: StatusCode,
    pub message: String,
}

impl Error {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (self.status, axum::Json(json!({"error": self.message}))).into_response()
    }
}

pub fn basic(user: &str, password: &str) -> Result<HeaderValue, String> {
    secret(format!("Basic {}", BASE64.encode(format!("{user}:{password}"))))
}

/// An API key as the database gives it out: the encoded form, or `id:key`.
pub fn api_key(key: &str) -> Result<HeaderValue, String> {
    let key = key.trim();
    secret(format!(
        "ApiKey {}",
        if key.contains(':') {
            BASE64.encode(key)
        } else {
            key.to_string()
        }
    ))
}

/// Whose login this is, for the log: the name of the user, or the number of the key.
pub fn who(auth: Option<&HeaderValue>) -> String {
    let Some(text) = auth.and_then(|a| a.to_str().ok()) else {
        return "someone who did not sign in".into();
    };
    let (kind, code) = text.split_once(' ').unwrap_or_default();
    let code = BASE64.decode(code).unwrap_or_default();
    let code = String::from_utf8_lossy(&code);
    let name: String = code.split(':').next().unwrap_or_default().chars().take(100).collect();
    format!("{} {name:?}", if kind == "Basic" { "user" } else { "key" })
}

fn secret(text: String) -> Result<HeaderValue, String> {
    let mut v = HeaderValue::from_str(&text).map_err(|_| "This is no API key".to_string())?;
    v.set_sensitive(true);
    Ok(v)
}

pub fn parsed(answer: &[u8]) -> Result<Value, Error> {
    serde_json::from_slice(answer)
        .map_err(|_| Error::new(StatusCode::BAD_GATEWAY, "The answer of the database is no JSON"))
}

/// So many passwords are checked at the same time in one database, and so many of people who were signed in before.
pub struct Door {
    pub any: Semaphore,
    pub known: Semaphore,
}

impl Db {
    pub fn new(d: &Database) -> Result<Self, String> {
        Self::open(d).map_err(|e| format!("{}: {e}", d.name))
    }

    fn open(d: &Database) -> Result<Self, String> {
        let read = |p: &std::path::Path| fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
        let mut certs = None;
        if let Some(path) = &d.ca_cert {
            let pem = read(path)?;
            let found = reqwest::Certificate::from_pem_bundle(pem.as_bytes()).map_err(|e| why(&e))?;
            if found.is_empty() {
                return Err(format!("{} has no certificate in it", path.display()));
            }
            certs = Some(found);
        }
        let fixed = match (&d.user, &d.password_file, &d.api_key_file) {
            (Some(user), Some(path), _) => Some(basic(user, read(path)?.trim_end_matches(['\r', '\n']))?),
            (_, _, Some(path)) => Some(api_key(&read(path)?)?),
            _ => None,
        };
        let url = reqwest::Url::parse(&d.url).map_err(|e| e.to_string())?;
        let (host, port) = (url.host_str().map(String::from), url.port_or_known_default());
        let settings = Settings { url, certs };
        // (made here too: what is wrong with the settings is said at once)
        let straight = settings.client(None)?;
        let way = match (&d.ssh, host, port) {
            (Some(server), Some(host), Some(port)) => {
                let way = ssh::Way::new(ssh::Server::read(server)?, format!("{host}:{port}"));
                Way::Through((settings, way).into())
            }
            _ => Way::Straight(straight.into()),
        };
        Ok(Self {
            name: d.name.clone(),
            of: d.clone().into(),
            way: way.into(),
            fixed,
            turns: Turns::new().into(),
            door: Door {
                any: Semaphore::new(4),
                known: Semaphore::new(4),
            }
            .into(),
            working: false,
            manage: d.manage,
            within: None,
            quiet: None,
        })
    }

    /// The same database, for a page that others open too.
    pub fn for_others(self) -> Self {
        Self {
            quiet: Some(Arc::default()),
            ..self
        }
    }

    /// An error of the way to the database, as the page gets it.
    fn lost(&self, status: StatusCode, what: &str, why: &str) -> Error {
        let text = format!("{} {what}: {why}", self.name);
        let Some(last) = &self.quiet else {
            return Error::new(status, text);
        };
        let mut last = last.lock().unwrap();
        if *last != text {
            eprintln!("ryvista: {text}");
            *last = text;
        }
        Error::new(status, format!("{} {what}. The log of Ryvista says why", self.name))
    }

    /// The same database, asked by this program itself.
    pub fn at_work(&self) -> Self {
        Self {
            working: true,
            ..self.clone()
        }
    }

    /// The same database, for requests that have no limit of their own in it: a little more than a search may take. When it is
    /// over, the connection is closed, and the database stops the search.
    pub fn brief(&self) -> Self {
        Self {
            within: Some(Duration::from_secs(SECONDS + 2)),
            ..self.clone()
        }
    }

    async fn line(&self) -> Result<Line, Error> {
        let (client, tunnel) = match &*self.way {
            Way::Straight(c) => (c.clone(), None),
            Way::Through(t) => {
                let (settings, way) = &**t;
                let failed = |e: String| self.lost(StatusCode::BAD_GATEWAY, "cannot be reached", &e);
                let settings = settings.clone();
                let open = way.open(move |at| settings.client(Some(at))).await;
                open.map(|(t, c)| (c, Some(t))).map_err(failed)?
            }
        };
        Ok(Line { client, tunnel })
    }

    /// Ends what runs for this database beside this program.
    pub fn close(&self) {
        if let Way::Through(t) = &*self.way {
            t.1.close();
        }
    }

    async fn request(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(reqwest::Response, Held), Error> {
        let Some(turn) = self.turns.next(auth, self.working).await else {
            let text = format!("{} has too much to do right now. Try it again in a moment", self.name);
            return Err(Error::new(StatusCode::SERVICE_UNAVAILABLE, text));
        };
        let line = self.line().await?;
        // (the header tells an administrator of the database whose searches these are)
        let mut r = (line.client.http)
            .request(method, format!("{}{path}", line.client.url))
            .header("x-opaque-id", "ryvista");
        if let Some(auth) = self.fixed.as_ref().or(auth) {
            r = r.header(header::AUTHORIZATION, auth);
        }
        if let Some(body) = body {
            r = r.header(header::CONTENT_TYPE, "application/json").body(body);
        }
        let sent = timeout(self.within.unwrap_or(Duration::MAX), r.send()).await;
        let e = match sent {
            Ok(Ok(answer)) => {
                if let Some(last) = &self.quiet {
                    last.lock().unwrap().clear();
                }
                return Ok((answer, (turn, line)));
            }
            Ok(Err(e)) => e,
            Err(_) => {
                let text = format!("This took longer than {SECONDS} seconds, and was given up");
                return Err(Error::new(StatusCode::GATEWAY_TIMEOUT, text));
            }
        };
        let mut text = if e.is_timeout() {
            "it took too long".into()
        } else {
            why(&e)
        };
        if let Some(t) = &line.tunnel
            && !e.is_timeout()
            && let Some(said) = t.said().await
        {
            text = said;
        }
        Err(self.lost(StatusCode::BAD_GATEWAY, "does not answer", &text))
    }

    async fn send(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(reqwest::Response, Held), Error> {
        let (answer, held) = self.request(auth, method, path, body).await?;
        let status = answer.status();
        if status.is_success() {
            return Ok((answer, held));
        }
        let text = small(answer).await.unwrap_or_default();
        let message = match status {
            StatusCode::UNAUTHORIZED => "Sign in to this database".into(),
            _ => reason(&text).unwrap_or(format!("{} answered {status}", self.name)),
        };
        // (an error of the database itself is not one of this program)
        let status = if status.is_server_error() || status.is_redirection() {
            StatusCode::BAD_GATEWAY
        } else {
            status
        };
        Err(Error::new(status, message))
    }

    /// An answer that is needed here and may be long: a whole chart.
    pub async fn read_long(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Error> {
        parsed(&self.long(auth, method, path, body).await?)
    }

    /// The same, before it is taken apart.
    pub async fn long(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Vec<u8>, Error> {
        let (answer, _held) = self.send(auth, method, path, body.map(text)).await?;
        upto(answer, 16 * SMALL).await
    }

    /// Sends many documents at once.
    pub async fn write(&self, auth: Option<&HeaderValue>, path: &str, lines: Vec<u8>) -> Result<Value, Error> {
        let (answer, _held) = self.send(auth, Method::POST, path, Some(lines)).await?;
        // (it says something of each document that it did not take, with all that stands in it. And when this answer is not read
        // to its end, nobody knows what was written)
        let mut short = Short::default();
        let mut stream = answer.bytes_stream();
        while let Some(piece) = stream.next().await {
            let piece = piece.map_err(|e| Error::new(StatusCode::BAD_GATEWAY, why(&e)))?;
            piece.iter().for_each(|b| short.push(*b));
            if short.out.len() > 128 * SMALL {
                let text = "The database answered with more than expected. Some of the documents may be written";
                return Err(Error::new(StatusCode::BAD_GATEWAY, text));
            }
        }
        serde_json::from_slice(&short.out).map_err(|_| {
            Error::new(
                StatusCode::BAD_GATEWAY,
                "The database gave no answer about the documents",
            )
        })
    }

    /// An answer that is needed here.
    pub async fn read(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Error> {
        let (answer, _held) = self.send(auth, method, path, body.map(text)).await?;
        let bytes = small(answer).await?;
        serde_json::from_slice(&bytes).map_err(|_| {
            Error::new(
                StatusCode::BAD_GATEWAY,
                format!("{} is no Elasticsearch or Ryntar", self.name),
            )
        })
    }

    /// An answer for the page, passed on piece by piece: how long it is makes no difference to the memory used here. When
    /// the page goes away, the connection to the database is closed, and the database stops the search.
    pub async fn pass(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Error> {
        let (answer, held) = self.send(auth, method, path, body.map(text)).await?;
        let said = warnings(answer.headers());
        let mut out = ([(header::CONTENT_TYPE, "application/json")], passed(answer, held)).into_response();
        if let Some(said) = said {
            out.headers_mut().insert("x-warning", said);
        }
        Ok(out)
    }

    /// Like `pass`, and errors of the database are passed on too. The status of its answer is in `x-status`.
    pub async fn show(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Error> {
        let (answer, held) = self.request(auth, method, path, body.map(text)).await?;
        let status = answer.status();
        if status == StatusCode::UNAUTHORIZED {
            return Err(Error::new(status, "Sign in to this database"));
        }
        let head = [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
            (HeaderName::from_static("x-status"), status.as_u16().into()),
        ];
        Ok((head, passed(answer, held)).into_response())
    }
}

fn text(body: Value) -> Vec<u8> {
    body.to_string().into_bytes()
}

/// The answer piece by piece. A task of its own takes it from the database, so that a page which stops reading cannot keep
/// the place of others for ever. `held` is free when that is over.
fn passed(answer: reqwest::Response, held: impl Send + 'static) -> Body {
    let (to, from) = mpsc::channel(1);
    tokio::spawn(async move {
        let _held = held;
        let mut left = ANSWER;
        let mut pieces = answer.bytes_stream();
        // (the next piece is asked for when the one before was taken: nothing piles up here)
        while let Ok(Ok(place)) = timeout(STALLED, to.reserve()).await {
            let piece = tokio::select! {
                // (the page is gone: the connection to the database is closed, and it stops the search)
                () = to.closed() => return,
                piece = pieces.next() => piece,
            };
            let piece = piece.map(|p| {
                let p = p.map_err(std::io::Error::other)?;
                let rest = left.checked_sub(p.len());
                left = rest.ok_or_else(|| std::io::Error::other("the answer is too long"))?;
                Ok(p)
            });
            let last = !matches!(piece, Some(Ok(_)));
            place.send(piece);
            if last {
                return;
            }
        }
    });
    // (None says that it was everything. Without it the answer was given up, and must not look like a whole one)
    let given_up = || Some(Err(std::io::Error::other("the page took too long to read this")));
    Body::from_stream(stream::unfold(Some(from), move |from| async move {
        let mut from = from?;
        match from.recv().await.unwrap_or_else(given_up) {
            None => None,
            Some(Ok(piece)) => Some((Ok::<Bytes, _>(piece), Some(from))),
            Some(Err(e)) => Some((Err(e), None)),
        }
    }))
}

/// What the database wants to be known beside its answer, for example that it is cut: `299 Elasticsearch-9.5.7 "text"`.
fn warnings(headers: &HeaderMap) -> Option<HeaderValue> {
    let all = headers.get_all(header::WARNING).iter().filter_map(|v| {
        let text = v.to_str().ok()?.split_once('"')?.1;
        Some(text.rsplit_once('"').map_or(text, |t| t.0).replace("\\\"", "\""))
    });
    let text = all.collect::<Vec<_>>().join("; ");
    (!text.is_empty()).then(|| HeaderValue::from_str(&text.chars().take(1000).collect::<String>()).ok())?
}

async fn small(answer: reqwest::Response) -> Result<Vec<u8>, Error> {
    upto(answer, SMALL).await
}

/// JSON as it comes, with each text in it cut after so many bytes.
#[derive(Default)]
struct Short {
    out: Vec<u8>,
    /// Inside of a text, and how much of that was kept.
    text: bool,
    kept: usize,
    cut: bool,
    /// What belongs together: a letter with a backslash, and the second half of a pair.
    unit: Vec<u8>,
    half: bool,
}

impl Short {
    const TEXT: usize = 700;

    fn push(&mut self, b: u8) {
        if !self.text {
            self.out.push(b);
            (self.text, self.kept, self.cut, self.half) = (b == b'"', 0, false, false);
            return;
        }
        self.unit.push(b);
        let whole = match self.unit[..] {
            [b'\\'] => false,
            [b'\\', b'u', ..] => self.unit.len() == 6,
            _ => true,
        };
        if !whole {
            return;
        }
        if self.unit == b"\"" {
            self.text = false;
            self.out.push(b'"');
        } else {
            let inside = b & 0xC0 == 0x80;
            self.cut |= self.kept >= Self::TEXT && !self.half && !inside;
            if !self.cut {
                self.out.extend_from_slice(&self.unit);
                self.kept += self.unit.len();
                self.half = matches!(
                    self.unit[..],
                    [_, b'u', b'd' | b'D', b'8' | b'9' | b'a' | b'b' | b'A' | b'B', ..]
                );
            }
        }
        self.unit.clear();
    }
}

pub async fn upto(answer: reqwest::Response, most: usize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    let mut stream = answer.bytes_stream();
    while let Some(piece) = stream.next().await {
        let piece = piece.map_err(|e| Error::new(StatusCode::BAD_GATEWAY, why(&e)))?;
        if out.len() + piece.len() > most {
            return Err(Error::new(
                StatusCode::BAD_GATEWAY,
                "The database answered with more than expected",
            ));
        }
        out.extend_from_slice(&piece);
    }
    Ok(out)
}

/// What an error answer of the database says: its most telling part, and the cause behind it.
fn reason(text: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(text).ok()?;
    let e = &v["error"];
    let found = [
        &e["root_cause"][0]["reason"],
        &e["failed_shards"][0]["reason"]["reason"],
        &e["reason"],
        e,
    ];
    let mut text = found.iter().find_map(|v| v.as_str())?.to_string();
    let mut cause = &e["failed_shards"][0]["reason"]["caused_by"];
    if cause.is_null() {
        cause = &e["caused_by"];
    }
    while !cause["caused_by"].is_null() {
        cause = &cause["caused_by"];
    }
    if let Some(line) = cause["reason"].as_str().and_then(|s| s.lines().next())
        && !text.contains(line)
    {
        text = format!("{text}: {line}");
    }
    Some(text.chars().take(2_000).collect())
}

/// The innermost cause: "connection refused" and not "error sending request".
pub fn why(e: &dyn std::error::Error) -> String {
    let mut e = e;
    while let Some(inner) = e.source() {
        e = inner;
    }
    e.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reasons() {
        let r = |v: Value| reason(v.to_string().as_bytes());
        assert_eq!(
            r(json!({"error": {"root_cause": [{"reason": "a"}], "reason": "b"}})).unwrap(),
            "a"
        );
        assert_eq!(r(json!({"error": {"root_cause": [], "reason": "b"}})).unwrap(), "b");
        assert_eq!(r(json!({"error": "c"})).unwrap(), "c");
        let cause = json!({"reason": "b", "caused_by": {"reason": "c", "caused_by": {"reason": "line 1\nline 2"}}});
        assert_eq!(
            r(json!({"error": {"failed_shards": [{"reason": cause}]}})).unwrap(),
            "b: line 1"
        );
        assert_eq!(reason(b"<html>"), None);
    }

    #[test]
    fn keys_in_both_forms() {
        assert_eq!(api_key("id:key\n").unwrap(), "ApiKey aWQ6a2V5");
        assert_eq!(api_key("aWQ6a2V5").unwrap(), "ApiKey aWQ6a2V5");
        assert!(api_key("a\nb").is_err());
        assert_eq!(who(api_key("id:key").ok().as_ref()), "key \"id\"");
        assert_eq!(who(basic("a\nb", "pw").ok().as_ref()), "user \"a\\nb\"");
    }

    #[tokio::test]
    async fn turns_of_one_account() {
        let t = Turns::new();
        let (ann, ben) = (HeaderValue::from_static("ann"), HeaderValue::from_static("ben"));
        let mut all = Vec::new();
        for _ in 0..OF_ONE {
            all.push(t.next(Some(&ann), false).await.unwrap());
        }
        let soon = Duration::from_millis(50);
        assert!(timeout(soon, t.next(Some(&ann), false)).await.is_err());
        assert!(timeout(soon, t.next(Some(&ben), false)).await.is_ok());
        for _ in 0..AT_ONCE - OF_ONE {
            all.push(t.next(None, false).await.unwrap());
        }
        assert!(timeout(soon, t.next(Some(&ben), false)).await.is_err());
        // (alerts and log files go on, also with the login of someone)
        assert!(timeout(soon, t.next(Some(&ann), true)).await.is_ok());
        drop(all);
        assert!(timeout(soon, t.next(Some(&ann), false)).await.is_ok());
        t.of(&ben);
        assert_eq!(t.each.lock().unwrap().len(), 1);
    }

    /// What was not read to its end never looks like a whole answer, and its place is free again.
    #[tokio::test(start_paused = true)]
    async fn a_page_that_reads_no_further() {
        let turns = Turns::new();
        for stalled in [false, true] {
            let pieces = (0..50).map(|_| Ok::<_, std::io::Error>(Bytes::from_static(b"0123456789")));
            let answer = axum::http::Response::new(reqwest::Body::wrap_stream(stream::iter(pieces)));
            let turn = turns.next(None, false).await.unwrap();
            let mut all = passed(answer.into(), turn).into_data_stream();
            let mut got = all.next().await.unwrap().unwrap().len();
            if stalled {
                tokio::time::sleep(STALLED * 2).await;
            }
            let end = loop {
                match all.next().await {
                    Some(Ok(p)) => got += p.len(),
                    other => break other,
                }
            };
            assert_eq!((end.is_some(), got < 500), (stalled, stalled), "{got}");
            tokio::task::yield_now().await;
            assert_eq!(turns.people.available_permits(), AT_ONCE);
        }
    }

    /// An answer about documents that were not taken may have all of them in it.
    #[test]
    fn long_reasons_are_cut() {
        for text in [
            "ж".repeat(9000),
            "\u{1f600}".repeat(9000),
            "\"\\\n\u{1}".repeat(9000),
            "x".into(),
        ] {
            let whole =
                json!({"errors": true, "items": [{"create": {"error": {"reason": text, "type": "a"}}}, {"n": 1}]});
            let plain = whole.to_string();
            // (Java writes letters outside of the first plane as two halves)
            let pairs = plain.replace('\u{1f600}', "\\ud83d\\uDE00");
            for answer in [plain, pairs] {
                let mut short = Short::default();
                answer.bytes().for_each(|b| short.push(b));
                let mut v: Value = serde_json::from_slice(&short.out).unwrap();
                let kept = v["items"][0]["create"]["error"]["reason"].take();
                let kept = kept.as_str().unwrap();
                assert!(
                    text.starts_with(kept) && (kept == text || (100..800).contains(&kept.len())),
                    "{kept}"
                );
                assert!(short.out.len() < 1000);
                assert_eq!(
                    (&v["items"][1]["n"], &v["items"][0]["create"]["error"]["type"]),
                    (&json!(1), &json!("a"))
                );
            }
        }
    }
}
