//! Alerts: a search that is repeated, and people who are told when its number passes a limit. They are checked in this
//! program itself, so that one computer is enough. In the desktop program people set them up in the window; elsewhere they
//! are in the config file, and the page only shows them.
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, Method, StatusCode},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Notify, Semaphore};

use crate::{
    computed::Computed,
    db::Error,
    keep, post,
    query::{self, Chart, Filter, Metric, Scope},
    send::{self, Target},
    server::{App, Body},
};

const SECOND: i64 = 1_000;
const DAY: i64 = 86_400 * SECOND;
/// So many are checked at the same time in one database.
const AT_ONCE: usize = 8;
/// How often it is looked whether the index and its fields are there: when they are, and when something was missing.
const LOOKED: [Duration; 2] = [Duration::from_secs(3600), Duration::from_secs(60)];
/// The longest name of a value, and the longest error, in a message.
const NAME: usize = 80;
const ERROR: usize = 300;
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
    /// Where the times in the query were written. Empty: UTC.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub zone: String,
    pub metric: Metric,
    /// Each value of this field is measured for itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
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
    fn chart(&self, now: i64) -> Result<Chart, String> {
        let time = (self.time_field.as_str(), self.nanos, now - self.last_ms, now);
        Ok(Chart::number(
            Scope::of(
                &self.index,
                &self.query,
                self.filters.clone(),
                self.computed.clone(),
                &self.zone,
                time,
            )?,
            self.metric.clone(),
        ))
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
        if self.by.as_ref().is_some_and(|by| by.is_empty()) {
            return Err("Choose the field whose values are watched".into());
        }
        self.request().map(drop)
    }

    /// Whether both measure the same. The limit, how often it is asked and who is told make no difference.
    fn measures_as(&self, other: &Self) -> bool {
        let same = |a: &Self| Self {
            name: String::new(),
            on: true,
            limit: 0.0,
            every_ms: 0,
            last_ms: 0,
            send: Vec::new(),
            view: String::new(),
            ..a.clone()
        };
        same(self) == same(other)
    }

    /// What happens between two checks that is not seen. Nothing when they follow each other closely enough.
    pub fn gap(&self) -> Option<String> {
        (self.every_ms > self.last_ms).then(|| {
            let (every, last) = (length(self.every_ms), length(self.last_ms));
            format!("it is checked every {every} and looks at the last {last}: what happens in between is not seen")
        })
    }

    /// A number of it as people read it. One that is close to the limit has as many digits as it takes to see the difference.
    fn number(&self, v: f64) -> String {
        let text = plain(v);
        if v != self.limit && text == plain(self.limit) {
            return v.to_string();
        }
        text
    }

    /// The path and the body of what is asked.
    fn request(&self) -> Result<(String, Value), String> {
        let chart = self.chart(now())?;
        let body = match &self.by {
            Some(by) => query::groups(&chart.scope, &self.metric, by, self.above)?,
            None => chart.scope.dressed(chart.body()?)?,
        };
        Ok((query::counts(&chart.scope)?, body))
    }

    /// Which values an answer does not show. Those above a limit are the largest of all; of any others the database gives only
    /// those with the most documents.
    fn leaves_out(&self, answer: &Value) -> String {
        let largest = self.above && !matches!(self.metric, Metric::Formula { .. });
        let rest = answer["aggregations"]["split"]["sum_other_doc_count"].as_u64();
        match &self.by {
            Some(by) if !largest && rest.is_some_and(|n| n > 0) => format!(
                "{by} has more than {0} values, and only the {0} with the most documents are watched",
                query::GROUPS
            ),
            _ => String::new(),
        }
    }

    fn over(&self, v: Option<f64>) -> bool {
        v.is_some_and(|v| if self.above { v > self.limit } else { v < self.limit })
    }

    fn limit(&self) -> String {
        format!(
            "{} {}",
            if self.above { "more than" } else { "less than" },
            plain(self.limit)
        )
    }

    fn said(&self, value: Option<f64>) -> String {
        let (what, last) = (self.metric.words(), length(self.last_ms));
        match value {
            Some(1.0) if matches!(self.metric, Metric::Count {}) => format!("1 document in the last {last}"),
            Some(v) => format!("{} {what} in the last {last}", self.number(v)),
            None => format!("nothing to measure in the last {last}"),
        }
    }
}

pub fn named(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.chars().count() > 100 || name.contains(char::is_control) {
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

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug, Default)]
#[serde(rename_all = "snake_case")]
enum State_ {
    /// Not checked yet.
    #[default]
    New,
    Quiet,
    Ringing,
    Failed,
}

/// So many values over the limit are kept in mind.
const KNOWN: usize = 1000;

/// What a check found.
enum Found {
    One(Option<f64>),
    /// A number for each value of a field. All that were over the limit before are among them, unless nothing is left of them.
    /// `more`: there are others.
    Each {
        found: Vec<(String, Option<f64>)>,
        more: bool,
    },
}

/// A value of the field that is over the limit.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Group {
    name: String,
    value: f64,
    since: i64,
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
    /// What is wrong with the alert itself: it would be quiet for ever.
    warning: String,
    /// What is not looked at: it may ring, and not for everything.
    partly: String,
    /// The values that are over the limit, the worst first.
    groups: Vec<Group>,
    /// Checks that failed in a row.
    #[serde(skip)]
    failed: u32,
    /// Whether people were told last that it rings.
    #[serde(skip)]
    told: bool,
    /// It rings, and there is nothing to measure any longer.
    #[serde(skip)]
    empty: bool,
    /// When it was looked the last time whether the index and its fields are there.
    #[serde(skip)]
    looked: Option<Instant>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Entry {
    at: i64,
    text: String,
}

/// What has to be known of an alert after a restart: else people would be told twice that it rings, and never that it is over.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Memory {
    alert: Alert,
    state: State_,
    since: i64,
    failed: u32,
    told: bool,
    empty: bool,
    groups: Vec<Group>,
    log: VecDeque<Entry>,
    /// What people are told and has not arrived yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    letters: Vec<post::Letter>,
}

