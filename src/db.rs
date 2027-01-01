//! The connection to a database.
use std::{fs, net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    body::{Body, Bytes},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use futures_util::{Stream, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{config::Database, ssh};

/// The longest answer passed on to a page.
pub const ANSWER: usize = 32 << 20;
/// The longest answer read here: errors, the version, the name of a point in time.
const SMALL: usize = 256 << 10;
/// Requests to all databases at the same time; more wait for their turn.
const AT_ONCE: usize = 64;

pub struct Db {
    pub name: String,
    way: Way,
    /// The user of the config file: everyone reads as this one.
    pub fixed: Option<HeaderValue>,
    turns: Arc<Semaphore>,
    /// Things in it may be changed, and not only read.
    pub manage: bool,
}

enum Way {
    Straight(Arc<Client>),
    /// The client is a new one for each tunnel, which has another port each time.
    Through(Box<(Settings, ssh::Way<Client>)>),
}

struct Client {
    http: reqwest::Client,
    url: String,
}

struct Settings {
    url: reqwest::Url,
    certs: Option<Vec<reqwest::Certificate>>,
}

impl Settings {
    /// The address and the certificate stay those of the database, also when the connection is made to a tunnel.
    fn client(&self, tunnel: Option<SocketAddr>) -> Result<Client, String> {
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
        let mut url = self.url.clone();
        if let Some(at) = tunnel {
            match url.domain().map(String::from) {
                Some(name) => http = http.resolve(&name, at),
                None => url.set_ip_host(at.ip()).expect("it has a host"),
            }
            url.set_port(Some(at.port())).expect("it has a host");
        }
        let url = url.as_str().trim_end_matches('/').to_string();
        let http = http.build().map_err(|e| why(&e))?;
        Ok(Client { http, url })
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

fn secret(text: String) -> Result<HeaderValue, String> {
    let mut v = HeaderValue::from_str(&text).map_err(|_| "This is no API key".to_string())?;
    v.set_sensitive(true);
    Ok(v)
}

pub fn turns() -> Arc<Semaphore> {
    Arc::new(Semaphore::new(AT_ONCE))
}

impl Db {
    pub fn new(d: &Database, turns: Arc<Semaphore>) -> Result<Self, String> {
        Self::open(d, turns).map_err(|e| format!("{}: {e}", d.name))
    }

    fn open(d: &Database, turns: Arc<Semaphore>) -> Result<Self, String> {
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
                let way = ssh::Way::new(server.clone(), format!("{host}:{port}"));
                Way::Through((settings, way).into())
            }
            _ => Way::Straight(straight.into()),
        };
        Ok(Self {
            name: d.name.clone(),
            way,
            fixed,
            turns,
            manage: d.manage,
        })
    }

    async fn client(&self) -> Result<Arc<Client>, Error> {
        match &self.way {
            Way::Straight(c) => Ok(c.clone()),
            Way::Through(t) => {
                let (settings, way) = &**t;
                let failed = |e| Error::new(StatusCode::BAD_GATEWAY, format!("{} cannot be reached: {e}", self.name));
                way.open(|at| settings.client(Some(at))).await.map_err(failed)
            }
        }
    }

    /// Ends what runs for this database beside this program.
    pub fn close(&self) {
        if let Way::Through(t) = &self.way {
            t.1.close();
        }
    }

    async fn request(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(reqwest::Response, OwnedSemaphorePermit), Error> {
        let turn = self.turns.clone().acquire_owned().await.expect("never closed");
        let client = self.client().await?;
        // (the header tells an administrator of the database whose searches these are)
        let mut r = client
            .http
            .request(method, format!("{}{path}", client.url))
            .header("x-opaque-id", "ryvista");
        if let Some(auth) = self.fixed.as_ref().or(auth) {
            r = r.header(header::AUTHORIZATION, auth);
        }
        if let Some(body) = body {
            r = r.header(header::CONTENT_TYPE, "application/json").body(body);
        }
        let e = match r.send().await {
            Ok(answer) => return Ok((answer, turn)),
            Err(e) => e,
        };
        let mut text = if e.is_timeout() {
            "it took too long".into()
        } else {
            why(&e)
        };
        if let Way::Through(t) = &self.way
            && !e.is_timeout()
            && let Some(said) = t.1.said().await
        {
            text = said;
        }
        Err(Error::new(
            StatusCode::BAD_GATEWAY,
            format!("{} does not answer: {text}", self.name),
        ))
    }

    async fn send(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Vec<u8>>,
    ) -> Result<(reqwest::Response, OwnedSemaphorePermit), Error> {
        let (answer, turn) = self.request(auth, method, path, body).await?;
        let status = answer.status();
        if status.is_success() {
            return Ok((answer, turn));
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
        let (answer, _turn) = self.send(auth, method, path, body.map(text)).await?;
        serde_json::from_slice(&upto(answer, 16 * SMALL).await?)
            .map_err(|_| Error::new(StatusCode::BAD_GATEWAY, "The answer of the database is no JSON"))
    }

    /// Sends many documents at once.
    pub async fn write(&self, auth: Option<&HeaderValue>, path: &str, lines: Vec<u8>) -> Result<Value, Error> {
        let (answer, _turn) = self.send(auth, Method::POST, path, Some(lines)).await?;
        // (it says something of each document that it did not take)
        serde_json::from_slice(&upto(answer, 16 * SMALL).await?).map_err(|_| {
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
        let (answer, _turn) = self.send(auth, method, path, body.map(text)).await?;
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
        let (answer, turn) = self.send(auth, method, path, body.map(text)).await?;
        let body = Body::from_stream(bounded(answer.bytes_stream(), turn));
        Ok(([(header::CONTENT_TYPE, "application/json")], body).into_response())
    }

    /// Like `pass`, and errors of the database are passed on too. The status of its answer is in `x-status`.
    pub async fn show(
        &self,
        auth: Option<&HeaderValue>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Response, Error> {
        let (answer, turn) = self.request(auth, method, path, body.map(text)).await?;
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
        Ok((head, Body::from_stream(bounded(answer.bytes_stream(), turn))).into_response())
    }
}

fn text(body: Value) -> Vec<u8> {
    body.to_string().into_bytes()
}

fn bounded<E: std::error::Error + Send + Sync + 'static>(
    stream: impl Stream<Item = Result<Bytes, E>> + Send,
    turn: OwnedSemaphorePermit,
) -> impl Stream<Item = Result<Bytes, std::io::Error>> + Send {
    let mut left = ANSWER;
    stream.map(move |piece| {
        let _ = &turn;
        let piece = piece.map_err(std::io::Error::other)?;
        left = left
            .checked_sub(piece.len())
            .ok_or_else(|| std::io::Error::other("the answer is too long"))?;
        Ok(piece)
    })
}

async fn small(answer: reqwest::Response) -> Result<Vec<u8>, Error> {
    upto(answer, SMALL).await
}

async fn upto(answer: reqwest::Response, most: usize) -> Result<Vec<u8>, Error> {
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
    }
}
