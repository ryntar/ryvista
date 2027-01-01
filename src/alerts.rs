//! Alerts: a search that is repeated, and people who are told when its number passes a limit. They are checked in this
//! program itself, so that one computer is enough. In the desktop program people set them up in the window; elsewhere they
//! are in the config file, and the page only shows them.
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::{sync::Notify, task::JoinSet};

use crate::{
    computed::Computed,
    db::Error,
    keep,
    query::{self, Chart, Filter, Metric, Scope},
    send::{self, Target},
    server::{App, Body},
};

const SECOND: i64 = 1_000;
const DAY: i64 = 86_400 * SECOND;
/// So many are checked at the same time.
const AT_ONCE: usize = 8;
/// After so many checks in a row that failed, people are told that nobody is watching any longer.
const FAILED: u32 = 3;
const LOG: usize = 50;

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Alert {
    pub name: String,
    pub on: bool,
    pub db: String,
    pub index: String,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub filters: Vec<Filter>,
    /// Fields that are worked out from the others, for the query, the filters and the metric.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub computed: Vec<Computed>,
    pub time_field: String,
    #[serde(default)]
    pub nanos: bool,
    pub metric: Metric,
    /// It rings above the limit, or else below it.
    pub above: bool,
    pub limit: f64,
    /// The time that is looked at, up to now.
    pub last_ms: i64,
    pub every_ms: i64,
    /// Names of targets. The window of the desktop program shows a message in any case.
    #[serde(default)]
    pub send: Vec<String>,
    /// What the page opens for it: the part of an address from the # on.
    #[serde(default)]
    pub view: String,
}

impl Alert {
    fn chart(&self, now: i64) -> Chart {
        let time = (self.time_field.as_str(), self.nanos, now - self.last_ms, now);
        Chart::number(
            Scope::of(
                &self.index,
                &self.query,
                self.filters.clone(),
                self.computed.clone(),
                time,
            ),
            self.metric.clone(),
        )
    }

    pub fn check(&self) -> Result<(), String> {
        named(&self.name)?;
        query::index_path(&self.index)?;
        if self.time_field.is_empty() {
            return Err("An alert needs documents with a time".into());
        }
        if !self.limit.is_finite() {
            return Err("Write the limit as a number".into());
        }
        if !(10 * SECOND..=DAY).contains(&self.every_ms) {
            return Err("An alert can be checked every 10 seconds at most, and once a day at least".into());
        }
        if !(SECOND..=30 * DAY).contains(&self.last_ms) {
            return Err("An alert can look at the last second at least, and at the last 30 days at most".into());
        }
        let chart = self.chart(now());
        chart.scope.dressed(chart.body()?).map(drop)
    }

    fn said(&self, value: Option<f64>) -> String {
        let (what, last) = (self.metric.words(), length(self.last_ms));
        match value {
            Some(1.0) if matches!(self.metric, Metric::Count {}) => format!("1 document in the last {last}"),
            Some(v) => format!("{} {what} in the last {last}", plain(v)),
            None => format!("no {what} in the last {last}"),
        }
    }
}

pub fn named(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 100 || name.contains(char::is_control) {
        return Err("Give it a name of up to 100 letters".into());
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Default, Clone)]
struct Kept {
    #[serde(default)]
    alerts: Vec<Alert>,
    #[serde(default)]
    targets: Vec<Target>,
}

#[derive(Serialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "snake_case")]
enum State_ {
    /// Not checked yet.
    #[default]
    New,
    Quiet,
    Ringing,
    Failed,
}

#[derive(Serialize, Clone, Default, Debug)]
struct Status {
    state: State_,
    value: Option<f64>,
    /// When it was checked the last time, and since when it is in this state.
    checked: i64,
    since: i64,
    /// Why it could not be checked.
    error: String,
    log: VecDeque<Entry>,
    /// Checks that failed in a row.
    #[serde(skip)]
    failed: u32,
    /// Whether people were told last that it rings.
    #[serde(skip)]
    told: bool,
}

#[derive(Serialize, Clone, Debug)]
struct Entry {
    at: i64,
    text: String,
}

impl Status {
    fn note(&mut self, text: String) {
        self.log.push_front(Entry { at: now(), text });
        self.log.truncate(LOG);
    }

