//! The page and the short API behind it.
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    io::Write,
    sync::{Arc, Mutex, OnceLock, RwLock},
    task::Poll,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, FromRequest, FromRequestParts, Path, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, Version, header, request::Parts},
    middleware::{self, Next},
    response::{AppendHeaders, IntoResponse, Redirect, Response},
    routing::{get, post},
};
use futures_util::{StreamExt, stream};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{
    alerts::{self, Alerts},
    computed::Computed,
    config::{self, Database, Link},
    console,
    db::{self, Db, Error},
    follow::{self, Follows},
    load::{self, Piece},
    manage::{self, Action},
    own::Own,
    query::{self, Chart, Docs, Drawn, Esql, Histogram, Places, Scope, Search, Spread, Values},
};

/// The cookie of the desktop window.
const WINDOW: &str = "ryvista-window";
/// A session ends after this time without a request.
const IDLE: Duration = Duration::from_secs(12 * 3600);
const SESSIONS: usize = 10_000;
/// Names whose wrong passwords are counted, for how long, and how many wait for one name at the same time.
const NAMES: usize = 10_000;
const FORGOTTEN: Duration = Duration::from_secs(900);
const PLACES: usize = 20;
/// The longest request of a page: the names of 500 documents.
const REQUEST: usize = 512 << 10;
/// The longest one of someone who has not signed in.
const LOGIN: usize = 16 << 10;
/// All that was saved in the window: it is sent as a whole.
const VIEWS: usize = 16 << 20;
/// So many names a browser was signed in with are known again, and for so long (30 days).
const KNOWN: usize = 8;
const KNOWN_FOR: u32 = 30 * 86_400;
/// Objects and lists in one request. In memory each takes up to a hundred times the room it has in the text.
const PARTS: usize = 20_000;

pub struct App {
    pub databases: RwLock<Vec<Arc<Db>>>,
    /// In the desktop program: the list people change themselves.
    pub own: Option<Own>,
    /// Only people at this computer reach the page: nobody has to say who they are.
    pub local: bool,
    /// The hosts the page may be opened under, where a foreign page could otherwise read what nobody has to sign in for.
    pub hosts: Option<Vec<String>>,
    /// The page is reached by HTTPS.
    pub secure: bool,
    /// The port people open, where it is known.
    pub port: Option<u16>,
    /// Databases that need no password may be served: to this computer only, or because the owner said so.
    pub open: bool,
    /// People may write requests themselves.
    pub console: bool,
    pub links: Vec<Link>,
    pub sessions: Sessions,
    /// What the cookie of a session is called. Browsers give a cookie to each port of a computer, so the port is in it: two
    /// of these programs beside each other would sign people out of the other one.
    pub cookie: OnceLock<String>,
    /// Who tries to sign in.
    pub guesses: Guesses,
    /// Answers with formulas that are taken apart at the same time.
    pub formulas: Semaphore,
    pub alerts: Alerts,
    pub follows: Follows,
}

/// Who is signed in where. Only in memory: a restart signs everyone out.
#[derive(Default)]
pub struct Sessions(Mutex<HashMap<String, Session>>);

struct Session {
    used: Instant,
    logins: HashMap<String, HeaderValue>,
}

impl Sessions {
    fn get(&self, id: &str, db: &str) -> Option<HeaderValue> {
        let mut all = self.0.lock().unwrap();
        let s = all.get_mut(id)?;
        if s.used.elapsed() > IDLE {
            all.remove(id);
            return None;
        }
        s.used = Instant::now();
        s.logins.get(db).cloned()
    }

    /// Adds a login and gives the session a new name, so that one planted before is worth nothing.
    fn add(&self, old: Option<&str>, db: &str, auth: HeaderValue) -> String {
        let mut all = self.0.lock().unwrap();
        let mut logins = old
            .and_then(|id| all.remove(id))
            .filter(|s| s.used.elapsed() <= IDLE)
            .map_or_else(HashMap::new, |s| s.logins);
        logins.insert(db.to_string(), auth);
        if all.len() >= SESSIONS
            && let Some(oldest) = all.iter().min_by_key(|(_, s)| s.used).map(|(id, _)| id.clone())
        {
            all.remove(&oldest);
        }
        let id = crate::random();
        all.insert(
            id.clone(),
            Session {
                used: Instant::now(),
                logins,
            },
        );
        id
    }

    /// Forgets those nobody uses any longer: there are passwords in them.
    pub fn clean(&self) {
        self.0.lock().unwrap().retain(|_, s| s.used.elapsed() <= IDLE);
    }

    /// Someone's login for a database. Alerts of the desktop program use it, which has one person only: a login of the
    /// window does not end while it is used.
    pub fn any(&self, db: &str) -> Option<HeaderValue> {
        let mut all = self.0.lock().unwrap();
        let s = all.values_mut().find(|s| s.logins.contains_key(db))?;
        s.used = Instant::now();
        s.logins.get(db).cloned()
    }

    /// The same database has another name.
    fn rename(&self, old: &str, new: &str) {
        for s in self.0.lock().unwrap().values_mut() {
            if let Some(login) = s.logins.remove(old) {
                s.logins.insert(new.into(), login);
            }
        }
    }

    /// Nobody is signed in to this database any longer.
    fn forget(&self, db: &str) {
        for s in self.0.lock().unwrap().values_mut() {
            s.logins.remove(db);
        }
    }

    fn remove(&self, id: &str, db: &str) {
        let mut all = self.0.lock().unwrap();
        if let Some(s) = all.get_mut(id) {
            s.logins.remove(db);
            if s.logins.is_empty() {
                all.remove(id);
            }
        }
    }
}

/// A database and a name in it.
type Who = (String, String);

/// Passwords that were wrong. Who guesses waits longer and longer, and nobody is locked out: a browser that was signed in with
/// this name before does not wait together with everyone who knows the name.
#[derive(Default)]
pub struct Guesses {
    /// By a number for the name: anyone may send names, and as long ones as they like.
    all: Mutex<HashMap<u64, Guess>>,
    /// What these numbers and the marks are made with. Nobody else knows it, and it is another one after a restart.
    keys: [RandomState; 2],
}

#[derive(Clone)]
struct Guess {
    wrong: u32,
    last: tokio::time::Instant,
    /// Those that wait for this name.
    waiting: Arc<Semaphore>,
}

