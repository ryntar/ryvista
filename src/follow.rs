//! Log files of this computer that are followed: what is written into them goes into an index, for as long as this program
//! runs. In the desktop program people choose them in the window; elsewhere they are in the config file, and the page only
//! shows them.
//!
//! Each line gets there once: a document has the name of its file and its place as its own name, so what is sent a second
//! time, after a connection that broke or a program that was stopped, is there already.
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, HeaderValue, Method, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::{sync::Notify, task::JoinSet};

use crate::{
    alerts::now,
    db::{Db, Error},
    keep, lines,
    manage::own_index,
    places::{self, Pattern, Piece, Places},
    server::{App, Body},
};

/// How often the files are looked at.
const EVERY: Duration = Duration::from_secs(1);
/// How often the places are kept on the disk.
const KEEP: Duration = Duration::from_secs(5);
/// After something went wrong the next try waits longer and longer, up to this.
const WAIT: Duration = Duration::from_secs(30);
/// How often old documents are deleted, and the index is looked at.
const CLEAN: Duration = Duration::from_secs(3600);
const CHECK: Duration = Duration::from_secs(60);
/// Documents of one request.
const DOCS: usize = 1000;
/// So many pieces of a file are read before the others have their turn.
const TURN: usize = 16;
const REASONS: usize = 5;
/// Files the page shows.
const SHOWN: usize = 100;
/// Entries of a folder the page shows.
const ENTRIES: usize = 1000;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Follow {
    pub on: bool,
    pub db: String,
    /// A file, a folder, or names with a * in a folder.
    pub path: String,
    pub index: String,
    /// What was in the files before is read too.
    pub from_start: bool,
    /// Documents that are older are deleted. None: they stay.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u32>,
}

impl Follow {
    pub fn check(&self) -> Result<Pattern, String> {
        own_index(&self.index)?;
        let plain = !self.index.contains(['*', ',']) && self.index == self.index.to_lowercase();
        if self.index.trim().is_empty() || !plain {
            return Err("Write the name of one index, in small letters".into());
        }
        if self.keep_days.is_some_and(|n| !(1..=36_500).contains(&n)) {
            return Err("Write for how many days the documents are kept".into());
        }
        Pattern::of(&self.path)
    }

    fn key(&self) -> String {
        key(&self.db, &self.index, &self.path)
    }
}

/// The same files into the same index are there once.
fn key(db: &str, index: &str, path: &str) -> String {
    format!("{db}\n{index}\n{path}")
}

#[derive(Serialize, Clone, Default, Debug)]
struct Status {
    /// Why nothing goes on.
    error: String,
    /// More files fit than are followed.
    more: usize,
    /// Documents the database took only as a line of text, and why.
    plain: u64,
    reasons: Vec<String>,
    /// Documents that were too old to be kept.
    old: u64,
    /// When something was written the last time.
    last: i64,
}

#[derive(Clone, Copy, PartialEq)]
enum Wish {
    Forget,
    Again,
}

#[derive(Default)]
pub struct Follows {
    /// The file the list is kept in, where it can be changed.
    path: Option<PathBuf>,
    /// The file with how far each log was read.
    state: Option<PathBuf>,
    kept: Mutex<Vec<Follow>>,
    places: Mutex<HashMap<String, Places>>,
    now: Mutex<HashMap<String, Status>>,
    dirty: AtomicBool,
    /// What waits until nobody reads: places that are forgotten, or begin anew.
    wishes: Mutex<Vec<(String, Wish)>>,
    changed: Notify,
}

impl Follows {
    /// Those of the config file.
    pub fn fixed(follows: Vec<Follow>, state: Option<PathBuf>) -> Result<Self, String> {
        Self::of(None, state, follows)
    }

    /// Those people change in the window of the desktop program.
    pub fn read(path: PathBuf, state: PathBuf) -> Result<Self, String> {
        let kept = keep::read(&path)?;
        Self::of(Some(path), Some(state), kept)
    }