impl Memory {
    fn of(alert: &Alert, s: &Status, letters: Vec<post::Letter>) -> Self {
        Self {
            alert: alert.clone(),
            state: s.state,
            since: s.since,
            failed: s.failed.min(FAILED),
            told: s.told,
            empty: s.empty,
            groups: s.groups.clone(),
            log: s.log.clone(),
            letters,
        }
    }

    fn status(self) -> Status {
        Status {
            state: self.state,
            since: self.since,
            failed: self.failed,
            told: self.told,
            empty: self.empty,
            groups: self.groups,
            log: self.log,
            ..Default::default()
        }
    }
}

impl Status {
    /// What is worth keeping has changed when this has.
    fn mark(&self) -> (State_, i64, u32, bool, bool, Option<i64>, usize) {
        let last = self.log.front().map(|e| e.at);
        let failed = self.failed.min(FAILED);
        (
            self.state,
            self.since,
            failed,
            self.told,
            self.empty,
            last,
            self.log.len(),
        )
    }

    fn note(&mut self, text: String) {
        self.log.push_front(Entry { at: now(), text });
        self.log.truncate(LOG);
    }

    fn turn(&mut self, to: State_) {
        if self.state != to {
            (self.state, self.since) = (to, now());
        }
    }

    /// The alert was changed. When it measures the `same` all the same, people hear when that is over. Else it begins anew, and
    /// who was told that it rings is told so.
    fn changed(self, a: &Alert, same: bool) -> (Self, Option<Notice>) {
        let mut new = Self {
            log: self.log,
            ..Default::default()
        };
        if same {
            (new.told, new.empty) = (self.told, self.empty);
            new.groups = if self.told { self.groups } else { Vec::new() };
            return (new, None);
        }
        let news = self.told.then(|| {
            let text = "it was ringing, and measures something else from now on".to_string();
            new.note(text.clone());
            Notice::new(format!("Changed: {}", a.name), text)
        });
        (new, news)
    }

    /// Takes in what a check found, and gives what people are to be told.
    fn take(&mut self, a: &Alert, found: Result<Found, String>) -> Option<Notice> {
        self.checked = now();
        let found = match found {
            Ok(v) => v,
            Err(e) => {
                self.failed += 1;
                let e = short(&e, ERROR);
                let news = self.failed == FAILED;
                if self.failed == 1 || self.error != e {
                    self.note(format!("Not checked: {e}"));
                }
                self.error = e.clone();
                self.turn(State_::Failed);
                return news.then(|| Notice::new(format!("Not checked: {}", a.name), e));
            }
        };
        let (mut least, mut beyond) = (false, Vec::new());
        let (value, over) = match found {
            Found::One(v) => (v, None),
            Found::Each { found, more } => {
                let worse = |x: f64, y: f64| if a.above { y.total_cmp(&x) } else { x.total_cmp(&y) };
                let (mut all, mut silent): (Vec<_>, Vec<_>) = (vec![], vec![]);
                for (name, v) in found {
                    match v {
                        Some(v) => all.push((name, v)),
                        None => silent.push(name),
                    }
                }
                // (what was too little and is not there at all now has not become more)
                let still =
                    |g: &&Group| !a.above && (silent.contains(&g.name) || all.iter().all(|(n, _)| *n != g.name));
                let counted = matches!(a.metric, Metric::Count {});
                let still: Vec<_> = self.groups.iter().filter(still).collect();
                let still = still
                    .into_iter()
                    .map(|g| (g.name.clone(), if counted { 0.0 } else { g.value }));
                let still: Vec<_> = still.take(query::GROUPS).collect();
                all.extend(still);
                all.sort_by(|x, y| worse(x.1, y.1));
                let value = all.first().map(|g| g.1);
                // (the largest are looked at: when all of them are over the limit, others may be as well)
                least = more && a.above && all.iter().all(|g| a.over(Some(g.1)));
                all.retain(|g| a.over(Some(g.1)));
                // (what does not fit is neither new nor over)
                beyond = all.split_off(all.len().min(KNOWN));
                (value, Some(all))
            }
        };
        let said = match &over {
            Some(over) if !over.is_empty() => listed(a, over, least),
            Some(_) => "nothing is over the limit".into(),
            None => a.said(value),
        };
        if self.failed > 0 {
            self.note(format!("Checked again: {said}"));
        }
        let was_silent = self.failed >= FAILED;
        (self.failed, self.value) = (0, value);
        self.error.clear();
        if self.told && over.is_none() && value.is_none() {
            // (less than the limit is also nothing at all; but it is something else, and people should know)
            let news = !self.empty;
            self.told = !a.above;
            self.empty = self.told;
            self.turn(if self.told { State_::Ringing } else { State_::Quiet });
            let text = format!("{said}. Before, it was {}", a.limit());
            if news {
                self.note(text.clone());
                return Some(Notice::new(format!("Nothing to measure: {}", a.name), text));
            }
            return was_silent.then(|| Notice::new(format!("Checked again: {}", a.name), text));
        }
        if std::mem::take(&mut self.empty) {
            self.note(format!("There is something to measure again: {said}"));
        }
        let rings = a.over(value);
        let (mut new, mut gone) = (vec![], vec![]);
        if let Some(over) = over {
            let before = std::mem::take(&mut self.groups);
            let since = |name: &str| before.iter().find(|g| g.name == name).map(|g| g.since);
            if before.len() < KNOWN {
                new = over.iter().filter(|(n, _)| since(n).is_none()).cloned().collect();
            }
            gone = before
                .iter()
                .filter(|g| over.iter().chain(&beyond).all(|(n, _)| *n != g.name))
                .map(|g| g.name.clone())
                .collect();
            let group = |(name, value): (String, f64)| Group {
                since: since(&name).unwrap_or_else(now),
                name,
                value,
            };
            self.groups = over.into_iter().map(group).collect();
        } else {
            self.groups.clear();
        }
        self.turn(if rings { State_::Ringing } else { State_::Quiet });
        // (while one rings already, people hear of each other one that comes or goes)
        if rings && self.told && !(new.is_empty() && gone.is_empty()) {
            let mut text = vec![];
            if !new.is_empty() {
                text.push(format!("{}, {}", listed(a, &new, false), a.limit()));
            }
            if !gone.is_empty() {
                text.push(format!("no longer {}: {}", a.limit(), some(gone, NAME, false)));
            }
            let title = if new.is_empty() {
                format!("Partly over: {}", a.name)
            } else {
                a.name.clone()
            };
            self.note(text.join("; "));
            return Some(Notice::new(title, text.join("; ")));
        }
        if rings != self.told {
            self.told = rings;
            let limit = a.limit();
            let (title, text) = if rings {
                (a.name.clone(), format!("{said}, {limit}"))
            } else {
                let text = if gone.is_empty() {
                    format!("{said}, no longer {limit}")
                } else {
                    format!("no longer {limit}: {}", some(gone, NAME, false))
                };
                (format!("Over: {}", a.name), text)
            };
            self.note(text.clone());
            return Some(Notice::new(title, text));
        }
        was_silent.then(|| Notice::new(format!("Checked again: {}", a.name), said))
    }
}