impl Guesses {
    fn number(&self, who: &Who, known: bool) -> u64 {
        self.keys[0].hash_one((who, known))
    }

    /// What a browser gets that was signed in with this name.
    fn mark(&self, who: &Who) -> String {
        let half = |k: &RandomState| k.hash_one((who, "mark"));
        format!("{:016x}{:016x}", half(&self.keys[0]), half(&self.keys[1]))
    }

    /// Forgets names nobody has tried for a while.
    pub fn clean(&self) {
        self.all.lock().unwrap().retain(|_, g| g.last.elapsed() < FORGOTTEN);
    }

    /// So long after the last wrong password the next one is looked at.
    fn pause(wrong: u32) -> Duration {
        match wrong {
            0..3 => Duration::ZERO,
            n => Duration::from_millis(500 << (n - 3).min(5)).min(Duration::from_secs(10)),
        }
    }

    /// Waits as long as this name has to. The permit is one of the places for it.
    async fn turn(&self, who: u64) -> Result<Option<OwnedSemaphorePermit>, Error> {
        let Some(g) = self.all.lock().unwrap().get(&who).cloned() else {
            return Ok(None);
        };
        let Ok(place) = g.waiting.try_acquire_owned() else {
            let text = "Very many passwords are being tried for this name. Try it again in a moment";
            return Err(Error::new(StatusCode::TOO_MANY_REQUESTS, text));
        };
        let since = g.last.elapsed();
        if since < FORGOTTEN {
            tokio::time::sleep(Self::pause(g.wrong).saturating_sub(since)).await;
        }
        Ok(Some(place))
    }

    fn right(&self, who: u64) {
        self.all.lock().unwrap().remove(&who);
    }

    fn wrong(&self, who: &Who, known: bool) {
        let number = self.number(who, known);
        let mut all = self.all.lock().unwrap();
        if !all.contains_key(&number) && all.len() >= NAMES {
            all.retain(|_, g| g.last.elapsed() < FORGOTTEN);
            if all.len() >= NAMES
                && let Some(oldest) = all.iter().min_by_key(|(_, g)| g.last).map(|(w, _)| *w)
            {
                all.remove(&oldest);
            }
        }
        let g = all.entry(number).or_insert_with(|| Guess {
            wrong: 0,
            last: tokio::time::Instant::now(),
            waiting: Arc::new(Semaphore::new(PLACES)),
        });
        if g.last.elapsed() > FORGOTTEN {
            g.wrong = 0;
        }
        (g.wrong, g.last) = (g.wrong.saturating_add(1), tokio::time::Instant::now());
        // (the first, the second, the fourth … : the log does not grow with every guess)
        if g.wrong.is_power_of_two() {
            let (db, name) = (&who.0, who.1.chars().take(100).collect::<String>());
            eprintln!("ryvista: wrong password for {name:?} in {db:?}, {} so far", g.wrong);
        }
    }
}

pub fn router(app: Arc<App>) -> Router {
    // what people keep in the window of the desktop program. Anyone else is refused before the request is read
    let kept = Router::new()
        .route("/databases", post(put_database))
        .route("/databases/remove", post(remove_database))
        .route("/alerts", post(alerts::put))
        .route("/alerts/remove", post(alerts::remove))
        .route("/follow", post(follow::put))
        .route("/follow/remove", post(follow::remove))
        .route("/follow/again", post(follow::again))
        .route("/follow/older", post(follow::count_older))
        .route("/follow/look", post(follow::look))
        .route("/targets", post(alerts::put_target))
        .route("/targets/remove", post(alerts::remove_target))
        .route("/targets/try", post(alerts::try_target))
        .route("/file/{name}", post(save_file).layer(DefaultBodyLimit::disable()))
        .route("/updates", get(updates).post(want_updates))
        .route("/updates/restart", post(restart))
        .route("/saved", post(put_views).layer(DefaultBodyLimit::max(VIEWS)))
        .route_layer(middleware::from_fn_with_state(app.clone(), window));
    let door = Router::new()
        .route("/login", post(login))
        .route("/logout", post(logout))
        .layer(DefaultBodyLimit::max(LOGIN));
    let api = Router::new()
        .route("/state", get(state))
        .route("/alerts", get(alerts::list))
        .route("/follow", get(follow::list))
        .merge(kept)
        .merge(door)
        .route("/db/{db}/info", get(info))
        // (each of these takes a `Reader` or an `Editor` first, which refuse before the request is read)
        .route("/db/{db}/indices", get(indices))
        .route("/db/{db}/fields", post(fields))
        .route("/db/{db}/formats", post(formats))
        .route("/db/{db}/search", post(search))
        .route("/db/{db}/histogram", post(histogram))
        .route("/db/{db}/values", post(values))
        .route("/db/{db}/spread", post(spread))
        .route("/db/{db}/chart", post(chart))
        .route("/db/{db}/console", post(ask))
        .route("/db/{db}/esql", post(esql))
        .route("/db/{db}/overview/{part}", get(overview))
        .route("/db/{db}/load", post(load).layer(DefaultBodyLimit::max(load::PIECE)))
        .route("/db/{db}/manage", post(manage))
        .route("/db/{db}/manage/{what}", get(managed))
        .route("/db/{db}/manage/{what}/{of}", get(managed_of))
        .route("/db/{db}/places", post(places))
        .route("/db/{db}/ids", post(ids))
        .route("/db/{db}/docs", post(docs))
        .route("/db/{db}/drawn", post(drawn))
        .route("/db/{db}/computed", post(computed))
        .route("/db/{db}/close", post(close));
    Router::new()
        .route(
            "/",
            get(|h: HeaderMap| async move { asset(&h, "text/html; charset=utf-8", INDEX) }),
        )
        .route(
            "/app.js",
            get(|h: HeaderMap| async move { asset(&h, "text/javascript; charset=utf-8", SCRIPT) }),
        )
        .route(
            "/app.css",
            get(|h: HeaderMap| async move { asset(&h, "text/css; charset=utf-8", STYLE) }),
        )
        .route(
            "/icon.svg",
            get(|h: HeaderMap| async move { asset(&h, "image/svg+xml", ICON) }),
        )
        .route(
            "/world.json",
            get(|h: HeaderMap| async move { asset(&h, "application/json", WORLD) }),
        )
        .nest("/api", api)
        .layer(DefaultBodyLimit::max(REQUEST))
        .layer(middleware::from_fn_with_state(app.clone(), guard))
        .with_state(app)
}