    fn of(path: Option<PathBuf>, state: Option<PathBuf>, kept: Vec<Follow>) -> Result<Self, String> {
        let mut places: HashMap<String, Places> = match &state {
            Some(state) => keep::read(state)?,
            None => HashMap::new(),
        };
        let keys: HashSet<String> = kept.iter().map(Follow::key).collect();
        places.retain(|k, _| keys.contains(k));
        let all = Self {
            path,
            state,
            kept: Mutex::new(kept),
            places: Mutex::new(places),
            ..Default::default()
        };
        // (told at the start, and not when the first line has come)
        if !keys.is_empty() {
            all.dirty.store(true, Ordering::Relaxed);
            all.save()?;
        }
        Ok(all)
    }

    pub fn any(&self) -> bool {
        self.path.is_some() || !self.kept.lock().unwrap().is_empty()
    }

    /// Whether something is being followed right now.
    pub fn running(&self) -> bool {
        self.kept.lock().unwrap().iter().any(|f| f.on)
    }

    /// Someone signed in: what waited for it goes on at once.
    pub fn signed_in(&self, db: &str) {
        if self.kept.lock().unwrap().iter().any(|f| f.on && f.db == db) {
            self.changed.notify_one();
        }
    }

    /// The file of the list, where people may change it.
    fn changeable(&self) -> Result<&PathBuf, Error> {
        let text = "The files that are followed are set in the config file of Ryvista";
        self.path
            .as_ref()
            .ok_or_else(|| Error::new(StatusCode::NOT_FOUND, text))
    }

    fn change(&self, f: impl FnOnce(&mut Vec<Follow>) -> Result<(), String>) -> Result<(), Error> {
        let path = self.changeable()?;
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        f(&mut next)?;
        keep::write(path, &next, false)?;
        *kept = next;
        drop(kept);
        self.changed.notify_one();
        Ok(())
    }

    /// Only when no task is running: each has the places for itself while it reads.
    fn grant(&self) {
        let mut places = self.places.lock().unwrap();
        for (key, wish) in self.wishes.lock().unwrap().drain(..) {
            match places.get_mut(&key) {
                Some(p) if wish == Wish::Again => p.again(),
                _ => drop(places.remove(&key)),
            }
            self.now.lock().unwrap().remove(&key);
            self.dirty.store(true, Ordering::Relaxed);
        }
    }

    fn wish(&self, key: String, wish: Wish) {
        self.wishes.lock().unwrap().push((key, wish));
        self.changed.notify_one();
    }

    /// Writes down how far the files were read.
    pub fn save(&self) -> Result<(), String> {
        let Some(state) = &self.state else { return Ok(()) };
        let places = self.places.lock().unwrap();
        if self.dirty.swap(false, Ordering::Relaxed) {
            keep::write(state, &*places, false).inspect_err(|_| self.dirty.store(true, Ordering::Relaxed))?;
        }
        Ok(())
    }