/// Whether a time zone is one. Only told: this computer may know fewer of them than the database, or none.
fn unknown(zone: &str) -> Option<String> {
    use jiff::tz::TimeZone;
    let offset = zone.strip_prefix(['+', '-']).is_some_and(|rest| {
        let plain = |c: char| c.is_ascii_digit() || c == ':';
        !rest.is_empty() && rest.chars().all(plain)
    });
    let known = || TimeZone::get(zone).is_ok() || TimeZone::get("Europe/Berlin").is_err();
    (!zone.is_empty() && !offset && !known()).then(|| {
        format!(
            "there may be no time zone {zone:?}, and then it cannot be checked. Write it as Europe/Berlin or +02:00"
        )
    })
}

/// A text on one line, and not too long for a message.
fn short(text: &str, most: usize) -> String {
    let plain = text.chars().map(|c| if c.is_control() { ' ' } else { c });
    if text.chars().count() <= most {
        return plain.collect();
    }
    plain.take(most - 1).chain(['…']).collect()
}

/// Names, and not too many of them for a message.
fn some(mut names: Vec<String>, long: usize, least: bool) -> String {
    const MOST: usize = 10;
    let more = names.len().saturating_sub(MOST);
    names.truncate(MOST);
    let text = names.iter().map(|n| short(n, long)).collect::<Vec<_>>().join(", ");
    if more > 0 {
        format!("{text} and {}{more} more", if least { "at least " } else { "" })
    } else {
        text
    }
}

/// "pay: 132 documents in the last 5 minutes, web: 120"
/// `least`: there may be others.
fn listed(a: &Alert, groups: &[(String, f64)], least: bool) -> String {
    let one = |(i, (name, v)): (usize, &(String, f64))| {
        let name = if name.is_empty() {
            "(empty)".into()
        } else {
            short(name, NAME)
        };
        format!("{name}: {}", if i == 0 { a.said(Some(*v)) } else { a.number(*v) })
    };
    some(groups.iter().enumerate().map(one).collect(), NAME + 120, least)
}

/// What people are told.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Notice {
    pub title: String,
    pub text: String,
    pub at: i64,
    /// The page that shows it, when it has an address others can open.
    pub link: Option<String>,
}

impl Notice {
    pub fn new(title: String, text: String) -> Self {
        Self {
            title,
            text,
            at: now(),
            link: None,
        }
    }
}

/// An alert while it is watched.
struct Watch {
    next: Instant,
    /// The number of the check that is running. 0: none is.
    turn: u64,
    status: Status,
}

impl Watch {
    /// To be checked at once.
    fn new(status: Status) -> Self {
        Self {
            next: Instant::now(),
            turn: 0,
            status,
        }
    }
}

pub type Tell = Box<dyn Fn(&Notice) + Send + Sync>;

#[derive(Default)]
pub struct Alerts {
    /// The file they are kept in, where they can be changed.
    path: Option<PathBuf>,
    /// The file with what people were told, and whether there is something new for it.
    memory: Option<PathBuf>,
    dirty: AtomicBool,
    /// What people have to know about files that could not be read.
    pub lost: Option<String>,
    pub trouble: keep::Trouble,
    /// The address of the page, for a link in a message.
    pub url: Option<String>,
    kept: Mutex<Kept>,
    now: Mutex<HashMap<String, Watch>>,
    turns: AtomicU64,
    /// Messages that did not arrive yet.
    pub letters: post::Letters,
    changed: Notify,
    /// Shows a message of the system.
    pub tell: Option<Tell>,
}

impl Alerts {
    /// Those of the config file.
    pub fn fixed(
        alerts: Vec<Alert>,
        targets: Vec<Target>,
        url: Option<String>,
        memory: Option<PathBuf>,
    ) -> Result<Self, String> {
        for a in &alerts {
            for said in a.gap().into_iter().chain(unknown(&a.zone)) {
                eprintln!("ryvista: the alert {:?}: {said}", a.name);
            }
        }
        Self::of(Kept { alerts, targets }, url, memory)
    }

    fn of(kept: Kept, url: Option<String>, memory: Option<PathBuf>) -> Result<Self, String> {
        let (known, lost): (Vec<Memory>, _) = match &memory {
            Some(path) if !kept.alerts.is_empty() => keep::read(path)?,
            _ => Default::default(),
        };
        // (one that was changed in the meantime begins anew)
        let known = known.into_iter().filter(|m| kept.alerts.contains(&m.alert));
        let letters = post::Letters::default();
        let mut now = HashMap::new();
        for mut m in known {
            let name = m.alert.name.clone();
            letters.restore(&name, std::mem::take(&mut m.letters));
            now.insert(name, Watch::new(m.status()));
        }
        let all = Self {
            dirty: AtomicBool::new(!kept.alerts.is_empty()),
            kept: Mutex::new(kept),
            letters,
            now: Mutex::new(now),
            url,
            memory,
            lost,
            ..Default::default()
        };
        // (told at the start, and not when there is something to write down)
        all.save()?;
        Ok(all)
    }