    fn turn(&mut self, to: State_) {
        if self.state != to {
            (self.state, self.since) = (to, now());
        }
    }

    /// Takes in what a check found, and gives what people are to be told.
    fn take(&mut self, a: &Alert, found: Result<Option<f64>, String>) -> Option<Notice> {
        self.checked = now();
        let value = match found {
            Ok(v) => v,
            Err(e) => {
                self.failed += 1;
                let news = self.failed == FAILED;
                if self.failed == 1 || self.error != e {
                    self.note(format!("Not checked: {e}"));
                }
                self.error = e.clone();
                self.turn(State_::Failed);
                return news.then(|| Notice::new(format!("Not checked: {}", a.name), e));
            }
        };
        let said = a.said(value);
        if self.failed > 0 {
            self.note(format!("Checked again: {said}"));
        }
        let was_silent = self.failed >= FAILED;
        (self.failed, self.value) = (0, value);
        self.error.clear();
        let rings = value.is_some_and(|v| if a.above { v > a.limit } else { v < a.limit });
        self.turn(if rings { State_::Ringing } else { State_::Quiet });
        if rings != self.told {
            self.told = rings;
            let limit = format!("{} {}", if a.above { "more than" } else { "less than" }, plain(a.limit));
            let (title, text) = if rings {
                (a.name.clone(), format!("{said}, {limit}"))
            } else {
                (format!("Over: {}", a.name), format!("{said}, no longer {limit}"))
            };
            self.note(text.clone());
            return Some(Notice::new(title, text));
        }
        was_silent.then(|| Notice::new(format!("Checked again: {}", a.name), said))
    }
}

/// What people are told.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub text: String,
    /// The page that shows it, when it has an address others can open.
    pub link: Option<String>,
}

impl Notice {
    pub fn new(title: String, text: String) -> Self {
        Self {
            title,
            text,
            link: None,
        }
    }
}

pub type Tell = Box<dyn Fn(&Notice) + Send + Sync>;

#[derive(Default)]
pub struct Alerts {
    /// The file they are kept in, where they can be changed.
    path: Option<PathBuf>,
    /// The address of the page, for a link in a message.
    pub url: Option<String>,
    kept: Mutex<Kept>,
    now: Mutex<HashMap<String, (Instant, Status)>>,
    changed: Notify,
    /// Shows a message of the system.
    pub tell: Option<Tell>,
}

impl Alerts {
    /// Those of the config file.
    pub fn fixed(alerts: Vec<Alert>, targets: Vec<Target>, url: Option<String>) -> Self {
        let kept = Mutex::new(Kept { alerts, targets });
        Self {
            kept,
            url,
            ..Default::default()
        }
    }

    /// Those people change in the window of the desktop program.
    pub fn read(path: PathBuf) -> Result<Self, String> {
        let kept = Mutex::new(keep::read(&path)?);
        Ok(Self {
            path: Some(path),
            kept,
            ..Default::default()
        })
    }

    pub fn any(&self) -> bool {
        self.path.is_some() || !self.kept.lock().unwrap().alerts.is_empty()
    }

    /// Whether something is being watched right now.
    pub fn watching(&self) -> bool {
        self.kept.lock().unwrap().alerts.iter().any(|a| a.on)
    }

    fn change(&self, f: impl FnOnce(&mut Kept) -> Result<(), String>) -> Result<(), Error> {
        let Some(path) = &self.path else {
            return Err(Error::new(
                StatusCode::NOT_FOUND,
                "The alerts are set in the config file of Ryvista",
            ));
        };
        let mut kept = self.kept.lock().unwrap();
        let mut next = kept.clone();
        f(&mut next)?;
        // (it has the passwords of targets in it)
        keep::write(path, &next, true)?;
        *kept = next;
        drop(kept);
        self.changed.notify_one();
        Ok(())
    }

    /// Someone signed in to this database: what could not be checked is checked at once.
    pub fn signed_in(&self, db: &str) {
        let kept = self.kept.lock().unwrap();
        let mut now = self.now.lock().unwrap();
        for a in kept.alerts.iter().filter(|a| a.db == db) {
            if let Some((next, status)) = now.get_mut(&a.name)
                && status.failed > 0
            {
                *next = Instant::now();
            }
        }
        drop((now, kept));
        self.changed.notify_one();
    }