static INDEX: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/index.html.gz"));
static SCRIPT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.js.gz"));
static STYLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/app.css.gz"));
static ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icon.svg.gz"));
static WORLD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/world.json.gz"));

fn asset(headers: &HeaderMap, kind: &'static str, data: &'static [u8]) -> Response {
    let takes = headers.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok());
    if !takes.is_some_and(|t| t.contains("gzip") || t.contains('*')) {
        // (every browser does: this is for programs)
        let mut all = Vec::new();
        let read = std::io::Read::read_to_end(&mut flate2::read::GzDecoder::new(data), &mut all);
        read.expect("it was packed when this program was built");
        return ([(header::CONTENT_TYPE, kind), (header::VARY, "accept-encoding")], all).into_response();
    }
    // (the length and the checksum gzip puts at the end: enough to tell one version of a file from another)
    let tag = format!("\"{:x?}\"", &data[data.len() - 8..]).replace([' ', '[', ']', ','], "");
    if headers
        .get(header::IF_NONE_MATCH)
        .is_some_and(|v| v.as_bytes() == tag.as_bytes())
    {
        return StatusCode::NOT_MODIFIED.into_response();
    }
    let head = [
        (header::CONTENT_TYPE, kind.to_string()),
        (header::CONTENT_ENCODING, "gzip".into()),
        (header::CACHE_CONTROL, "no-cache".into()),
        (header::VARY, "accept-encoding".into()),
        (header::ETAG, tag),
    ];
    (head, data).into_response()
}

/// Refuses what other pages in the same browser could send, and tells the browser to run nothing but our own files.
async fn guard(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    let h = request.headers();
    let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !app.known(without_port(host)) {
        // (a foreign name that leads to this computer: DNS rebinding)
        return Error::new(
            StatusCode::FORBIDDEN,
            format!("{host:?} is not the address of this page, see --url"),
        )
        .into_response();
    }
    if let Some(own) = &app.own {
        // the window comes with the key once, and gets a cookie for it
        if request.uri().path().strip_prefix("/window/") == Some(own.key.as_str()) {
            let cookie = format!("{WINDOW}={}; Path=/; HttpOnly; SameSite=Strict", own.key);
            return ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response();
        }
        if cookie(h, WINDOW) != Some(&own.key) {
            return Error::new(StatusCode::FORBIDDEN, "Only the window of Ryvista can open this").into_response();
        }
    }
    if app.local && app.own.is_none() && passed_on(&app, &request) {
        let text = "Ryvista is set up for this computer only, and this request came through a proxy. \
                    To serve other people start it with --url and the address they open";
        return Error::new(StatusCode::FORBIDDEN, text).into_response();
    }
    if request.method() == Method::POST && !h.contains_key("x-ryvista") {
        return Error::new(StatusCode::FORBIDDEN, "This request did not come from the page").into_response();
    }
    let mut response = in_our_form(next.run(request).await).await;
    let h = response.headers_mut();
    for (name, value) in [
        (
            header::CONTENT_SECURITY_POLICY,
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self'; \
             base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        ),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        h.insert(name, HeaderValue::from_static(value));
    }
    h.entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static("no-store"));
    response
}

/// Every error says in JSON what is wrong, also where it was not ours: a wrong method, an address nobody knows.
async fn in_our_form(response: Response) -> Response {
    let status = response.status();
    let kind = response.headers().get(header::CONTENT_TYPE);
    if !status.is_client_error() && !status.is_server_error() || kind.is_some_and(|k| k == "application/json") {
        return response;
    }
    let (head, body) = response.into_parts();
    let said = axum::body::to_bytes(body, 4 << 10).await.unwrap_or_default();
    let text = match status {
        StatusCode::NOT_FOUND => "There is nothing here".into(),
        StatusCode::METHOD_NOT_ALLOWED => "This address takes another kind of request".into(),
        _ if said.is_empty() => status.to_string(),
        _ => String::from_utf8_lossy(&said).into_owned(),
    };
    let mut out = Error::new(status, text).into_response();
    if let Some(allow) = head.headers.get(header::ALLOW) {
        out.headers_mut().insert(header::ALLOW, allow.clone());
    }
    out
}

/// Whether a proxy has sent this, or a page with another address: then people of other computers stand behind it. Not every
/// proxy says so. Most do in a header, nginx speaks HTTP/1.0 as long as nobody tells it otherwise, and what a browser sends from a
/// page has the address of that page in it.
fn passed_on(app: &App, request: &Request) -> bool {
    const SAID: [&str; 7] = [
        "forwarded",
        "via",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-forwarded-proto",
        "x-forwarded-server",
        "x-real-ip",
    ];
    let h = request.headers();
    let foreign = |origin: &HeaderValue| {
        let host = origin.to_str().ok().and_then(|o| o.split_once("://"));
        !host.is_some_and(|(_, host)| app.known(without_port(host)))
    };
    request.version() == Version::HTTP_10
        || SAID.iter().any(|name| h.contains_key(*name))
        || h.get(header::ORIGIN).is_some_and(foreign)
}

/// For what only the window of the desktop program has.
async fn window(State(app): State<Arc<App>>, request: Request, next: Next) -> Response {
    if app.own.is_none() {
        return Error::new(StatusCode::NOT_FOUND, "This is set where Ryvista is started").into_response();
    }
    next.run(request).await
}

