//! Log files of this computer that are followed: what is written into them goes into an index, for as long as this program
//! runs. In the desktop program people choose them in the window; elsewhere they are in the config file, and the page only
//! shows them.
//!
//! Each line gets there once: a document has the name of its file and its place as its own name, so what is sent a second
//! time, after a connection that broke or a program that was stopped, is there already.
use std::{
    collections::{HashMap, HashSet},
    fs::File,
    path::PathBuf,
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
/// The most bytes of one request. A proxy in front of the database may take less: then half of it is tried, and so on.
const ROOM: usize = 4 << 20;
/// What is known of files that are followed no longer is kept so long.
const LEFT: i64 = 365 * 86_400_000;
/// So many pieces of a file are read before the others have their turn, and fewer when the database is slow.
const TURN: usize = 16;
const REASONS: usize = 5;
/// So many files are looked at each second in any case.
const MANY: usize = 200;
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

    pub fn key(&self) -> String {
        key(&self.db, &self.index, &self.path)
    }
}

/// The same files into the same index are there once, however their path is written.
fn key(db: &str, index: &str, path: &str) -> String {
    format!("{db}\n{index}\n{}", places::tidy(path))
}

/// The key that stands in a file, as it is made now.
fn key_again(old: &str) -> String {
    match old.splitn(3, '\n').collect::<Vec<_>>()[..] {
        [db, index, path] => key(db, index, path),
        _ => old.into(),
    }
}

/// Which database it is, whatever someone calls it.
pub fn home(url: &str, ssh: Option<&str>) -> u64 {
    lines::number(format!("{}\n{}", url.trim_end_matches('/'), ssh.unwrap_or_default()).as_bytes())
}

#[derive(Serialize, Clone, Default, Debug)]
struct Status {
    /// Why nothing goes on.
    error: String,
    /// More files fit than are followed.
    more: usize,
    /// Links that lead to files of someone else.
    links: usize,
    /// Documents the database took only as a line of text, and why.
    plain: u64,
    reasons: Vec<String>,
    /// Documents that were too old to be kept.
    old: u64,
    /// When something was written the last time.
    last: i64,
}

/// What waits until nobody reads, as each task has its places for itself while it runs.
enum Wish {
    /// Followed no longer.
    Leave,
    /// Followed once more: from the beginning, or from now on.
    Back(bool),
    Again,
    /// It has another key now.
    Move(String),
}

type Wishes = Vec<(String, Wish)>;

#[derive(Default)]
pub struct Follows {
    /// The file the list is kept in, where it can be changed.
    path: Option<PathBuf>,
    /// The file with how far each log was read.
    state: Option<PathBuf>,
    /// Only one writes it at a time.
    saving: Mutex<()>,
    /// And only one program: two would each read every new file, and write over what the other one knows.
    held: Mutex<Option<File>>,
    /// What people have to know about the list, when it could not be read.
    pub lost: Option<String>,
    pub trouble: keep::Trouble,
    /// Where the databases of the config file are, by their names.
    homes: HashMap<String, u64>,
    kept: Mutex<Vec<Follow>>,
    places: Mutex<HashMap<String, Places>>,
    now: Mutex<HashMap<String, Status>>,
    dirty: AtomicBool,
    wishes: Mutex<Wishes>,
    changed: Notify,
}

impl Follows {
    /// Those of the config file.
    pub fn fixed(follows: Vec<Follow>, state: Option<PathBuf>, homes: HashMap<String, u64>) -> Result<Self, String> {
        Self::of(None, state, follows, homes)
    }

    /// Those people change in the window of the desktop program.
    pub fn read(path: PathBuf, state: PathBuf) -> Result<Self, String> {
        let (kept, lost) = keep::read(&path)?;
        Ok(Self {
            lost,
            // (there a name is changed in the window, and what is known moves with it)
            ..Self::of(Some(path), Some(state), kept, HashMap::new())?
        })
    }

    fn of(
        path: Option<PathBuf>,
        state: Option<PathBuf>,
        kept: Vec<Follow>,
        homes: HashMap<String, u64>,
    ) -> Result<Self, String> {
        let all = Self {
            path,
            state,
            homes,
            kept: Mutex::new(kept),
            ..Default::default()
        };
        // (when another one has it: what it writes until it ends is read then)
        all.claim()?;
        Ok(all)
    }