    /// Writes down what people were told, when something is new.
    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.memory else { return Ok(()) };
        if !self.dirty.swap(false, Ordering::Relaxed) {
            return Ok(());
        }
        let all: Vec<Memory> = {
            let (kept, now) = (self.kept.lock().unwrap(), self.now.lock().unwrap());
            let one = |a: &Alert| Some(Memory::of(a, &now.get(&a.name)?.status, self.letters.of(&a.name)));
            kept.alerts.iter().filter_map(one).collect()
        };
        keep::write(path, &all).map_err(|e| {
            self.dirty.store(true, Ordering::Relaxed);
            format!("What the alerts have told cannot be written down, and is told once more after a new start. {e}")
        })
    }

    /// There is something new to write down.
    pub fn new_to_keep(&self) {
        self.dirty.store(true, Ordering::Relaxed);
        self.changed.notify_one();
    }

    /// Those people change in the window of the desktop program.
    pub fn read(path: PathBuf) -> Result<Self, String> {
        let (kept, lost) = keep::read(&path)?;
        let all = Self::of(kept, None, Some(path.with_file_name("alerts-told.json")))?;
        Ok(Self {
            path: Some(path),
            lost: lost.or(all.lost),
            ..all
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
        keep::write(path, &next)?;
        *kept = next;
        drop(kept);
        self.new_to_keep();
        Ok(())
    }

    /// The alerts that look into a database.
    pub fn of_database(&self, db: &str) -> Vec<String> {
        let kept = self.kept.lock().unwrap();
        kept.alerts
            .iter()
            .filter(|a| a.db == db)
            .map(|a| a.name.clone())
            .collect()
    }

    /// A database has another name: nothing else changes.
    pub fn rename_database(&self, old: &str, new: &str) -> Result<(), Error> {
        if self.of_database(old).is_empty() {
            return Ok(());
        }
        self.change(|k| {
            for a in k.alerts.iter_mut().filter(|a| a.db == old) {
                a.db = new.into();
                if let Some(view) = crate::own::led_to(&a.view, old, new) {
                    a.view = view;
                }
            }
            Ok(())
        })
    }

    pub fn remove_database(&self, db: &str) -> Result<(), Error> {
        if self.of_database(db).is_empty() {
            return Ok(());
        }
        self.remove(|a| a.db == db)
    }

    /// Removes alerts, and all that is known of them: another one may get the name.
    fn remove(&self, which: impl Fn(&Alert) -> bool) -> Result<(), Error> {
        let mut gone = Vec::new();
        self.change(|k| {
            gone.extend(k.alerts.iter().filter(|a| which(a)).map(|a| a.name.clone()));
            k.alerts.retain(|a| !which(a));
            Ok(())
        })?;
        for name in gone {
            self.forget(&name);
        }
        self.new_to_keep();
        Ok(())
    }

    fn forget(&self, name: &str) {
        self.now.lock().unwrap().remove(name);
        self.letters.alert_removed(name);
    }

    /// Someone signed in to this database: what could not be checked is checked at once.
    pub fn signed_in(&self, db: &str) {
        let kept = self.kept.lock().unwrap();
        let mut now = self.now.lock().unwrap();
        for a in kept.alerts.iter().filter(|a| a.db == db) {
            if let Some(w) = now.get_mut(&a.name)
                && w.status.failed > 0
            {
                w.next = Instant::now();
            }
        }
        drop((now, kept));
        self.changed.notify_one();
    }

    /// Where an alert is told, when it still is told there.
    pub fn target_of(&self, alert: &str, name: &str) -> Option<Target> {
        let kept = self.kept.lock().unwrap();
        let a = kept.alerts.iter().find(|a| a.name == alert)?;
        let told = a.send.iter().any(|s| s == name);
        kept.targets.iter().find(|t| told && t.name == name).cloned()
    }

    /// Writes down what happened to an alert.
    pub fn note(&self, alert: &str, text: String) {
        if let Some(w) = self.now.lock().unwrap().get_mut(alert) {
            w.status.note(text);
        }
        self.new_to_keep();
    }

    /// The alerts that are to be checked now, with a number for each check, and how long it is until the next one. One that
    /// is still being checked is not among them.
    fn due(&self) -> (Vec<(Alert, u64)>, Duration) {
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
            let w = now
                .entry(a.name.clone())
                .or_insert_with(|| Watch::new(Status::default()));
            if w.turn != 0 {
                continue;
            }
            let every = Duration::from_millis(a.every_ms as u64);
            if w.next <= t {
                // (a computer that slept does not catch up on what it missed)
                w.next = t + every;
                w.turn = self.turns.fetch_add(1, Ordering::Relaxed) + 1;
                due.push((a, w.turn));
            } else {
                wait = wait.min(w.next - t);
            }
        }
        (due, wait)
    }
}

pub async fn run(app: Arc<App>) {
    // (a database that does not answer holds up only its own alerts)
    let mut places = HashMap::<String, Arc<Semaphore>>::new();
    post::go_on(&app);
    loop {
        app.sessions.clean();
        app.guesses.clean();
        let saved = app.clone();
        // (a disk may be far away, and slow)
        let saved = tokio::task::spawn_blocking(move || saved.alerts.save()).await;
        if let Ok(r) = saved {
            app.alerts.trouble.of(&r);
        }
        let (due, wait) = app.alerts.due();
        for (a, turn) in due {
            let place = places.entry(a.db.clone());
            let place = place.or_insert_with(|| Arc::new(Semaphore::new(AT_ONCE))).clone();
            let run = Turn(app.clone(), a.name.clone(), turn);
            tokio::spawn(async move {
                let _place = place.acquire().await;
                one(&run.0, &a, turn).await;
            });
        }
        tokio::select! { _ = tokio::time::sleep(wait) => {}, _ = app.alerts.changed.notified() => {} }
    }
}

/// A check that is running. When it ends, however it does, the alert can be checked again.
struct Turn(Arc<App>, String, u64);