    /// The alerts that are to be checked now, and how long it is until the next one.
    fn due(&self) -> (Vec<Alert>, Duration) {
        let all: Vec<Alert> = self
            .kept
            .lock()
            .unwrap()
            .alerts
            .iter()
            .filter(|a| a.on)
            .cloned()
            .collect();
        let mut now = self.now.lock().unwrap();
        let t = Instant::now();
        let mut due = Vec::new();
        let mut wait = Duration::from_secs(3600);
        for a in all {
            let (next, _) = now.entry(a.name.clone()).or_insert_with(|| (t, Status::default()));
            let every = Duration::from_millis(a.every_ms as u64);
            if *next <= t {
                // (a computer that slept does not catch up on what it missed)
                *next = t + every;
                due.push(a);
            }
            wait = wait.min(next.saturating_duration_since(t));
        }
        (due, wait)
    }
}

pub async fn run(app: Arc<App>) {
    loop {
        let (due, wait) = app.alerts.due();
        for some in due.chunks(AT_ONCE) {
            let mut all = JoinSet::new();
            for a in some {
                all.spawn(one(app.clone(), a.clone()));
            }
            all.join_all().await;
        }
        tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = app.alerts.changed.notified() => {} }
    }
}

async fn one(app: Arc<App>, a: Alert) {
    let found = value(&app, &a).await;
    // (it may have been changed or removed in the meantime)
    let targets = {
        let kept = app.alerts.kept.lock().unwrap();
        if !kept.alerts.contains(&a) {
            return;
        }
        let wanted = kept.targets.iter().filter(|t| a.send.contains(&t.name));
        wanted.cloned().collect::<Vec<_>>()
    };
    let notice = match app.alerts.now.lock().unwrap().get_mut(&a.name) {
        Some((_, status)) => status.take(&a, found),
        None => None,
    };
    let Some(mut notice) = notice else { return };
    notice.link = (app.alerts.url.as_ref())
        .filter(|_| a.view.starts_with('#'))
        .map(|url| format!("{url}/{}", a.view));
    if let Some(tell) = &app.alerts.tell {
        tell(&notice);
    }
    for target in targets {
        let (app, name, notice) = (app.clone(), a.name.clone(), notice.clone());
        tokio::spawn(async move {
            let mut last = String::new();
            for wait in [0, 5, 30, 120] {
                tokio::time::sleep(Duration::from_secs(wait)).await;
                match send::send(&target, &notice).await {
                    Ok(()) => return,
                    Err(e) => last = e,
                }
            }
            if let Some((_, s)) = app.alerts.now.lock().unwrap().get_mut(&name) {
                s.note(format!("{} was not told: {last}", target.name));
            }
        });
    }
}

/// The number of an alert now. None when there was nothing to measure.
async fn value(app: &App, a: &Alert) -> Result<Option<f64>, String> {
    let text = |e: Error| match e.status {
        StatusCode::UNAUTHORIZED if app.own.is_some() => format!("sign in to {} first", a.db),
        StatusCode::UNAUTHORIZED => format!("{} needs a user in the config file", a.db),
        _ => e.message,
    };
    let db = app.db(&a.db).map_err(text)?;
    // (elsewhere there are many people, and none of them has lent a login for this)
    let auth = app.own.as_ref().and_then(|_| app.sessions.any(&a.db));
    let chart = a.chart(now());
    let path = query::counts(&chart.scope)?;
    let v = db
        .read(
            auth.as_ref(),
            Method::POST,
            &path,
            Some(chart.scope.dressed(chart.body()?)?),
        )
        .await
        .map_err(text)?;
    if v["timed_out"] == true || v["_shards"]["failed"].as_u64().is_some_and(|n| n > 0) {
        return Err(format!("{} gave only a part of the answer", a.db));
    }
    let docs = v["hits"]["total"]["value"].as_f64().unwrap_or(0.0);
    a.metric.value(&v["aggregations"], docs)
}

pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as i64
}