fn without_port(host: &str) -> &str {
    match host.rsplit_once(':') {
        Some((name, port)) if port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

type Answer = Result<Response, Error>;
type Shared = State<Arc<App>>;

/// A database, and the login of the one who asks. Without the right to read it there is none, and the rest of the request is
/// not even read.
pub struct Reader {
    db: Arc<Db>,
    auth: Option<HeaderValue>,
}

/// As `Reader`, for the page that changes things.
pub struct Editor(Reader);

/// The name of the database in the address.
async fn named(parts: &mut Parts, app: &Arc<App>) -> Result<String, Error> {
    let all = Path::<HashMap<String, String>>::from_request_parts(parts, app).await;
    let name = all.ok().and_then(|Path(mut all)| all.remove("db"));
    name.ok_or_else(|| Error::new(StatusCode::BAD_REQUEST, "This address names no database"))
}

impl FromRequestParts<Arc<App>> for Reader {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Error> {
        let (db, auth) = app.with(&named(parts, app).await?, &parts.headers)?;
        Ok(Self { db, auth })
    }
}

impl FromRequestParts<Arc<App>> for Editor {
    type Rejection = Error;

    async fn from_request_parts(parts: &mut Parts, app: &Arc<App>) -> Result<Self, Error> {
        let r = Reader::from_request_parts(parts, app).await?;
        if !app.changes(&r.db, r.auth.is_some()) {
            let text = "Changes are switched off for this database";
            return Err(Error::new(StatusCode::FORBIDDEN, text));
        }
        Ok(Self(r))
    }
}

/// The body of a request, with errors in our own form.
pub struct Body<T>(pub T);

impl<T: DeserializeOwned> FromRequest<Arc<App>> for Body<T> {
    type Rejection = Error;

    async fn from_request(request: Request, app: &Arc<App>) -> Result<Self, Error> {
        let bytes = bytes(request, app).await?;
        few(&bytes)?;
        read(&bytes).map(Self)
    }
}

async fn bytes(request: Request, app: &Arc<App>) -> Result<Bytes, Error> {
    let kind = request.headers().get(header::CONTENT_TYPE);
    if !kind.is_some_and(|k| k.as_bytes().starts_with(b"application/json")) {
        let text = "Requests are sent as application/json";
        return Err(Error::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, text));
    }
    let bytes = Bytes::from_request(request, app).await;
    bytes.map_err(|e| match e.status() {
        // (the words of the library say nothing to people)
        StatusCode::PAYLOAD_TOO_LARGE => Error::new(e.status(), "This is more than Ryvista takes at once"),
        status => Error::new(status, e.body_text()),
    })
}

fn read<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(bytes).map_err(|e| {
        let text = e.to_string();
        // (people read these, and have not seen the lines and columns)
        let text = text.rsplit_once(" at line ").map_or(text.as_str(), |(t, _)| t);
        Error::new(StatusCode::UNPROCESSABLE_ENTITY, text)
    })
}

/// Refuses what would take far more memory than its text.
fn few(bytes: &[u8]) -> Result<(), Error> {
    match bytes.iter().filter(|b| matches!(b, b'{' | b'[')).count() {
        n if n > PARTS => Err(Error::new(
            StatusCode::PAYLOAD_TOO_LARGE,
            "This request has too many parts",
        )),
        _ => Ok(()),
    }
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let all = headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok());
    all.flat_map(|v| v.split(';'))
        .find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('='))
}

impl App {
    /// Connects to the databases of the list as it is now. One that cannot be (its certificate file is gone) is left out.
    /// Those that stayed as they were keep their connections, except the one that was `saved`: that one is tried at once.
    pub fn reopen(&self, saved: Option<&str>) {
        if let Some(own) = &self.own {
            let mut open = self.databases.write().unwrap();
            let same = |d: &Database| open.iter().find(|x| *x.of == *d && Some(&*x.name) != saved).cloned();
            let all = own.databases().into_iter();
            let all = all.filter_map(|d| same(&d).or_else(|| Db::new(&d).ok().map(Arc::new)));
            *open = all.collect();
        }
    }

    /// The end of the program: no process is left behind.
    pub fn close(&self) {
        for db in self.databases.read().unwrap().iter() {
            db.close();
        }
    }

    pub fn db(&self, name: &str) -> Result<Arc<Db>, Error> {
        let found = self.databases.read().unwrap().iter().find(|d| d.name == name).cloned();
        found.ok_or_else(|| Error::new(StatusCode::NOT_FOUND, format!("There is no database {name:?} here")))
    }

    fn login(&self, name: &str, headers: &HeaderMap) -> Option<HeaderValue> {
        self.session(headers).and_then(|id| self.sessions.get(id, name))
    }

    /// The cookie with the marks of names this browser was signed in with.
    fn known_as(&self) -> String {
        format!("{}-known", self.cookie.get().map_or("ryvista", String::as_str))
    }

    fn marks<'a>(&self, headers: &'a HeaderMap) -> impl Iterator<Item = &'a str> + use<'a> {
        let all = cookie(headers, &self.known_as()).unwrap_or_default().split('.');
        all.filter(|m| m.len() == 32 && m.bytes().all(|b| b.is_ascii_hexdigit()))
            .take(KNOWN)
    }

    fn session<'a>(&self, headers: &'a HeaderMap) -> Option<&'a str> {
        cookie(headers, self.cookie.get()?)
    }

    /// Gives the cookie its name, when it is known where the page is served. The port people open counts: in containers
    /// every program may have the same one inside.
    pub fn served_at(&self, port: u16) {
        let port = self.port.unwrap_or(port);
        // (with this beginning a browser takes it only from this very host, and only by HTTPS)
        let host = if self.secure { "__Host-" } else { "" };
        self.cookie.get_or_init(|| format!("{host}ryvista-{port}"));
    }

    /// What people have to know about the files of this program.
    fn lost(&self) -> Vec<String> {
        let own = self.own.iter().flat_map(|o| &o.lost);
        let all = own.chain(&self.alerts.lost).chain(&self.follows.lost).cloned();
        let now = [self.alerts.trouble.text(), self.follows.trouble.text()];
        all.chain(now.into_iter().flatten()).collect()
    }

    /// The database and the login for a request that reads from it.
    pub fn with(&self, name: &str, headers: &HeaderMap) -> Result<(Arc<Db>, Option<HeaderValue>), Error> {
        let (db, auth) = (self.db(name)?, self.login(name, headers));
        if auth.is_none() && !self.open {
            return Err(Error::new(StatusCode::UNAUTHORIZED, "Sign in to this database"));
        }
        Ok((db, auth))
    }

    /// The database for the work of this program itself: alerts and log files.
    pub fn at_work(&self, name: &str) -> Result<Db, Error> {
        self.db(name).map(|db| db.at_work())
    }

    /// The links of the config file that lead into this database. One that names none leads into the first.
    fn links_of(&self, name: &str) -> Vec<&Link> {
        let first = self.databases.read().unwrap().first().map(|d| d.name.clone());
        let of = |l: &&Link| {
            let to = reqwest::Url::parse(&format!("http://x/?{}", l.view.trim_start_matches('#')));
            let to = to
                .ok()
                .and_then(|u| u.query_pairs().find(|p| p.0 == "db").map(|p| p.1.into_owned()));
            to.or_else(|| first.clone()).as_deref() == Some(name)
        };
        self.links.iter().filter(of).collect()
    }

    /// Whether the page may be opened under this name.
    fn known(&self, host: &str) -> bool {
        let Some(hosts) = &self.hosts else { return true };
        // (no page of another site can have a number as its address, or a name without a point, and lead here)
        let plain = || host.starts_with('[') || host.parse::<std::net::Ipv4Addr>().is_ok() || !host.contains('.');
        hosts.iter().any(|a| a.eq_ignore_ascii_case(host)) || !self.local && plain()
    }

    /// Where many people reach the page, only those who signed in themselves change things. Nobody does with the user of the
    /// config file, or in a database that asks nobody who they are.
    fn changes(&self, db: &Db, signed_in: bool) -> bool {
        db.manage && (signed_in || self.local)
    }

    /// (It ends with the browser, and the session after twelve hours without a request: no one who works is signed out)
    fn cookie_of(&self, id: &str) -> HeaderValue {
        let name = self.cookie.get().map_or("ryvista", String::as_str);
        self.for_this_page(&format!("{name}={id}"))
    }

    fn for_this_page(&self, cookie: &str) -> HeaderValue {
        let secure = if self.secure { "; Secure" } else { "" };
        let text = format!("{cookie}; Path=/; HttpOnly; SameSite=Strict{secure}");
        HeaderValue::from_str(&text).expect("plain text")
    }
}