impl Drop for Turn {
    fn drop(&mut self) {
        let Turn(app, name, turn) = self;
        if let Ok(mut now) = app.alerts.now.lock()
            && let Some(w) = now.get_mut(name)
            && w.turn == *turn
        {
            w.turn = 0;
        }
        app.alerts.changed.notify_one();
    }
}

async fn one(app: &Arc<App>, a: &Alert, turn: u64) {
    let before = {
        let now = app.alerts.now.lock().unwrap();
        let w = now.get(&a.name).filter(|w| w.turn == turn);
        w.map(|w| w.status.groups.iter().map(|g| g.name.clone()).collect())
    };
    let found = value(app, a, before.unwrap_or_default()).await;
    let looked = {
        let now = app.alerts.now.lock().unwrap();
        let Some(w) = now.get(&a.name).filter(|w| w.turn == turn) else {
            return;
        };
        let every = LOOKED[usize::from(!w.status.warning.is_empty())];
        w.status.looked.is_some_and(|at| at.elapsed() < every)
    };
    let (found, partly) = match found {
        Ok((found, partly)) => (Ok(found), partly),
        Err(e) => (Err(e), String::new()),
    };
    // (what does not exist has no documents, and that looks as if all was well)
    let warning = match &found {
        Ok(_) if !looked => wrong(app, a).await,
        _ => None,
    };
    // (it may have been changed or removed in the meantime)
    let targets = {
        let kept = app.alerts.kept.lock().unwrap();
        if !kept.alerts.contains(a) {
            return;
        }
        let wanted = kept.targets.iter().filter(|t| a.send.contains(&t.name));
        wanted.cloned().collect::<Vec<_>>()
    };
    let (notice, letters) = match app.alerts.now.lock().unwrap().get_mut(&a.name) {
        Some(w) if w.turn == turn => {
            if let Some(warning) = warning {
                w.status.looked = Some(Instant::now());
                if w.status.warning != warning && !warning.is_empty() {
                    w.status.note(warning.clone());
                    eprintln!("ryvista: the alert {:?}: {warning}", a.name);
                }
                w.status.warning = warning;
            }
            if found.is_ok() {
                if w.status.partly != partly && !partly.is_empty() {
                    w.status.note(partly.clone());
                    eprintln!("ryvista: the alert {:?}: {partly}", a.name);
                }
                w.status.partly = partly;
            }
            // (on a server nobody may be looking at the page)
            if let Err(e) = &found
                && w.status.failed == 0
                && app.own.is_none()
            {
                eprintln!(
                    "ryvista: the alert {:?} could not be checked: {}",
                    a.name,
                    short(e, ERROR)
                );
            }
            let before = w.status.mark();
            let link = (app.alerts.url.as_ref())
                .filter(|_| a.view.starts_with('#'))
                .map(|url| format!("{url}/{}", a.view));
            let notice = w.status.take(a, found).map(|n| Notice { link, ..n });
            if w.status.mark() != before || notice.is_some() {
                app.alerts.dirty.store(true, Ordering::Relaxed);
            }
            // (while nobody can write down that it was told, and not what)
            let tell = |n: &Notice| {
                let of = |t: &Target| app.alerts.letters.tell(t, &a.name, n);
                targets.iter().flat_map(of).collect()
            };
            let letters: Vec<u64> = notice.as_ref().map(tell).unwrap_or_default();
            (notice, letters)
        }
        _ => return,
    };
    if let (Some(tell), Some(notice)) = (&app.alerts.tell, &notice) {
        tell(notice);
    }
    post::send_all(app, letters);
}

/// What of an alert is not there: its index, or fields it needs. Empty: all of it is. Nothing when it cannot be found out.
async fn wrong(app: &App, a: &Alert) -> Option<String> {
    let mut fields = a.metric.fields().ok()?;
    fields.extend([a.time_field.clone()]);
    fields.extend(a.by.clone());
    fields.retain(|f| !f.contains([',', '*']) && a.computed.iter().all(|c| c.name != *f));
    fields.dedup();
    let asked = query::index_path(&fields.join(",")).ok()?;
    let path = format!("/{}/_field_caps?fields={asked}", query::index_path(&a.index).ok()?);
    let db = app.at_work(&a.db).ok()?;
    let auth = app.own.as_ref().and_then(|_| app.sessions.any(&a.db));
    let v = db.read(auth.as_ref(), Method::GET, &path, None).await.ok()?;
    if v["indices"].as_array()?.is_empty() {
        return Some(format!("there is no index {} now", a.index));
    }
    let there = v["fields"].as_object()?;
    fields.retain(|f| !there.contains_key(f));
    Some(match fields.len() {
        0 => String::new(),
        1 => format!("no document in {} has the field {}", a.index, fields[0]),
        _ => format!("no document in {} has the fields {}", a.index, fields.join(", ")),
    })
}

/// The number of an alert now, and what it leaves out. None when there was nothing to measure. `before`: the values that were
/// over the limit.
async fn value(app: &App, a: &Alert, mut before: Vec<String>) -> Result<(Found, String), String> {
    let text = |e: Error| match e.status {
        StatusCode::UNAUTHORIZED if app.own.is_some() => format!("sign in to {} first", a.db),
        StatusCode::UNAUTHORIZED => format!("{} needs a user in the config file", a.db),
        _ => e.message,
    };
    let db = app.at_work(&a.db).map_err(text)?;
    // (elsewhere there are many people, and none of them has lent a login for this)
    let auth = app.own.as_ref().and_then(|_| app.sessions.any(&a.db));
    let (path, body) = a.request()?;
    let ask = async |body: Value| {
        let v = db.read_long(auth.as_ref(), Method::POST, &path, Some(body)).await;
        let v = v.map_err(text)?;
        if v["timed_out"] == true || v["_shards"]["failed"].as_u64().is_some_and(|n| n > 0) {
            return Err(format!("{} gave only a part of the answer", a.db));
        }
        Ok(v)
    };
    let v = ask(body.clone()).await?;
    if a.by.is_some() {
        let mut found = query::grouped(&a.metric, &v)?;
        let more = found.len() >= query::GROUPS;
        let partly = a.leaves_out(&v);
        // those that were over the limit may still be, and not be among the first any longer
        let known: HashSet<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
        before.retain(|name| !known.contains(name.as_str()));
        if more && !before.is_empty() {
            let v = ask(query::these_groups(body, &before)).await?;
            found.extend(query::grouped(&a.metric, &v)?);
        }
        return Ok((Found::Each { found, more }, partly));
    }
    let docs = v["hits"]["total"]["value"].as_f64().unwrap_or(0.0);
    let one = a.metric.value(&v["aggregations"], docs)?;
    Ok((Found::One(one), String::new()))
}

pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as i64
}

/// A number with two places behind the point, and a small one with its first three digits.
fn plain(v: f64) -> String {
    let places = match v.abs() {
        0.0 | 0.01.. => 2,
        small => 2 - small.log10().floor() as i32,
    };
    if places > 9 {
        return format!("{v:.2e}");
    }
    let text = format!("{v:.*}", places as usize);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.into()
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
        .map(|a| json!({"alert": a, "status": now.get(&a.name).map(|w| w.status.clone()).unwrap_or_default()}))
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
    let (name, new) = (p.new.name.clone(), p.new.clone());
    let old = p.old.as_deref();
    let mut same = false;
    app.alerts.change(|k| {
        same = (k.alerts.iter()).any(|a| Some(a.name.as_str()) == old && a.measures_as(&p.new));
        place(&mut k.alerts, |a| &a.name, old, p.new)
    })?;
    let mut now = app.alerts.now.lock().unwrap();
    // (what was found belongs to the alert as it was. What happened stays, and who was told that it rings hears when it is over)
    let was = now.remove(old.unwrap_or(&name)).map(|w| w.status);
    match old {
        Some(old) => app.alerts.letters.alert_renamed(old, &name),
        None => app.alerts.letters.alert_removed(&name),
    }
    // (a new one has nothing to do with one that had its name)
    let was = was.filter(|_| old.is_some()).unwrap_or_default();
    let (status, news) = was.changed(&new, same);
    now.insert(name, Watch::new(status));
    drop(now);
    if let Some(n) = news {
        let targets = {
            let kept = app.alerts.kept.lock().unwrap();
            let wanted = kept.targets.iter().filter(|t| new.send.contains(&t.name));
            wanted.cloned().collect::<Vec<_>>()
        };
        let letters = targets.iter().flat_map(|t| app.alerts.letters.tell(t, &new.name, &n));
        post::send_all(&app, letters.collect());
    }
    app.alerts.new_to_keep();
    Ok(Json(json!({})))
}

pub async fn remove(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.alerts.remove(|a| a.name == n.name)?;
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
    if let Some(old) = &p.old {
        app.alerts.letters.target_renamed(old, &name);
    }
    app.alerts.letters.again();
    Ok(Json(json!({})))
}

pub async fn remove_target(State(app): Shared, Body(n): Body<Named>) -> Reply {
    app.alerts.change(|k| {
        k.targets.retain(|t| t.name != n.name);
        k.alerts.iter_mut().for_each(|a| a.send.retain(|s| *s != n.name));
        Ok(())
    })?;
    app.alerts.letters.target_removed(&n.name);
    app.alerts.new_to_keep();
    Ok(Json(json!({})))
}