    fn put(&self, key: &str, places: &Places) {
        self.places.lock().unwrap().insert(key.into(), places.clone());
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn status(&self, key: &str, f: impl FnOnce(&mut Status)) {
        f(self.now.lock().unwrap().entry(key.into()).or_default());
    }
}

pub async fn run(app: Arc<App>) {
    loop {
        let all: Vec<Follow> = app
            .follows
            .kept
            .lock()
            .unwrap()
            .iter()
            .filter(|f| f.on)
            .cloned()
            .collect();
        let mut tasks = JoinSet::new();
        for f in all {
            tasks.spawn(one(app.clone(), f));
        }
        loop {
            tokio::select! {
                _ = app.follows.changed.notified() => break,
                _ = tokio::time::sleep(KEEP) => if let Err(e) = app.follows.save() {
                    eprintln!("ryvista: {e}");
                },
            }
        }
        // (what was being sent is sent again, and is there once all the same)
        tasks.shutdown().await;
        app.follows.grant();
    }
}

/// Follows for ever.
async fn one(app: Arc<App>, f: Follow) {
    let key = f.key();
    let mut wait = EVERY;
    let mut checked: Option<Instant> = None;
    let mut cleaned: Option<Instant> = None;
    loop {
        let pass = pass(&app, &f, &key, &mut checked, &mut cleaned).await;
        let error = pass.err().unwrap_or_default();
        wait = if error.is_empty() { EVERY } else { (wait * 2).min(WAIT) };
        app.follows.status(&key, |s| s.error = error);
        tokio::time::sleep(wait).await;
    }
}

/// Reads and sends everything that is there now.
async fn pass(
    app: &App,
    f: &Follow,
    key: &str,
    checked: &mut Option<Instant>,
    cleaned: &mut Option<Instant>,
) -> Result<(), String> {
    let text = |e: Error| match e.status {
        StatusCode::UNAUTHORIZED if app.own.is_some() => format!("Sign in to {} first", f.db),
        StatusCode::UNAUTHORIZED => format!("{} needs a user in the config file", f.db),
        _ => e.message,
    };
    let pattern = f.check()?;
    let mut places = app.follows.places.lock().unwrap().get(key).cloned().unwrap_or_default();
    let from_start = f.from_start;
    // (a disk may be far away, and slow)
    let looked = blocking(move || {
        let r = places.look(&pattern, from_start, now());
        (places, r)
    });
    let (mut places, looked) = looked.await;
    let (came, more) = looked?;
    app.follows.status(key, |s| s.more = more);
    app.follows.places.lock().unwrap().insert(key.into(), places.clone());
    if came {
        // the names of the documents have to be known before the first of them is sent
        app.follows.dirty.store(true, Ordering::Relaxed);
        app.follows.save()?;
    }
    let due = |t: &Option<Instant>, every| t.is_none_or(|t| t.elapsed() >= every);
    let reading = places.files.iter().any(|t| t.left() > 0);
    if !reading && !(f.keep_days.is_some() && due(cleaned, CLEAN)) {
        return Ok(());
    }
    let db = app.at_work(&f.db).map_err(text)?;
    if app.own.is_some() && !db.manage {
        return Err(format!(
            "Changes are switched off for {}. Switch them on under \"Databases\"",
            f.db
        ));
    }
    let auth = app.own.as_ref().and_then(|_| app.sessions.any(&f.db));
    let auth = auth.as_ref();
    if let Some(days) = f.keep_days.filter(|_| due(cleaned, CLEAN)) {
        *cleaned = Some(Instant::now());
        // (an index that is not there yet has nothing old)
        match clean(&db, auth, f, days).await {
            Err(e) if e.status != StatusCode::NOT_FOUND => return Err(text(e)),
            _ => {}
        }
    }
    loop {
        let mut more = false;
        for i in 0..places.files.len() {
            for turn in 0..=TURN {
                if turn == TURN {
                    more = true;
                    break;
                }
                let mut file = places.files[i].clone();
                let (file, read) = blocking(move || {
                    let r = file.read();
                    (file, r)
                })
                .await;
                places.files[i] = file;
                let mut piece = match read {
                    Ok(Some(p)) => p,
                    Ok(None) => break,
                    // (the others go on, and this one is tried again)
                    Err(e) => {
                        places.files[i].trouble = e;
                        break;
                    }
                };
                places.files[i].trouble.clear();
                let all = piece.docs.len();
                if let Some(days) = f.keep_days {
                    let oldest = lines::moment(now() - i64::from(days) * 86_400_000);
                    piece.docs.retain(|r| r.at >= oldest);
                }
                let old = (all - piece.docs.len()) as u64;
                if due(checked, CHECK) {
                    ensure(&db, auth, &f.index).await.map_err(text)?;
                    *checked = Some(Instant::now());
                }
                if places.files[i].starts(&piece) {
                    app.follows.put(key, &places);
                    app.follows.save()?;
                }
                let (path, token) = (places.files[i].path.clone(), places.files[i].token.clone());
                let sent = match send(&db, auth, f, &path, &token, &piece).await {
                    Ok(s) => s,
                    Err(e) => {
                        // (the index may be gone)
                        *checked = None;
                        return Err(text(e));
                    }
                };
                let n = piece.docs.len() as u64;
                places.written += n - sent.failed;
                places.failed += sent.failed;
                places.files[i].done(piece);
                app.follows.put(key, &places);
                app.follows.status(key, |s| {
                    s.error.clear();
                    s.plain += sent.plain;
                    s.old += old;
                    if n > 0 {
                        s.last = now();
                    }
                    for r in sent.reasons {
                        if s.reasons.len() < REASONS && !s.reasons.contains(&r) {
                            s.reasons.push(r);
                        }
                    }
                });
            }
        }
        app.follows.places.lock().unwrap().insert(key.into(), places.clone());
        if !more {
            return Ok(());
        }
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("reading a file does not panic")
}

/// Makes the index when it is not there.
async fn ensure(db: &Db, auth: Option<&HeaderValue>, index: &str) -> Result<(), Error> {
    let index = own_index(index)?;
    let there = format!("/{index}/_mapping?filter_path=*.mappings.dynamic");
    match db.read(auth, Method::GET, &there, None).await {
        Err(e) if e.status == StatusCode::NOT_FOUND => {}
        // (a user may write documents and not be allowed to ask for this)
        Err(e) if e.status == StatusCode::FORBIDDEN => return Ok(()),
        r => return r.map(drop),
    }
    match db
        .read(auth, Method::PUT, &format!("/{index}"), Some(lines::mapping()))
        .await
    {
        // (someone else was faster, or a template makes a data stream of it with the first document)
        Err(e)
            if e.status == StatusCode::BAD_REQUEST
                && (e.message.contains("exists") || e.message.contains("data stream")) =>
        {
            Ok(())
        }
        r => r.map(drop),
    }
}

/// Deletes what these files wrote, and nobody else, when it is too old.
async fn clean(db: &Db, auth: Option<&HeaderValue>, f: &Follow, days: u32) -> Result<(), Error> {
    let path = format!(
        "/{}/_delete_by_query?conflicts=proceed&wait_for_completion=false",
        own_index(&f.index)?
    );
    let query = json!({"query": {"bool": {"filter": [
        {"term": {"ryvista.follow": f.path}},
        {"range": {"@timestamp": {"lt": format!("now-{days}d")}}},
    ]}}});
    db.read(auth, Method::POST, &path, Some(query)).await.map(drop)
}

#[derive(Default)]
struct Sent {
    plain: u64,
    failed: u64,
    reasons: Vec<String>,
}

/// Sends a piece. An error means that it has to be sent again.
async fn send(
    db: &Db,
    auth: Option<&HeaderValue>,
    f: &Follow,
    path: &Path,
    token: &str,
    piece: &Piece,
) -> Result<Sent, Error> {
    let from = json!({"follow": f.path, "file": path.to_string_lossy()});
    let mut sent = Sent::default();
    for docs in piece.docs.chunks(DOCS) {
        // (with the line in it: another line in the same place is another document)
        let id = |r: &lines::Record| format!("{token}-{:x}-{:x}", piece.from + r.start as u64, r.sum as u32);
        let whole = docs.iter().map(|r| {
            let mut doc = r.doc.clone();
            doc.insert("ryvista".into(), from.clone());
            (id(r), doc)
        });
        let refused = bulk(db, auth, &f.index, whole).await?;
        if refused.is_empty() {
            continue;
        }
        // what the database does not take as it is can be found as a line of text at least
        let plain = refused.iter().map(|(i, _)| {
            let r = &docs[*i];
            let text = r.raw.clone().or_else(|| Some(r.doc.get("message")?.as_str()?.into()));
            let mut doc = Map::new();
            doc.insert("@timestamp".into(), r.at.clone().into());
            doc.insert("message".into(), text.unwrap_or_default().into());
            doc.insert("ryvista".into(), from.clone());
            (id(r), doc)
        });
        let lost = bulk(db, auth, &f.index, plain).await?;
        sent.failed += lost.len() as u64;
        sent.plain += (refused.len() - lost.len()) as u64;
        for (_, why) in refused {
            if sent.reasons.len() < REASONS && !sent.reasons.contains(&why) {
                sent.reasons.push(why);
            }
        }
    }
    Ok(sent)
}

/// Writes documents that are not there yet. Gives those the database will never take, and why.
async fn bulk(
    db: &Db,
    auth: Option<&HeaderValue>,
    index: &str,
    docs: impl Iterator<Item = (String, Map<String, Value>)>,
) -> Result<Vec<(usize, String)>, Error> {
    let mut body = Vec::new();
    for (id, doc) in docs {
        serde_json::to_writer(&mut body, &json!({"create": {"_id": id}})).expect("plain data");
        body.push(b'\n');
        serde_json::to_writer(&mut body, &doc).expect("plain data");
        body.push(b'\n');
    }
    let filter = "errors,items.*.status,items.*.error.reason,items.*.error.caused_by.reason";
    let answer = db
        .write(
            auth,
            &format!("/{}/_bulk?filter_path={filter}", own_index(index)?),
            body,
        )
        .await?;
    let bad = |text: String| Error::new(StatusCode::BAD_GATEWAY, text);
    let Some(errors) = answer["errors"].as_bool() else {
        return Err(bad("The database did not say what it wrote".into()));
    };
    if !errors {
        return Ok(Vec::new());
    }
    let mut refused = Vec::new();
    for (i, item) in answer["items"].as_array().into_iter().flatten().enumerate() {
        let item = &item["create"];
        match item["status"].as_u64() {
            // (409: it is there already)
            Some(200..=299 | 409) => {}
            Some(400) => refused.push((i, crate::load::why_not(&item["error"]))),
            _ => return Err(bad(crate::load::why_not(&item["error"]))),
        }
    }
    Ok(refused)
}

type Shared = State<Arc<App>>;
type Reply = Result<Json<Value>, Error>;

/// The files that are followed into databases this person may read.
pub async fn list(State(app): Shared, headers: HeaderMap) -> Json<Value> {
    let all = app.follows.kept.lock().unwrap().clone();
    let (places, now) = (app.follows.places.lock().unwrap(), app.follows.now.lock().unwrap());
    let one = |f: &Follow| {
        let key = f.key();
        let p = places.get(&key);
        let there = || p.into_iter().flat_map(Places::there);
        let mut files: Vec<_> = there().collect();
        files.sort_by_key(|t| (t.note.is_empty() && t.trouble.is_empty(), std::cmp::Reverse(t.left())));
        let files: Vec<Value> = files[..files.len().min(SHOWN)]
            .iter()
            .map(|t| json!({"path": t.path, "size": t.len, "left": t.left(), "note": if t.note.is_empty() { &t.trouble } else { &t.note }}))
            .collect();
        let status = now.get(&key).cloned().unwrap_or_default();
        json!({"follow": f, "status": status, "files": files, "count": there().count(),
            "left": there().map(places::Place::left).sum::<u64>(),
            "written": p.map_or(0, |p| p.written), "failed": p.map_or(0, |p| p.failed)})
    };
    let follows: Vec<Value> = (all.iter())
        .filter(|f| app.own.is_some() || app.with(&f.db, &headers).is_ok())
        .map(one)
        .collect();
    Json(json!({"follows": follows, "changeable": app.follows.path.is_some()}))
}

#[derive(Deserialize)]
pub struct Named {
    db: String,
    path: String,
    index: String,
}

impl Named {
    fn key(&self) -> String {
        key(&self.db, &self.index, &self.path)
    }
}

#[derive(Deserialize)]
pub struct Put {
    #[serde(flatten)]
    follow: Follow,
    /// Someone was asked, and wants to lose what is older.
    #[serde(default)]
    delete_older: bool,
}

impl Follow {
    /// Whether documents that `old` keeps would be deleted by this one.
    fn keeps_less(&self, old: &Self) -> bool {
        let days = |f: &Self| f.keep_days.unwrap_or(u32::MAX);
        days(self) < days(old)
    }
}

/// Adds one, or puts it in the place of the one with the same files and the same index.
pub async fn put(State(app): Shared, Body(p): Body<Put>) -> Reply {
    let (mut f, sure) = (p.follow, p.delete_older);
    // (first of all: nobody learns from a server what files it has)
    app.follows.changeable()?;
    f.path = f.path.trim().into();
    f.index = f.index.trim().into();
    let f = blocking(move || f.check().map(|_| f)).await?;
    if f.on && !app.db(&f.db)?.manage {
        let text = "Changes are switched off for this database";
        return Err(Error::new(StatusCode::FORBIDDEN, text));
    }
    app.follows.change(|all| {
        match all.iter_mut().find(|x| x.key() == f.key()) {
            // (in the one place where it is changed: no way of the page deletes documents by the way)
            Some(x) if !sure && f.keeps_less(x) => {
                return Err(
                    "These files are followed already, and their documents are kept longer. \
                            Change that in the list, where you see what would be deleted"
                        .into(),
                );
            }
            Some(x) => *x = f,
            None => all.push(f),
        }
        Ok(())
    })?;
    Ok(Json(json!({})))
}

/// Follows no longer. The documents stay.
pub async fn remove(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.follows.change(|all| {
        all.retain(|f| f.key() != n.key());
        Ok(())
    })?;
    app.follows.wish(n.key(), Wish::Forget);
    Ok(Json(json!({})))
}

/// Reads the files from their beginning, for an index that was deleted. Documents that are there stay as they are.
pub async fn again(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.follows.change(|_| Ok(()))?;
    app.follows.wish(n.key(), Wish::Again);
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Look {
    /// Empty: where people begin.
    #[serde(default)]
    path: String,
}

/// Folders and files of this computer, for the window of the desktop program only.
pub async fn look(State(app): Shared, Body(l): Body<Look>) -> Reply {
    if app.own.is_none() {
        return Err(Error::new(StatusCode::NOT_FOUND, "There is nothing here"));
    }
    Ok(Json(blocking(move || looked(&l.path)).await?))
}

fn looked(text: &str) -> Result<Value, String> {
    let home = std::env::home_dir();
    if text.trim().is_empty() {
        let mut usual: Vec<PathBuf> = Vec::new();
        for f in ["Library/Logs", "logs", ".pm2/logs", "Downloads", "Documents"] {
            usual.extend(home.iter().map(|h| h.join(f)));
        }
        usual.extend(["/var/log", "/opt/homebrew/var/log", "/usr/local/var/log"].map(PathBuf::from));
        usual.extend(home);
        usual.retain(|p| p.is_dir());
        return Ok(json!({"usual": usual}));
    }
    let path = places::full(text)?;
    if !path.is_dir() {
        let (files, bytes, docs, note) = Places::preview(&Pattern::of(text)?)?;
        let docs: Vec<_> = docs.into_iter().map(|r| r.doc).collect();
        return Ok(json!({"path": path, "files": files, "bytes": bytes, "docs": docs, "note": note}));
    }
    let wrong = |e: std::io::Error| places::told(&e);
    let (mut folders, mut files) = (Vec::new(), Vec::new());
    for entry in std::fs::read_dir(&path).map_err(wrong)?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // (the folder behind a link too)
        let Ok(m) = std::fs::metadata(entry.path()) else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        if m.is_dir() {
            folders.push(name);
        } else if m.is_file() && !places::packed(&name) {
            let changed = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            files.push((changed.map_or(0, |t| t.as_millis() as i64), name, m.len()));
        }
    }
    folders.sort_by_key(|n| n.to_lowercase());
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let more = folders.len().saturating_sub(ENTRIES) + files.len().saturating_sub(ENTRIES);
    folders.truncate(ENTRIES);
    files.truncate(ENTRIES);
    let (fit, bytes, docs, note) = Places::preview(&Pattern::of(text)?)?;
    let docs: Vec<_> = docs.into_iter().map(|r| r.doc).collect();
    let files: Vec<Value> = (files.iter())
        .map(|(changed, name, size)| json!({"name": name, "size": size, "changed": changed}))
        .collect();
    Ok(
        json!({"path": path, "up": path.parent(), "folders": folders, "entries": files, "more": more,
        "files": fit, "bytes": bytes, "docs": docs, "note": note}),
    )
}