/// A number with two places behind the point at most.
fn plain(v: f64) -> String {
    let text = if v != 0.0 && v.abs() < 0.01 {
        format!("{v:e}")
    } else {
        format!("{v:.2}")
    };
    match text.split_once('.') {
        Some((whole, rest)) if rest.bytes().all(|b| b == b'0') => whole.into(),
        Some(_) if !text.contains('e') => text.trim_end_matches('0').into(),
        _ => text,
    }
}

fn length(ms: i64) -> String {
    let units = [
        (DAY, "day"),
        (3600 * SECOND, "hour"),
        (60 * SECOND, "minute"),
        (SECOND, "second"),
    ];
    let (n, name) = units
        .into_iter()
        .find(|(u, _)| ms % u == 0)
        .map_or((ms, "ms"), |(u, name)| (ms / u, name));
    match n {
        1 => name.into(),
        _ => format!("{n} {name}{}", if name == "ms" { "" } else { "s" }),
    }
}

type Shared = State<Arc<App>>;
type Reply = Result<Json<Value>, Error>;

/// The alerts of the databases this person may read.
pub async fn list(State(app): Shared, headers: HeaderMap) -> Json<Value> {
    let kept = app.alerts.kept.lock().unwrap().clone();
    let now = app.alerts.now.lock().unwrap();
    let alerts: Vec<Value> = (kept.alerts.iter())
        .filter(|a| app.own.is_some() || app.with(&a.db, &headers).is_ok())
        .map(|a| json!({"alert": a, "status": now.get(&a.name).map(|(_, s)| s.clone()).unwrap_or_default()}))
        .collect();
    let mut targets: Vec<Value> = kept.targets.iter().map(Target::shown).collect();
    let changeable = app.alerts.path.is_some();
    if !changeable {
        targets.clear();
    }
    Json(json!({"alerts": alerts, "targets": targets, "changeable": changeable}))
}

#[derive(Deserialize)]
pub struct Put<T> {
    /// The name of the one that is changed.
    old: Option<String>,
    new: T,
}

#[derive(Deserialize)]
pub struct Named {
    name: String,
}

/// Puts one in the place of another, or at the end.
fn place<T>(all: &mut Vec<T>, name: fn(&T) -> &str, old: Option<&str>, new: T) -> Result<(), String> {
    if old != Some(name(&new)) && all.iter().any(|x| name(x) == name(&new)) {
        return Err(format!("There is one with the name {:?} already", name(&new)));
    }
    match all.iter_mut().find(|x| Some(name(x)) == old) {
        Some(x) => *x = new,
        None => all.push(new),
    }
    Ok(())
}

pub async fn put(State(app): Shared, Body(p): Body<Put<Alert>>) -> Reply {
    p.new.check()?;
    let name = p.new.name.clone();
    let old = p.old.as_deref();
    app.alerts.change(|k| place(&mut k.alerts, |a| &a.name, old, p.new))?;
    let mut now = app.alerts.now.lock().unwrap();
    // (what was found belongs to the alert as it was; what happened stays)
    let log = now.remove(old.unwrap_or(&name)).map(|(_, s)| s.log).unwrap_or_default();
    let status = Status {
        log,
        ..Default::default()
    };
    now.insert(name, (Instant::now(), status));
    drop(now);
    app.alerts.changed.notify_one();
    Ok(Json(json!({})))
}

pub async fn remove(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.alerts.change(|k| {
        k.alerts.retain(|a| a.name != n.name);
        Ok(())
    })?;
    app.alerts.now.lock().unwrap().remove(&n.name);
    Ok(Json(json!({})))
}

/// A target as it is written in the form: what the page is not shown comes back empty when it stays as it is.
fn complete(app: &App, old: Option<&str>, mut new: Target) -> Result<Target, String> {
    let kept = app.alerts.kept.lock().unwrap();
    if let Some(before) = kept.targets.iter().find(|t| Some(t.name.as_str()) == old) {
        new.keep(before);
    }
    drop(kept);
    new.check()?;
    Ok(new)
}

pub async fn put_target(State(app): Shared, Body(p): Body<Put<Target>>) -> Reply {
    let new = complete(&app, p.old.as_deref(), p.new)?;
    let name = new.name.clone();
    app.alerts.change(|k| {
        place(&mut k.targets, |t| &t.name, p.old.as_deref(), new)?;
        for sent in k.alerts.iter_mut().flat_map(|a| &mut a.send) {
            if Some(sent.as_str()) == p.old.as_deref() {
                *sent = name.clone();
            }
        }
        Ok(())
    })?;
    Ok(Json(json!({})))
}