/// Sends a message to a target, before it is kept.
pub async fn try_target(State(app): Shared, Body(p): Body<Put<Target>>) -> Reply {
    if app.alerts.path.is_none() {
        return Err(Error::new(StatusCode::NOT_FOUND, "There is nothing here"));
    }
    let target = complete(&app, p.old.as_deref(), p.new)?;
    let notice = Notice::new("Ryvista".into(), "This is a test: messages arrive here.".into());
    let mut wrong = Vec::new();
    for to in target.boxes() {
        if let Err(e) = send::send(&target, &to, &notice, "test").await {
            wrong.push(if to.is_empty() {
                e.text
            } else {
                format!("{to}: {}", e.text)
            });
        }
    }
    if !wrong.is_empty() {
        return Err(wrong.join("; ").into());
    }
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
        let mut take = |v: Result<Option<f64>, &str>| {
            let found = v.map(Found::One).map_err(String::from);
            s.take(&a, found).map(|n| (n.title, n.text))
        };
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

    /// Who changes what is measured is told of the first number over the new limit, and nothing is left of the old values.
    #[test]
    fn a_changed_alert_begins_anew() {
        let (mut a, mut s) = (alert(true, 100.0), Status::default());
        a.by = Some("service".into());
        let each = |n: &str| {
            let found = vec![(n.to_string(), Some(132.0))];
            Ok(Found::Each { found, more: false })
        };
        assert!(s.take(&a, each("pay")).is_some());
        let mut b = a.clone();
        (b.name, b.limit, b.send) = ("Other".into(), 120.0, vec!["bot".into()]);
        assert!(a.measures_as(&b));
        let (mut same, news) = s.clone().changed(&b, true);
        assert!(news.is_none() && same.groups.len() == 1);
        assert!(same.take(&b, each("pay")).is_none());
        for change in [
            (|a| a.index = "x".into()) as fn(&mut Alert),
            |a| a.by = Some("host".into()),
            |a| a.by = None,
            |a| a.above = false,
            |a| a.query = "x".into(),
            |a| a.db = "x".into(),
        ] {
            let mut b = a.clone();
            change(&mut b);
            assert!(!a.measures_as(&b));
        }
        let (mut other, news) = s.clone().changed(&b, false);
        assert_eq!(news.unwrap().title, "Changed: Other");
        assert!(other.groups.is_empty() && other.log.len() == 2);
        assert!(other.take(&b, each("host")).unwrap().text.starts_with("host: 132"));
        assert!(Status::default().changed(&b, false).1.is_none());
        // and where there are no values there is no list of them
        s.take(&a, Ok(Found::One(Some(3.0))));
        assert!(s.groups.is_empty());
    }

    #[test]
    fn what_is_left_out_is_told() {
        let answer = |rest: u64| json!({"aggregations": {"split": {"buckets": [], "sum_other_doc_count": rest}}});
        let mut a = alert(false, 17.0);
        assert_eq!(a.leaves_out(&answer(5)), "");
        a.by = Some("ip".into());
        assert!(a.leaves_out(&answer(5)).contains("ip has more than 100 values"));
        assert_eq!(a.leaves_out(&answer(0)), "");
        a.above = true;
        assert_eq!(a.leaves_out(&answer(5)), "");
        a.metric = Metric::Formula {
            field: "count() * 2".into(),
        };
        assert!(a.leaves_out(&answer(5)).contains("only the 100"));
    }

    #[test]
    fn time_zones_that_may_not_be_there() {
        for zone in ["", "Europe/Berlin", "UTC", "+02:00", "-0330"] {
            assert_eq!(unknown(zone), None);
        }
        assert!(unknown("Europe/Nowhere").unwrap().contains("Nowhere"));
    }

    #[test]
    fn nothing_measured_is_not_below_a_limit() {
        let (mut a, mut s) = (alert(false, 1.0), Status::default());
        assert!(s.take(&a, Ok(Found::One(Some(0.0)))).is_some());
        a.metric = serde_json::from_value(json!({"op": "avg", "field": "ms"})).unwrap();
        let mut s = Status::default();
        assert!(s.take(&a, Ok(Found::One(None))).is_none());
    }

    #[test]
    fn each_value_rings_for_itself() {
        let (mut a, mut s) = (alert(true, 100.0), Status::default());
        a.by = Some("service".into());
        let mut take = |all: &[(&str, f64)]| {
            let all = all.iter().map(|(n, v)| (n.to_string(), Some(*v))).collect();
            let told = s
                .take(
                    &a,
                    Ok(Found::Each {
                        found: all,
                        more: false,
                    }),
                )
                .map(|n| (n.title, n.text));
            let names: Vec<_> = s.groups.iter().map(|g| g.name.clone()).collect();
            (told, names.join(" "))
        };
        let say = |title: &str, text: &str| Some((title.to_string(), text.to_string()));
        assert_eq!(take(&[("web", 5.0), ("pay", 100.0)]), (None, "".into()));
        let text = "pay: 132 documents in the last 5 minutes, web: 120, more than 100";
        assert_eq!(
            take(&[("web", 120.0), ("pay", 132.0), ("x", 1.0)]),
            (say("Errors", text), "pay web".into())
        );
        assert_eq!(take(&[("web", 190.0), ("pay", 132.0)]), (None, "web pay".into()));
        let text = "auth: 101 documents in the last 5 minutes, more than 100; no longer more than 100: pay";
        assert_eq!(
            take(&[("web", 190.0), ("auth", 101.0)]),
            (say("Errors", text), "web auth".into())
        );
        let text = "no longer more than 100: auth";
        assert_eq!(
            take(&[("web", 190.0)]),
            (say("Partly over: Errors", text), "web".into())
        );
        assert_eq!(
            take(&[]),
            (say("Over: Errors", "no longer more than 100: web"), "".into())
        );
        assert_eq!(take(&[]), (None, "".into()));
        let many: Vec<_> = "abcdefghijkl"
            .char_indices()
            .map(|(i, _)| (&"abcdefghijkl"[i..=i], 200.0))
            .collect();
        assert!(take(&many).0.unwrap().1.contains("j: 200 and 2 more, more than 100"));
    }

    #[test]
    fn nothing_to_measure_is_not_the_end() {
        let none = || Ok(Found::One(None));
        let ms = json!({"op": "avg", "field": "ms"});
        for above in [false, true] {
            let (mut a, mut s) = (alert(above, 50.0), Status::default());
            a.metric = serde_json::from_value(ms.clone()).unwrap();
            let bad = if above { 90.0 } else { 10.0 };
            assert!(s.take(&a, Ok(Found::One(Some(bad)))).is_some());
            let told = s.take(&a, none()).unwrap();
            assert_eq!(told.title, "Nothing to measure: Errors");
            let limit = if above { "more" } else { "less" };
            assert_eq!(
                told.text,
                format!("nothing to measure in the last 5 minutes. Before, it was {limit} than 50")
            );
            assert!(s.take(&a, none()).is_none());
            assert_eq!(s.state, if above { State_::Quiet } else { State_::Ringing });
            let good = s.take(&a, Ok(Found::One(Some(50.0))));
            assert_eq!(good.map(|n| n.title), (!above).then(|| "Over: Errors".to_string()));
        }
    }

    #[test]
    fn what_is_silent_stays_so() {
        let (mut a, mut s) = (alert(false, 10.0), Status::default());
        a.by = Some("service".into());
        let each = |found: &[(&str, Option<f64>)], more| {
            let found = found.iter().map(|(n, v)| (n.to_string(), *v)).collect();
            Ok(Found::Each { found, more })
        };
        let text = s
            .take(&a, each(&[("pay", Some(0.0)), ("web", Some(50.0))], false))
            .unwrap()
            .text;
        assert_eq!(text, "pay: 0 documents in the last 5 minutes, less than 10");
        // after a day the database does not know it any longer
        assert!(s.take(&a, each(&[("web", Some(50.0))], false)).is_none());
        assert!(s.take(&a, each(&[], true)).is_none());
        assert_eq!((s.state, s.groups.len(), s.value), (State_::Ringing, 1, Some(0.0)));
        assert_eq!(
            s.take(&a, each(&[("pay", Some(10.0))], true)).unwrap().title,
            "Over: Errors"
        );
        // a number that cannot be measured any longer
        a.metric = serde_json::from_value(json!({"op": "avg", "field": "ms"})).unwrap();
        assert!(s.take(&a, each(&[("pay", Some(1.0))], true)).is_some());
        assert!(s.take(&a, each(&[("pay", None)], true)).is_none());
        assert_eq!(s.groups[0].value, 1.0);
    }

    #[test]
    fn messages_are_short_and_on_one_line() {
        let (mut a, mut s) = (alert(true, 1.0), Status::default());
        a.by = Some("service".into());
        let found = (0..50)
            .map(|i| (format!("{i}\n{}", "ж".repeat(600)), Some(5.0)))
            .collect();
        let text = s.take(&a, Ok(Found::Each { found, more: false })).unwrap().text;
        assert!(text.chars().count() < 1500 && !text.contains('\n'), "{text}");
        for _ in 0..FAILED - 1 {
            s.take(&a, Err("x".repeat(9000)));
        }
        assert!(s.take(&a, Err("x".repeat(9000))).unwrap().text.len() < 400);
    }

    #[test]
    fn a_value_that_has_gone_is_below_the_limit() {
        let mut a = alert(false, 10.0);
        a.by = Some("service".into());
        let (_, body) = a.request().unwrap();
        let range = |q: &Value| q["range"]["t"]["lt"].as_i64().unwrap() - q["range"]["t"]["gte"].as_i64().unwrap();
        let split = &body["aggs"]["split"];
        assert_eq!(range(&body["query"]["bool"]["filter"][0]), DAY);
        assert_eq!(range(&split["aggs"]["now"]["filter"]), a.last_ms);
        let answer = json!({"aggregations": {"split": {"buckets": [
            {"key": "web", "doc_count": 900, "now": {"doc_count": 50}},
            {"key": 7, "doc_count": 800, "now": {"doc_count": 0}},
        ]}}});
        let found = query::grouped(&a.metric, &answer).unwrap();
        assert_eq!(found, [("web".to_string(), Some(50.0)), ("7".to_string(), Some(0.0))]);
        a.by = Some(String::new());
        assert!(a.check().is_err());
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
    fn checks_that_leave_something_out() {
        let mut a = alert(true, 1.0);
        assert_eq!(a.gap(), None);
        a.every_ms = 3_600_000;
        let gap = a.gap().unwrap();
        assert!(gap.contains("every hour") && gap.contains("last 5 minutes"), "{gap}");
    }

    /// Only the largest hundred come from the database: the others that were over the limit are asked for by their names.
    #[test]
    fn very_many_values_are_over_the_limit() {
        let (mut a, mut s) = (alert(true, 10.0), Status::default());
        a.by = Some("address".into());
        let each = |all: &[std::ops::Range<u32>], v: f64| {
            let all = all.iter().cloned().flatten();
            let found = all.map(|n| (format!("{n:05}"), Some(v))).collect();
            Ok(Found::Each { found, more: true })
        };
        let text = s.take(&a, each(&[0..50, 50..100], 20.0)).unwrap().text;
        assert!(text.contains("00009: 20 and at least 90 more, more than 10"), "{text}");
        let text = s.take(&a, each(&[50..150, 0..50], 20.0)).unwrap().text;
        assert!(
            text.contains("00100: 20 documents") && !text.contains("no longer"),
            "{text}"
        );
        assert!(s.take(&a, each(&[20..120, 0..20, 120..150], 21.0)).is_none());
        // one of them is gone
        let text = s.take(&a, each(&[20..120, 1..20, 120..150], 21.0)).unwrap().text;
        assert_eq!(text, "no longer more than 10: 00000");
        // and there is an end to what is kept in mind
        assert!(s.take(&a, each(&[0..50, 50..5000], 21.0)).is_some());
        assert_eq!(s.groups.len(), KNOWN);
        assert!(s.take(&a, each(&[3000..5000, 0..KNOWN as u32], 21.0)).is_none());
        let body = query::these_groups(a.request().unwrap().1, &["x".into(), "y".into()]);
        let terms = &body["aggs"]["split"]["terms"];
        assert_eq!((&terms["include"], &terms["size"]), (&json!(["x", "y"]), &json!(2)));
    }

    #[test]
    fn what_was_told_is_known_after_a_restart() {
        let a = alert(true, 100.0);
        let again = |s: &Status| {
            let text = serde_json::to_string(&Memory::of(&a, s, Vec::new())).unwrap();
            serde_json::from_str::<Memory>(&text).unwrap().status()
        };
        let take = |s: &mut Status, v: f64| s.take(&a, Ok(Found::One(Some(v)))).map(|n| n.title);
        let mut s = Status::default();
        assert!(take(&mut s, 132.0).is_some());
        // it rings on, and people know
        let mut same = again(&s);
        assert_eq!((take(&mut same, 140.0), same.since, same.log.len()), (None, s.since, 1));
        assert_eq!(take(&mut again(&s), 3.0).unwrap(), "Over: Errors");
        // the database was not there either, when the program ended
        let mut failed = again(&s);
        for _ in 0..FAILED {
            failed.take(&a, Err("gone".into()));
        }
        assert_eq!(take(&mut again(&failed), 3.0).unwrap(), "Over: Errors");
        let mut never = Status::default();
        for _ in 0..FAILED {
            never.take(&a, Err("gone".into()));
        }
        assert_eq!(take(&mut again(&never), 3.0).unwrap(), "Checked again: Errors");
        assert!(take(&mut s, 3.0).is_some());
        assert_eq!(take(&mut again(&s), 3.0), None);
    }

    #[test]
    fn numbers_in_words() {
        assert_eq!(
            [100.0, 0.5, 12.345, 0.0, 0.001].map(plain),
            ["100", "0.5", "12.35", "0", "0.001"]
        );
        assert_eq!(
            [1.0 / 300.0, -0.00001234, 1e-12, -0.0, 1e15].map(plain),
            ["0.00333", "-0.0000123", "1.00e-12", "0", "1000000000000000"]
        );
        // what is over the limit does not look as if it was the limit
        let a = alert(true, 100.0);
        assert_eq!(a.said(Some(100.004)), "100.004 documents in the last 5 minutes");
        assert_eq!(a.said(Some(100.0)), "100 documents in the last 5 minutes");
        assert!(named(&"б".repeat(100)).is_ok() && named(&"б".repeat(101)).is_err());
        assert_eq!(
            [60_000, 300_000, 86_400_000, 90_000].map(length),
            ["minute", "5 minutes", "day", "90 seconds"]
        );
    }
}