    /// Reads how far the files were read, and keeps others away from it. False when another program has it.
    fn claim(&self) -> Result<bool, String> {
        let Some(state) = self.state.as_ref().filter(|_| self.any()) else {
            return Ok(true);
        };
        if self.held.lock().unwrap().is_some() {
            return Ok(true);
        }
        let Some(held) = keep::only(state)? else {
            return Ok(false);
        };
        let (known, lost) = keep::read::<HashMap<String, Places>>(state)?;
        let lost = lost.is_some();
        let mut places = HashMap::<String, Places>::new();
        for (key, p) in known {
            let key = key_again(&key);
            // (of two for the same files the one counts that was followed until now)
            if places
                .get(&key)
                .is_none_or(|old| old.left.is_some() && p.left.is_none())
            {
                places.insert(key, p);
            }
        }
        let kept = self.kept.lock().unwrap().clone();
        let all: HashSet<String> = kept.iter().map(Follow::key).collect();
        for f in &kept {
            let (key, home) = (f.key(), self.homes.get(&f.db).copied().unwrap_or_default());
            if home == 0 {
                continue;
            }
            // the same files into the same index of the same database, which has another name now
            let files = |key: &str| key.split_once('\n').map(|(_, rest)| rest.to_string());
            let same = |(k, p): (&String, &Places)| {
                (p.home == home && !all.contains(k) && files(k) == files(&key)).then(|| k.clone())
            };
            if !places.contains_key(&key)
                && let Some(p) = places.iter().find_map(same).and_then(|old| places.remove(&old))
            {
                places.insert(key.clone(), p);
            }
            places.entry(key).or_default().home = home;
        }
        for f in &kept {
            let p = places.entry(f.key()).or_default();
            p.lost |= lost;
            if p.left.is_some() {
                p.back(f.from_start);
            }
        }
        let keys: HashSet<String> = kept.iter().map(Follow::key).collect();
        for (_, p) in places.iter_mut().filter(|(k, _)| !keys.contains(*k)) {
            p.left.get_or_insert_with(now);
        }
        places.retain(|_, p| p.left.is_none_or(|t| now() - t < LEFT));
        *self.places.lock().unwrap() = places;
        *self.held.lock().unwrap() = Some(held);
        // (told at the start, and not when the first line has come)
        if !keys.is_empty() {
            self.dirty.store(true, Ordering::Relaxed);
            self.save()?;
        }
        Ok(true)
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

    /// Changes the list, and with it what is known of the files.
    fn change(&self, f: impl FnOnce(&mut Vec<Follow>) -> Result<Wishes, String>) -> Result<(), Error> {
        let path = self.changeable()?;
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        let wishes = f(&mut next)?;
        keep::write(path, &next)?;
        *kept = next;
        // (before the list can be read by anyone else)
        self.wishes.lock().unwrap().extend(wishes);
        drop(kept);
        self.changed.notify_one();
        Ok(())
    }

    /// Does what was waiting, and gives the files that are followed now. Only when no task is running.
    fn begin(&self) -> Vec<Follow> {
        let kept = self.kept.lock().unwrap();
        let mut places = self.places.lock().unwrap();
        for (key, wish) in self.wishes.lock().unwrap().drain(..) {
            self.now.lock().unwrap().remove(&key);
            self.dirty.store(true, Ordering::Relaxed);
            let Some(mut p) = places.remove(&key) else { continue };
            let mut to = key;
            match wish {
                Wish::Leave => p.left = Some(now()),
                Wish::Back(from_start) if p.left.is_some() => p.back(from_start),
                Wish::Back(_) => {}
                Wish::Again => p.again(),
                Wish::Move(key) => to = key,
            }
            places.insert(to, p);
        }
        kept.iter().filter(|f| f.on).cloned().collect()
    }

    /// What is read into a database.
    pub fn of_database(&self, db: &str) -> Vec<String> {
        let kept = self.kept.lock().unwrap();
        kept.iter().filter(|f| f.db == db).map(|f| f.path.clone()).collect()
    }

    /// A database has another name: nothing else changes.
    pub fn rename_database(&self, old: &str, new: &str) -> Result<(), Error> {
        if self.of_database(old).is_empty() {
            return Ok(());
        }
        self.change(|all| {
            let mut wishes = Vec::new();
            for f in all.iter_mut().filter(|f| f.db == old) {
                let key = f.key();
                f.db = new.into();
                wishes.push((key, Wish::Move(f.key())));
            }
            Ok(wishes)
        })
    }

    pub fn remove_database(&self, db: &str) -> Result<(), Error> {
        if self.of_database(db).is_empty() {
            return Ok(());
        }
        self.change(|all| {
            let gone = all.extract_if(.., |f| f.db == db);
            Ok(gone.map(|f| (f.key(), Wish::Leave)).collect())
        })
    }

    /// Writes down how far the files were read.
    pub fn save(&self) -> Result<(), String> {
        let Some(state) = &self.state else { return Ok(()) };
        let _one = self.saving.lock().unwrap();
        if self.held.lock().unwrap().is_none() || !self.dirty.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        // (the disk may be slow: the places are not held while it writes)
        let text = keep::text(&*self.places.lock().unwrap());
        text.and_then(|t| keep::put(state, &t))
            .inspect_err(|_| self.dirty.store(true, Ordering::Relaxed))
    }

    fn put(&self, key: &str, places: &Places) {
        self.places.lock().unwrap().insert(key.into(), places.clone());
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// Nothing is read for now.
    fn stopped(&self, why: &str) {
        let keys: Vec<String> = self.kept.lock().unwrap().iter().map(Follow::key).collect();
        for key in keys {
            self.status(&key, |s| s.error = why.into());
        }
    }

    fn status(&self, key: &str, f: impl FnOnce(&mut Status)) {
        f(self.now.lock().unwrap().entry(key.into()).or_default());
    }
}

/// Writes down what is known and lets others have it, when nobody follows files here any longer.
struct Ends(Arc<App>);

impl Drop for Ends {
    fn drop(&mut self) {
        if let Err(e) = self.0.follows.save() {
            eprintln!("ryvista: {e}");
        }
        *self.0.follows.held.lock().unwrap() = None;
    }
}

pub async fn run(app: Arc<App>) {
    let _ends = Ends(app.clone());
    loop {
        // (a new version may be started before the old one has ended)
        let of = app.clone();
        let why = match tried(move || of.follows.claim()).await {
            Ok(true) => None,
            Ok(false) => {
                Some("Another Ryvista that runs on this computer reads these files, and writes down how far".into())
            }
            Err(e) => Some(e),
        };
        if let Some(why) = why {
            app.follows.stopped(&why);
            tokio::time::sleep(KEEP).await;
            continue;
        }
        let all = app.follows.begin();
        let mut tasks = JoinSet::new();
        for f in all {
            tasks.spawn(one(app.clone(), f));
        }
        loop {
            tokio::select! {
                _ = app.follows.changed.notified() => break,
                _ = tokio::time::sleep(KEEP) => app.follows.trouble.of(&saved(&app).await),
            }
        }
        // (what was being sent is sent again, and is there once all the same)
        tasks.shutdown().await;
    }
}

/// Writes down how far the files were read, without holding up anyone.
async fn saved(app: &Arc<App>) -> Result<(), String> {
    let app = app.clone();
    tried(move || app.follows.save()).await
}

/// Follows for ever.
async fn one(app: Arc<App>, f: Follow) {
    let key = f.key();
    let mut wait = EVERY;
    let mut done = Done {
        checked: None,
        clean: Instant::now(),
        trouble: String::new(),
        quiet: Instant::now(),
        files: 0,
        room: ROOM,
    };
    loop {
        // (each round looks at the files again: what comes into one does not wait until another was read to its end)
        let error = loop {
            match round(&app, &f, &key, &mut done).await {
                Ok(true) => {}
                Ok(false) => break String::new(),
                Err(e) => break e,
            }
        };
        wait = if error.is_empty() {
            done.pause()
        } else {
            (wait * 2).min(WAIT)
        };
        let error = if error.is_empty() { done.trouble.clone() } else { error };
        app.follows.status(&key, |s| s.error = error);
        tokio::time::sleep(wait).await;
    }
}

/// What a task remembers from one round to the next.
struct Done {
    /// When the index was looked at, and when old documents are to be deleted next.
    checked: Option<Instant>,
    clean: Instant,
    /// Why they could not be the last time.
    trouble: String,
    /// Since when nothing was written into the files, and how many there are.
    quiet: Instant,
    files: usize,
    /// So many bytes the database takes at once.
    room: usize,
}

impl Done {
    /// Until the next look at the files. Very many that have been quiet for a while cost more than it is worth each second.
    fn pause(&self) -> Duration {
        match self.quiet.elapsed() > CHECK {
            true => EVERY * (self.files / MANY).clamp(1, 5) as u32,
            false => EVERY,
        }
    }
}

/// Reads and sends some of what is there now. True when there is more.
async fn round(app: &Arc<App>, f: &Follow, key: &str, done: &mut Done) -> Result<bool, String> {
    let text = |e: Error| match e.status {
        StatusCode::UNAUTHORIZED if app.own.is_some() => format!("Sign in to {} first", f.db),
        StatusCode::UNAUTHORIZED => format!("{} needs a user in the config file", f.db),
        _ => e.message,
    };
    let mut places = app.follows.places.lock().unwrap().get(key).cloned().unwrap_or_default();
    let new = places.source.is_empty();
    if new {
        places.source = crate::random()[..20].into();
    }
    // (when nobody knows how far they were read, all of it would be there twice)
    let from_start = f.from_start && !places.lost;
    // (a disk may be far away, and slow)
    let what = f.clone();
    let looked = blocking(move || {
        let r = what
            .check()
            .and_then(|pattern| places.look(&pattern, from_start, now()));
        (places, r)
    });
    let (mut places, looked) = looked.await?;
    let looked = looked?;
    app.follows
        .status(key, |s| (s.more, s.links) = (looked.more, looked.links));
    app.follows.places.lock().unwrap().insert(key.into(), places.clone());
    if looked.came || new {
        // the names of the documents have to be known before the first of them is sent
        app.follows.dirty.store(true, Ordering::Relaxed);
        saved(app).await?;
    }
    let due = |t: &Option<Instant>, every| t.is_none_or(|t| t.elapsed() >= every);
    let reading = places.files.iter().any(|t| t.left() > 0);
    done.files = places.files.len();
    if reading || looked.came {
        done.quiet = Instant::now();
    }
    let clean_now = f.keep_days.filter(|_| done.clean <= Instant::now());
    if !reading && clean_now.is_none() {
        return Ok(false);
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
    if let Some(days) = clean_now {
        // (an index that is not there yet has nothing old. What goes wrong here does not keep new lines away)
        let trouble = match clean(&db, auth, f, &places.source, days).await {
            Err(e) if e.status != StatusCode::NOT_FOUND => text(e),
            _ => String::new(),
        };
        done.clean = Instant::now() + if trouble.is_empty() { CLEAN } else { CHECK };
        done.trouble = match trouble.as_str() {
            "" => trouble,
            why => format!("Older documents were not deleted, it is tried again in a minute: {why}"),
        };
    }
    let mut more = false;
    for i in 0..places.files.len() {
        let began = Instant::now();
        for turn in 0..=TURN {
            if turn == TURN || turn > 0 && began.elapsed() > EVERY {
                more = true;
                break;
            }
            let mut file = places.files[i].clone();
            let (file, read) = blocking(move || {
                let r = file.read();
                (file, r)
            })
            .await?;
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
            if due(&done.checked, CHECK) {
                ensure(&db, auth, &f.index).await.map_err(text)?;
                done.checked = Some(Instant::now());
            }
            if places.files[i].starts(&piece) {
                app.follows.put(key, &places);
                saved(app).await?;
            }
            let (path, token) = (places.files[i].path.clone(), places.files[i].token.clone());
            let from = json!({"follow": f.path, "file": path.to_string_lossy(), "source": places.source});
            let sent = match send(&db, auth, &f.index, from, &token, &piece, &mut done.room).await {
                Ok(s) => s,
                Err(e) => {
                    // (the index may be gone)
                    done.checked = None;
                    return Err(text(e));
                }
            };
            let n = piece.docs.len() as u64;
            places.written += n - sent.failed;
            places.failed += sent.failed;
            places.files[i].done(piece);
            app.follows.put(key, &places);
            let trouble = done.trouble.clone();
            app.follows.status(key, |s| {
                s.error = trouble;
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
    app.follows.places.lock().unwrap().insert(key.into(), places);
    Ok(more)
}

/// (a mistake about one file is an error for those who asked, and not the end of the program)
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let mistake = |e| format!("Ryvista made a mistake with these files: {e}");
    tokio::task::spawn_blocking(f).await.map_err(mistake)
}

async fn tried<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    blocking(f).await?
}

/// Makes the index when it is not there. One that is there learns the fields that say where a document is from: the database
/// would make texts of them, which are found by their words only.
async fn ensure(db: &Db, auth: Option<&HeaderValue>, index: &str) -> Result<(), Error> {
    let index = own_index(index)?;
    let there = format!("/{index}/_mapping?filter_path=*.mappings.dynamic,*.mappings.properties.ryvista.properties");
    // (a user may write documents and not be allowed to ask for this, or to change it)
    let allowed = |r: Result<Value, Error>| match r {
        Err(e) if e.status == StatusCode::FORBIDDEN => Ok(Value::Null),
        r => r,
    };
    match db.read(auth, Method::GET, &there, None).await {
        Err(e) if e.status == StatusCode::NOT_FOUND => {}
        r => {
            let known = allowed(r)?;
            let has = |m: &Value, field: &str| !m["mappings"]["properties"]["ryvista"]["properties"][field].is_null();
            let mut new = lines::from_where();
            // (the type of one that is there stays)
            new.retain(|name, _| known.as_object().is_some_and(|all| !all.values().all(|m| has(m, name))));
            if !new.is_empty() {
                let new = json!({"properties": {"ryvista": {"properties": new}}});
                allowed(
                    db.read(auth, Method::PUT, &format!("/{index}/_mapping"), Some(new))
                        .await,
                )?;
            }
            return Ok(());
        }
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

/// What these files wrote, and nobody else, and is older than so many days. The number belongs to them alone: another computer may
/// have files with the same path and the same index, and here the path may have been written in another way before.
fn older(source: &str, days: u32) -> Value {
    // (the second name is there when the database made a text of it, in an index that was there before)
    let is = |field: &str, value: &str| json!({"bool": {"should": [{"term": {field: value}}, {"term": {format!("{field}.keyword"): value}}]}});
    json!({"query": {"bool": {"filter": [
        is("ryvista.source", source),
        {"range": {"@timestamp": {"lt": format!("now-{days}d")}}},
    ]}}})
}

async fn clean(db: &Db, auth: Option<&HeaderValue>, f: &Follow, source: &str, days: u32) -> Result<(), Error> {
    let path = format!(
        "/{}/_delete_by_query?conflicts=proceed&wait_for_completion=false",
        own_index(&f.index)?
    );
    let query = older(source, days);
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
    index: &str,
    from: Value,
    token: &str,
    piece: &Piece,
    room: &mut usize,
) -> Result<Sent, Error> {
    let mut sent = Sent::default();
    for docs in piece.docs.chunks(lines::DOCS) {
        // (with the line in it: another line in the same place is another document)
        let id = |r: &lines::Record| format!("{token}-{:x}-{:x}", piece.from + r.start as u64, r.sum as u32);
        let whole = docs.iter().map(|r| (id(r), r.text(&from)));
        let (refused, took) = bulk(db, auth, index, whole, room).await?;
        if refused.is_empty() {
            continue;
        }
        // what the database does not take as it is can be found as a line of text at least
        let plain = refused.iter().map(|r| {
            let r = &docs[r.at];
            let text = r.raw.clone().or_else(|| Some(r.doc.get("message")?.as_str()?.into()));
            let mut doc = Map::new();
            doc.insert("@timestamp".into(), r.at.clone().into());
            doc.insert("message".into(), text.unwrap_or_default().into());
            doc.insert("ryvista".into(), from.clone());
            (id(r), serde_json::to_vec(&doc).expect("plain data"))
        });
        let (lost, more) = bulk(db, auth, index, plain, room).await?;
        // a line is given up when something is wrong with it. When the database takes none, it is not the line: the index is
        // closed, or a name has no index to write into. Then it waits, and goes on here
        if let Some(r) = lost.iter().find(|r| !r.itself && !took && !more) {
            return Err(Error::new(StatusCode::BAD_GATEWAY, &r.why));
        }
        sent.failed += lost.len() as u64;
        sent.plain += (refused.len() - lost.len()) as u64;
        for r in refused {
            if sent.reasons.len() < REASONS && !sent.reasons.contains(&r.why) {
                sent.reasons.push(r.why);
            }
        }
    }
    Ok(sent)
}

/// A document the database did not take.
struct Refused {
    at: usize,
    why: String,
    /// The database says that the document is what is wrong.
    itself: bool,
}

/// What can be wrong with a document, in the words of the database.
const ITS_OWN: [&str; 4] = [
    "document_parsing_exception",
    "mapper_parsing_exception",
    "strict_dynamic_mapping_exception",
    "timestamp_error",
];

/// Writes documents that are not there yet. Gives those the database did not take, and whether it took another one, or had it.
async fn bulk(
    db: &Db,
    auth: Option<&HeaderValue>,
    index: &str,
    docs: impl Iterator<Item = (String, Vec<u8>)>,
    room: &mut usize,
) -> Result<(Vec<Refused>, bool), Error> {
    let (mut body, mut ends) = (Vec::new(), vec![0]);
    for (id, doc) in docs {
        serde_json::to_writer(&mut body, &json!({"create": {"_id": id}})).expect("plain data");
        body.push(b'\n');
        body.extend(doc);
        body.push(b'\n');
        ends.push(body.len());
    }
    let (mut refused, mut took, mut first) = (Vec::new(), false, 0);
    while first + 1 < ends.len() {
        // as many as there is room for, and one at least
        let fit = ends[first + 1..]
            .iter()
            .take_while(|e| **e - ends[first] <= *room)
            .count();
        let last = first + fit.max(1);
        let part = &body[ends[first]..ends[last]];
        match part_of_bulk(db, auth, index, part.to_vec()).await {
            Ok(r) => {
                took |= r.len() < last - first;
                refused.extend(r.into_iter().map(|r| Refused { at: first + r.at, ..r }));
            }
            Err(e) if e.status == StatusCode::PAYLOAD_TOO_LARGE && last - first > 1 => {
                *room = part.len() / 2;
                continue;
            }
            Err(e) if e.status == StatusCode::PAYLOAD_TOO_LARGE => {
                refused.push(Refused {
                    at: first,
                    why: "It is longer than what the database takes at once".into(),
                    itself: true,
                });
            }
            Err(e) => return Err(e),
        }
        first = last;
    }
    Ok((refused, took))
}

async fn part_of_bulk(db: &Db, auth: Option<&HeaderValue>, index: &str, body: Vec<u8>) -> Result<Vec<Refused>, Error> {
    let filter = "errors,items.*.status,items.*.error.type,items.*.error.reason,items.*.error.caused_by.reason";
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
    for (at, item) in answer["items"].as_array().into_iter().flatten().enumerate() {
        let item = &item["create"];
        match item["status"].as_u64() {
            // (409: it is there already)
            Some(200..=299 | 409) => {}
            // (without what stands in the line: everyone who sees the list of files sees this)
            Some(400) => refused.push(Refused {
                at,
                why: crate::load::why_not_only(&item["error"]),
                itself: ITS_OWN.iter().any(|t| item["error"]["type"] == *t),
            }),
            _ => return Err(bad(crate::load::why_not_only(&item["error"]))),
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
        files.sort_by_key(|t| (t.said().is_empty(), std::cmp::Reverse(t.left())));
        let files: Vec<Value> = files[..files.len().min(SHOWN)]
            .iter()
            .map(|t| json!({"path": t.path.to_string_lossy(), "size": t.len, "left": t.left(), "note": t.said()}))
            .collect();
        let status = now.get(&key).cloned().unwrap_or_default();
        json!({"follow": f, "status": status, "files": files, "count": there().count(),
            "left": there().map(places::Place::left).sum::<u64>(), "size": there().map(|t| t.len).sum::<u64>(),
            "written": p.map_or(0, |p| p.written), "failed": p.map_or(0, |p| p.failed),
            "lost": p.is_some_and(|p| p.lost)})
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
    let f = tried(move || f.check().map(|_| f)).await?;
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
            None => {
                let wish = (f.key(), Wish::Back(f.from_start));
                all.push(f);
                return Ok(vec![wish]);
            }
        }
        Ok(vec![])
    })?;
    Ok(Json(json!({})))
}

/// Follows no longer. The documents stay.
pub async fn remove(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.follows.change(|all| {
        all.retain(|f| f.key() != n.key());
        Ok(vec![(n.key(), Wish::Leave)])
    })?;
    Ok(Json(json!({})))
}

/// Reads the files from their beginning, for an index that was deleted. Documents that are there stay as they are.
pub async fn again(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.follows.change(|_| Ok(vec![(n.key(), Wish::Again)]))?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
pub struct Older {
    #[serde(flatten)]
    of: Named,
    days: u32,
}

/// How many documents would be deleted if they were kept for so many days: by the same question that deletes them.
pub async fn count_older(State(app): Shared, headers: HeaderMap, Body(o): Body<Older>) -> Reply {
    app.follows.changeable()?;
    let key = o.of.key();
    let kept = app
        .follows
        .kept
        .lock()
        .unwrap()
        .iter()
        .find(|f| f.key() == key)
        .cloned();
    let source = app.follows.places.lock().unwrap().get(&key).map(|p| p.source.clone());
    let (Some(f), Some(source)) = (kept, source) else {
        return Err(Error::new(StatusCode::NOT_FOUND, "These files are not followed"));
    };
    let (db, auth) = app.with(&f.db, &headers)?;
    let path = format!("/{}/_count", own_index(&f.index)?);
    let answer = db
        .read(auth.as_ref(), Method::POST, &path, Some(older(&source, o.days)))
        .await?;
    Ok(Json(json!({"count": answer["count"]})))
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
    Ok(Json(tried(move || looked(&l.path)).await?))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// How far a file was read is known by what is followed, and not by how someone wrote it.
    #[test]
    fn the_same_files_written_in_another_way() {
        let folder = std::env::temp_dir().join(format!("ryvista-{}", crate::random()));
        let state = folder.join("files.json");
        let logs = folder.join("logs").to_str().unwrap().to_string();
        let begin = |db: &str, path: String, url: &str| {
            let f = json!({"on": true, "db": db, "path": path, "index": "a", "from_start": true});
            let f: Follow = serde_json::from_value(f).unwrap();
            let homes = HashMap::from([(db.to_string(), home(url, None))]);
            (f.key(), Follows::fixed(vec![f], Some(state.clone()), homes).unwrap())
        };
        let (key, all) = begin("es", logs.clone(), "http://a:9200");
        let mut places = all.places.lock().unwrap()[&key].clone();
        places.source = "x".into();
        all.put(&key, &places);
        all.save().unwrap();
        drop(all);
        // (a file of an older version has the path as it was written)
        let text = std::fs::read_to_string(&state).unwrap();
        let old = text.replace("logs\"", "logs/\"");
        assert!(old != text);
        std::fs::write(&state, old).unwrap();
        for (db, path, url, source) in [
            ("es", format!("{logs}/"), "http://a:9200/", "x"),
            ("shop", logs.clone(), "http://a:9200", "x"),
            ("shop", logs.replace("/logs", "//./logs"), "http://a:9200", "x"),
            // another database under a new name has none of it
            ("new", logs.clone(), "http://b:9200", ""),
        ] {
            let (key, all) = begin(db, path, url);
            assert_eq!(all.places.lock().unwrap()[&key].source, source, "{db} {url}");
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