async fn state(State(app): Shared) -> Json<Value> {
    let names: Vec<String> = app.databases.read().unwrap().iter().map(|d| d.name.clone()).collect();
    let own = app.own.as_ref();
    Json(
        json!({"version": env!("CARGO_PKG_VERSION"), "databases": names, "rows": query::ROWS, "ids": query::IDS,
                "console": app.console, "alerts": app.alerts.any(), "follows": app.follows.any(),
                "own": own.map(Own::databases), "saved": own.and_then(Own::views), "lost": app.lost()}),
    )
}

/// Whether the database answers, whether one has to sign in, and what it is.
async fn info(State(app): Shared, Path(name): Path<String>, headers: HeaderMap) -> Result<Json<Value>, Error> {
    let (db, auth) = (app.db(&name)?, app.login(&name, &headers));
    let signed_in = auth.is_some();
    let changes = app.changes(&db, signed_in);
    // (only to those who may look into it: their names may say what is looked for)
    let links = app.links_of(&name);
    match db.read(auth.as_ref(), Method::GET, "/", None).await {
        Ok(_) if !signed_in && !app.open => Err(closed()),
        Ok(v) => {
            let product = if v["version"]["build_type"] == "ryntar" {
                "Ryntar"
            } else {
                "Elasticsearch"
            };
            let version = &v["version"]["number"];
            Ok(Json(
                json!({"state": "ready", "signed_in": signed_in, "product": product, "version": version, "manage": changes, "links": links}),
            ))
        }
        Err(e) if e.status == StatusCode::UNAUTHORIZED && db.fixed.is_none() => Ok(Json(json!({"state": "sign_in"}))),
        Err(e) if e.status == StatusCode::UNAUTHORIZED => Err(Error::new(
            StatusCode::BAD_GATEWAY,
            "The database refuses the user of the config file",
        )),
        Err(e) if e.status == StatusCode::FORBIDDEN && !signed_in && !app.open => Ok(Json(json!({"state": "sign_in"}))),
        // (a user may read indices without being allowed to ask for the version)
        Err(e) if e.status == StatusCode::FORBIDDEN => Ok(Json(
            json!({"state": "ready", "signed_in": signed_in, "manage": changes, "links": links}),
        )),
        Err(e) => Err(e),
    }
}

fn closed() -> Error {
    Error::new(
        StatusCode::FORBIDDEN,
        "This database has no users, and Ryvista can be reached from other computers. \
         If everyone may read it, start Ryvista with --open-to-all",
    )
}

#[derive(Deserialize)]
struct Login {
    db: String,
    #[serde(default)]
    user: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    api_key: String,
}

async fn login(State(app): Shared, headers: HeaderMap, Body(l): Body<Login>) -> Answer {
    let db = app.db(&l.db)?;
    if db.fixed.is_some() {
        return Err(Error::new(
            StatusCode::BAD_REQUEST,
            "The user of this database is set in the config file",
        ));
    }
    let auth = if l.api_key.trim().is_empty() {
        db::basic(&l.user, &l.password)?
    } else {
        db::api_key(&l.api_key)?
    };
    // (a key is too long to be guessed)
    let who = l.api_key.trim().is_empty().then(|| (l.db.clone(), l.user.clone()));
    let mark = who.as_ref().map(|who| app.guesses.mark(who));
    let known = mark.as_ref().is_some_and(|m| app.marks(&headers).any(|x| x == m));
    let _try = match &who {
        Some(who) => Some(app.guesses.turn(app.guesses.number(who, known)).await?),
        None => None,
    };
    let places = if known { &db.door.known } else { &db.door.any };
    let turn = places.acquire().await.expect("it is never closed");
    let said = db
        .brief()
        .read(Some(&auth), Method::GET, "/_security/_authenticate", None)
        .await;
    drop(turn);
    match said {
        Ok(_) => (who.iter()).for_each(|who| app.guesses.right(app.guesses.number(who, known))),
        Err(e) if matches!(e.status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) => {
            who.iter().for_each(|who| app.guesses.wrong(who, known));
            // (slow enough to make guessing hopeless, on top of what the database does)
            tokio::time::sleep(Duration::from_millis(500)).await;
            return Err(Error::new(StatusCode::FORBIDDEN, "The database does not accept this"));
        }
        Err(e) if e.status == StatusCode::BAD_REQUEST => {
            return Err(Error::new(
                StatusCode::BAD_REQUEST,
                "This database has no users to sign in with",
            ));
        }
        Err(e) => return Err(e),
    }
    // (a database without users may accept any name)
    if !app.open && db.read(None, Method::GET, "/", None).await.is_ok() {
        return Err(closed());
    }
    let id = app.sessions.add(app.session(&headers), &l.db, auth);
    app.alerts.signed_in(&l.db);
    app.follows.signed_in(&l.db);
    let mut cookies = vec![(header::SET_COOKIE, app.cookie_of(&id))];
    if let Some(mark) = mark {
        let others = app.marks(&headers).filter(|m| *m != mark);
        let all: Vec<&str> = [mark.as_str()].into_iter().chain(others).take(KNOWN).collect();
        let text = format!("{}={}; Max-Age={KNOWN_FOR}", app.known_as(), all.join("."));
        cookies.push((header::SET_COOKIE, app.for_this_page(&text)));
    }
    Ok((AppendHeaders(cookies), Json(json!({}))).into_response())
}