pub async fn remove_target(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.alerts.change(|k| {
        k.targets.retain(|t| t.name != n.name);
        k.alerts.iter_mut().for_each(|a| a.send.retain(|s| *s != n.name));
        Ok(())
    })?;
    Ok(Json(json!({})))
}

/// Sends a message to a target, before it is kept.
pub async fn try_target(State(app): Shared, Body(p): Body<Put<Target>>) -> Reply {
    if app.alerts.path.is_none() {
        return Err(Error::new(StatusCode::NOT_FOUND, "There is nothing here"));
    }
    let target = complete(&app, p.old.as_deref(), p.new)?;
    let notice = Notice::new("Ryvista".into(), "This is a test: messages arrive here.".into());
    send::send(&target, &notice).await?;
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alert(above: bool, limit: f64) -> Alert {
        serde_json::from_value(
            json!({"name": "Errors", "on": true, "db": "a", "index": "logs-*", "time_field": "t",
            "metric": {"op": "count"}, "above": above, "limit": limit, "last_ms": 300_000, "every_ms": 60_000}),
        )
        .unwrap()
    }

    #[test]
    fn people_are_told_once_and_when_it_is_over() {
        let (a, mut s) = (alert(true, 100.0), Status::default());
        let mut take = |v: Result<Option<f64>, &str>| s.take(&a, v.map_err(String::from)).map(|n| (n.title, n.text));
        assert_eq!(take(Ok(Some(100.0))), None);
        let (title, text) = take(Ok(Some(132.0))).unwrap();
        assert_eq!(title, "Errors");
        assert_eq!(text, "132 documents in the last 5 minutes, more than 100");
        assert_eq!(take(Ok(Some(500.0))), None);
        // a database that is away for a moment does not make it ring twice
        assert_eq!(take(Err("no answer")), None);
        assert_eq!(take(Ok(Some(140.0))), None);
        let (title, text) = take(Ok(Some(3.0))).unwrap();
        assert_eq!(title, "Over: Errors");
        assert_eq!(text, "3 documents in the last 5 minutes, no longer more than 100");
        // but nobody believes it is quiet when it is not watched
        assert_eq!((take(Err("x")), take(Err("x"))), (None, None));
        assert_eq!(take(Err("x")).unwrap().0, "Not checked: Errors");
        assert_eq!(take(Err("x")), None);
        assert_eq!(take(Ok(Some(3.0))).unwrap().0, "Checked again: Errors");
        assert_eq!(s.state, State_::Quiet);
        assert!(s.log.len() > 4 && s.log[0].text.starts_with("Checked again"));
    }

    #[test]
    fn nothing_measured_is_not_below_a_limit() {
        let (mut a, mut s) = (alert(false, 1.0), Status::default());
        assert!(s.take(&a, Ok(Some(0.0))).is_some());
        a.metric = serde_json::from_value(json!({"op": "avg", "field": "ms"})).unwrap();
        let mut s = Status::default();
        assert!(s.take(&a, Ok(None)).is_none());
    }

    #[test]
    fn senseless_alerts_are_refused() {
        assert_eq!(alert(true, 1.0).check(), Ok(()));
        for change in [
            (|a| a.name = " ".into()) as fn(&mut Alert),
            |a| a.index = "_all".into(),
            |a| a.every_ms = 1,
            |a| a.last_ms = 0,
            |a| a.limit = f64::NAN,
            |a| a.time_field.clear(),
        ] {
            let mut a = alert(true, 1.0);
            change(&mut a);
            assert!(a.check().is_err());
        }
    }

    #[test]
    fn numbers_in_words() {
        assert_eq!(
            [100.0, 0.5, 12.345, 0.0, 0.001].map(plain),
            ["100", "0.5", "12.35", "0", "1e-3"]
        );
        assert_eq!(
            [60_000, 300_000, 86_400_000, 90_000].map(length),
            ["minute", "5 minutes", "day", "90 seconds"]
        );
    }
}