#[derive(Deserialize)]
struct Logout {
    db: String,
}

async fn logout(State(app): Shared, headers: HeaderMap, Body(l): Body<Logout>) -> Json<Value> {
    if let Some(id) = app.session(&headers) {
        app.sessions.remove(id, &l.db);
    }
    Json(json!({}))
}

fn own(app: &App) -> Result<&Own, Error> {
    let none = || Error::new(StatusCode::NOT_FOUND, "The databases are set where Ryvista is started");
    app.own.as_ref().ok_or_else(none)
}

#[derive(Deserialize)]
struct Put {
    /// The name of the one that is changed.
    old: Option<String>,
    name: String,
    url: String,
    #[serde(default)]
    ssh: String,
    #[serde(default)]
    ca_cert: String,
    #[serde(default)]
    manage: bool,
}

async fn put_database(State(app): Shared, Body(p): Body<Put>) -> Result<Json<Value>, Error> {
    let own = own(&app)?;
    let mut d = Database {
        name: p.name.trim().into(),
        url: p.url.trim().into(),
        ssh: Some(p.ssh.trim()).filter(|s| !s.is_empty()).map(Into::into),
        ca_cert: Some(p.ca_cert.trim()).filter(|c| !c.is_empty()).map(Into::into),
        user: None,
        password_file: None,
        api_key_file: None,
        manage: p.manage,
    };
    config::check(&mut d)?;
    // (says what is wrong with the certificate before anything is kept)
    Db::new(&d)?;
    let was = own.databases().into_iter().find(|x| Some(&x.name) == p.old.as_ref());
    let name = d.name.clone();
    let same = |x: &Database| (&x.url, &x.ssh, &x.ca_cert) == (&d.url, &d.ssh, &d.ca_cert);
    let same = was.as_ref().is_some_and(same);
    own.put(p.old.as_deref(), d)?;
    if let Some(was) = was.filter(|x| x.name != name) {
        // what looks into it or writes into it knows it by its name
        let rename = |old: &str, new: &str| {
            own.rename_in_views(old, new)?;
            app.alerts.rename_database(old, new)?;
            app.follows.rename_database(old, new)
        };
        if let Err(e) = rename(&was.name, &name) {
            let _ = rename(&name, &was.name);
            let _ = own.put(Some(&name), was);
            return Err(e);
        }
        app.sessions.rename(&was.name, &name);
    }
    if !same {
        // (the password was for the address as it was)
        app.sessions.forget(&name);
    }
    app.reopen(Some(&name));
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
struct Gone {
    name: String,
    /// Someone was told what looks into it, and wants that to go too.
    #[serde(default)]
    with_all: bool,
}

async fn remove_database(State(app): Shared, Body(r): Body<Gone>) -> Result<Json<Value>, Error> {
    let own = own(&app)?;
    let (alerts, files) = (app.alerts.of_database(&r.name), app.follows.of_database(&r.name));
    if !r.with_all && !(alerts.is_empty() && files.is_empty()) {
        let (a, f) = (
            alerts.iter().map(|n| format!("the alert {n:?}")),
            files.iter().map(|n| format!("the log files {n}")),
        );
        let all: Vec<String> = a.chain(f).collect();
        let text = format!("It is used by {}", all.join(", "));
        return Err(Error::new(StatusCode::CONFLICT, text));
    }
    app.alerts.remove_database(&r.name)?;
    app.follows.remove_database(&r.name)?;
    own.remove(&r.name)?;
    app.sessions.forget(&r.name);
    app.reopen(None);
    Ok(Json(json!({})))
}

/// Keeps the searches and dashboards people gave a name.
async fn put_views(State(app): Shared, Body(all): Body<Vec<Link>>) -> Result<Json<Value>, Error> {
    own(&app)?.put_views(all)?;
    Ok(Json(json!({})))
}

/// Whether new versions are looked for, and whether one is ready.
async fn updates(State(app): Shared) -> Result<Json<Value>, Error> {
    let own = own(&app)?;
    let now = own.updates.now();
    Ok(Json(
        json!({"on": own.wants_updates(), "ready": now.ready, "note": now.note}),
    ))
}

#[derive(Deserialize)]
struct Want {
    on: bool,
}

async fn want_updates(State(app): Shared, Body(w): Body<Want>) -> Result<Json<Value>, Error> {
    own(&app)?.want_updates(w.on)?;
    updates(State(app)).await
}

/// Starts the new version. The answer comes only when that did not work, or just before the end of this program.
async fn restart(State(app): Shared) -> Result<Json<Value>, Error> {
    own(&app)?;
    let done = tokio::task::spawn_blocking(move || own(&app)?.updates.restart().map_err(Error::from));
    done.await.map_err(|e| e.to_string())??;
    Ok(Json(json!({})))
}

/// Keeps a file the page has made. A window has no downloads of its own.
async fn save_file(State(app): Shared, Path(name): Path<String>, request: Request) -> Result<Json<Value>, Error> {
    let failed = |e: std::io::Error| Error::new(StatusCode::BAD_REQUEST, format!("The file was not saved: {e}"));
    let (mut file, path) = own(&app)?.file(&name).map_err(failed)?;
    let mut parts = request.into_body().into_data_stream();
    while let Some(part) = parts.next().await {
        let written = part
            .map_err(std::io::Error::other)
            .and_then(|data| file.write_all(&data));
        if let Err(e) = written {
            drop(file);
            let _ = std::fs::remove_file(&path);
            return Err(failed(e));
        }
    }
    Ok(Json(json!({"path": path})))
}

async fn indices(Reader { db, auth }: Reader) -> Answer {
    db.pass(auth.as_ref(), Method::GET, "/_resolve/index/*", None).await
}

#[derive(Deserialize)]
struct Index {
    index: String,
}

async fn fields(Reader { db, auth }: Reader, Body(r): Body<Index>) -> Answer {
    let path = format!("/{}/_field_caps?fields=*", query::index_path(&r.index)?);
    db.pass(auth.as_ref(), Method::GET, &path, None).await
}

/// How the times of an index have to be written, where that was said.
async fn formats(Reader { db, auth }: Reader, Body(r): Body<Index>) -> Answer {
    let path = query::index_path(&r.index)?;
    let path = format!("/{path}/_mapping/field/*?filter_path=*.mappings.*.mapping.*.format");
    db.pass(auth.as_ref(), Method::GET, &path, None).await
}

/// The parts of an answer the page needs. (`error`: Ryntar up to 1.5.2 filters errors too.)
const HITS: &str =
    "error,timed_out,_shards.failed,_shards.failures.reason.reason,hits.hits._index,hits.hits._id,hits.hits.sort";

async fn search(Reader { db, auth }: Reader, Body(r): Body<Search>) -> Answer {
    let index = query::index_path(&r.scope.index)?;
    let path = format!("/_search?filter_path=pit_id,{HITS},hits.hits._source,hits.hits.fields");
    // (first of all: what is wrong with the question is said before anything is opened for it)
    let mut body = r.scope.dressed(r.body(""))?;
    if let Some(c) = &r.cursor {
        body["pit"]["id"] = c.pit.as_str().into();
        return db.pass(auth.as_ref(), Method::POST, &path, Some(body)).await;
    }
    let open = Pit::open(
        db.clone(),
        auth.clone(),
        format!("/{index}/_pit?keep_alive={}", query::KEEP),
    );
    // (a task of its own, which goes on when the page is gone: else nobody would know what to close)
    let mut pit = tokio::spawn(open).await.expect("it does not panic")?;
    body["pit"]["id"] = pit.id.as_str().into();
    let answer = db.pass(auth.as_ref(), Method::POST, &path, Some(body)).await?;
    // it belongs to the page when the page has all of the answer
    let (head, body) = answer.into_parts();
    let end = stream::poll_fn(move |_| {
        pit.id.clear();
        Poll::Ready(None)
    });
    let body = axum::body::Body::from_stream(body.into_data_stream().chain(end));
    Ok(Response::from_parts(head, body))
}

/// A point in time that was opened for a search. It is closed when nothing came of that, and not only after the two minutes the
/// database would wait.
struct Pit {
    db: Arc<Db>,
    auth: Option<HeaderValue>,
    /// Empty when there is nothing to close.
    id: String,
}

impl Pit {
    async fn open(db: Arc<Db>, auth: Option<HeaderValue>, path: String) -> Result<Self, Error> {
        let v = db.read(auth.as_ref(), Method::POST, &path, None).await?;
        let id = v["id"].as_str().unwrap_or_default().to_string();
        Ok(Self { db, auth, id })
    }
}

impl Drop for Pit {
    fn drop(&mut self) {
        let (db, auth, id) = (self.db.clone(), self.auth.take(), std::mem::take(&mut self.id));
        if !id.is_empty()
            && let Ok(now) = tokio::runtime::Handle::try_current()
        {
            now.spawn(async move {
                let _ = db
                    .read(auth.as_ref(), Method::DELETE, "/_pit", Some(json!({"id": id})))
                    .await;
            });
        }
    }
}

async fn histogram(Reader { db, auth }: Reader, Body(r): Body<Histogram>) -> Answer {
    let path = query::counts(&r.scope)?;
    db.pass(auth.as_ref(), Method::POST, &path, Some(r.scope.dressed(r.body()?)?))
        .await
}

async fn values(Reader { db, auth }: Reader, Body(r): Body<Values>) -> Answer {
    let path = query::counts(&r.scope)?;
    db.pass(auth.as_ref(), Method::POST, &path, Some(r.scope.dressed(r.body())?))
        .await
}

async fn spread(Reader { db, auth }: Reader, Body(r): Body<Spread>) -> Answer {
    let path = query::counts(&r.scope)?;
    db.pass(auth.as_ref(), Method::POST, &path, Some(r.scope.dressed(r.body()?)?))
        .await
}

async fn places(State(app): Shared, Reader { db, auth }: Reader, Body(r): Body<Places>) -> Answer {
    let path = query::counts(&r.scope)?;
    let body = Some(r.scope.dressed(r.body()?)?);
    match r.last()? {
        None => db.pass(auth.as_ref(), Method::POST, &path, body).await,
        Some(last) => {
            let answer = db.long(auth.as_ref(), Method::POST, &path, body).await?;
            // (such an answer is taken apart here, and takes many times its length. A slow database has no place for this)
            let _turn = app.formulas.acquire().await.expect("it is never closed");
            let v = db::parsed(&answer)?;
            drop(answer);
            Ok(Json(last(v)).into_response())
        }
    }
}

async fn chart(State(app): Shared, Reader { db, auth }: Reader, Body(r): Body<Chart>) -> Answer {
    let path = query::counts(&r.scope)?;
    let body = Some(r.scope.dressed(r.body()?)?);
    match r.last()? {
        None => db.pass(auth.as_ref(), Method::POST, &path, body).await,
        Some(last) => {
            let answer = db.long(auth.as_ref(), Method::POST, &path, body).await?;
            // (such an answer is taken apart here, and takes many times its length. A slow database has no place for this)
            let _turn = app.formulas.acquire().await.expect("it is never closed");
            let v = db::parsed(&answer)?;
            drop(answer);
            Ok(Json(last(v)).into_response())
        }
    }
}

/// The health of the database, its indices or its nodes.
async fn overview(Reader { db, auth }: Reader, Path((_, part)): Path<(String, String)>) -> Answer {
    let path = match part.as_str() {
        "health" => "/_cluster/health",
        "indices" => "/_cat/indices?format=json&bytes=b&h=index,health,status,pri,rep,docs.count,store.size",
        "nodes" => "/_cat/nodes?format=json&h=name,version,heap.percent,disk.used_percent,cpu,uptime",
        _ => return Err(Error::new(StatusCode::NOT_FOUND, "There is nothing here")),
    };
    db.pass(auth.as_ref(), Method::GET, path, None).await
}

#[derive(Deserialize)]
struct Ask {
    method: String,
    path: String,
    body: Option<Value>,
}

/// The one way to change something in a database.
async fn manage(Editor(Reader { db, auth }): Editor, Body(action): Body<Action>) -> Result<Json<Value>, Error> {
    action.run(&db, auth.as_ref(), &db::who(auth.as_ref())).await.map(Json)
}

async fn load(State(app): Shared, Editor(Reader { db, auth }): Editor, request: Request) -> Result<Json<Value>, Error> {
    // (documents are not taken apart here, so there may be as many as fit)
    let piece: Piece = read(&bytes(request, &app).await?)?;
    piece.run(&db, auth.as_ref(), &db::who(auth.as_ref())).await.map(Json)
}

async fn managed(Editor(r): Editor, Path((_, what)): Path<(String, String)>) -> Answer {
    r.list(&what, "").await
}

async fn managed_of(Editor(r): Editor, Path((_, what, of)): Path<(String, String, String)>) -> Answer {
    r.list(&what, &of).await
}

impl Reader {
    async fn list(&self, what: &str, of: &str) -> Answer {
        let path = manage::list(what, of)?;
        self.db.pass(self.auth.as_ref(), Method::GET, &path, None).await
    }
}

async fn esql(State(app): Shared, Reader { db, auth }: Reader, Body(r): Body<Esql>) -> Answer {
    if !app.console {
        return Err(Error::new(StatusCode::FORBIDDEN, "ES|QL is switched off here"));
    }
    let path = "/_query?filter_path=error,columns,values,is_partial,took";
    db.brief()
        .pass(auth.as_ref(), Method::POST, path, Some(r.body()?))
        .await
}

/// A request people wrote themselves. What the database answers is shown as it is, also when it is an error.
async fn ask(State(app): Shared, Reader { db, auth }: Reader, Body(r): Body<Ask>) -> Answer {
    if !app.console {
        return Err(Error::new(StatusCode::FORBIDDEN, "The console is switched off here"));
    }
    let (method, path) = console::check(&r.method, &r.path, r.body.as_ref())?;
    db.brief().show(auth.as_ref(), method, &path, r.body).await
}

async fn ids(Reader { db, auth }: Reader, Body(r): Body<Scope>) -> Answer {
    let path = format!("/{}/_search?filter_path={HITS}", query::index_path(&r.index)?);
    db.pass(auth.as_ref(), Method::POST, &path, Some(r.dressed(query::ids(&r)?)?))
        .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Trying {
    scope: Scope,
    computed: Computed,
}

/// What a computed field would be in some documents, before it is taken.
async fn computed(Reader { db, auth }: Reader, Body(r): Body<Trying>) -> Result<Json<Value>, Error> {
    let (kind, _) = r.computed.script()?;
    let path = format!(
        "/{}/_search?filter_path=hits.hits.fields",
        query::index_path(&r.scope.index)?
    );
    let v = db
        .read_long(
            auth.as_ref(),
            Method::POST,
            &path,
            Some(query::trying(&r.scope, &r.computed)?),
        )
        .await?;
    let all = v["hits"]["hits"].as_array().cloned().unwrap_or_default();
    // (only to look at)
    let cut = |v: &Value| match v {
        Value::String(s) if s.len() > 1000 => s.chars().take(300).chain(['…']).collect::<String>().into(),
        v => v.clone(),
    };
    let values = all
        .iter()
        .map(|h| &h["fields"][&r.computed.name][0])
        .filter(|v| !v.is_null())
        .map(cut);
    Ok(Json(json!({"type": kind, "values": values.collect::<Vec<_>>()})))
}

async fn drawn(Reader { db, auth }: Reader, Body(r): Body<Drawn>) -> Answer {
    let index = query::index_path(&r.scope.index)?;
    let path = format!("/{index}/_search?filter_path=timed_out,_shards.failed,hits.total,hits.hits.fields");
    db.pass(auth.as_ref(), Method::POST, &path, Some(r.scope.dressed(r.body())?))
        .await
}

async fn docs(Reader { db, auth }: Reader, Body(r): Body<Docs>) -> Answer {
    let index = query::index_path(&r.index)?;
    let path = format!("/{index}/_search?filter_path={HITS},hits.hits._source,hits.hits.fields");
    db.pass(auth.as_ref(), Method::POST, &path, Some(r.body()?)).await
}

#[derive(Deserialize)]
struct Close {
    pit: String,
}

/// Gives back the point in time of a search the page has left. Without it the database does so after two minutes.
async fn close(Reader { db, auth }: Reader, Body(r): Body<Close>) -> Answer {
    db.pass(auth.as_ref(), Method::DELETE, "/_pit", Some(json!({"id": r.pit})))
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Who knows the password does not wait for what others tried long ago.
    #[tokio::test(start_paused = true)]
    async fn old_guesses_hold_nobody_up() {
        let g = Guesses::default();
        let ann = ("db".to_string(), "ann".to_string());
        let waits = async || {
            let began = tokio::time::Instant::now();
            drop(g.turn(g.number(&ann, false)).await.unwrap());
            began.elapsed().as_secs()
        };
        (0..8).for_each(|_| g.wrong(&ann, false));
        assert_eq!(waits().await, 10);
        assert_eq!(waits().await, 0);
        g.wrong(&ann, false);
        tokio::time::advance(Duration::from_secs(4)).await;
        assert_eq!(waits().await, 6);
        g.wrong(&ann, false);
        tokio::time::advance(FORGOTTEN).await;
        assert_eq!(waits().await, 0);
    }

    /// A change of one database leaves the connections of the others alone, and the one that was saved is tried at once.
    #[tokio::test]
    async fn the_other_databases_stay_as_they_are() {
        let folder = std::env::temp_dir().join(format!("ryvista-list-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let own = Own::read(folder.join("desktop.json"), folder.clone()).unwrap();
        let alerts = Alerts::read(folder.join("alerts.json")).unwrap();
        let follows = Follows::read(folder.join("follow.json"), folder.join("places.json")).unwrap();
        let app = Arc::new(crate::desktop(own, alerts, follows));
        let save = async |name: &str, old: Option<&str>| {
            let p = json!({"old": old, "name": name, "url": "http://localhost:1", "ssh": "me@web"});
            let p = serde_json::from_value(p).unwrap();
            let _ = put_database(State(app.clone()), Body(p)).await.unwrap();
            app.db(name).unwrap()
        };
        let a = save("a", None).await;
        let b = save("b", None).await;
        assert!(Arc::ptr_eq(&a, &app.db("a").unwrap()));
        assert!(!Arc::ptr_eq(&a, &save("a", Some("a")).await));
        assert!(Arc::ptr_eq(&b, &app.db("b").unwrap()));
        // (Windows keeps a folder in which a file is still open, and the lists of this program are)
        drop((a, b, app));
        let _ = std::fs::remove_dir_all(folder);
    }
}
