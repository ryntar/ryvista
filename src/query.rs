//! Turns what the page asks for into requests to the database. Only these bodies and paths are ever sent: there is no way
//! to pass a request of one's own through.
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    computed::{Computed, runtime},
    formula::{Formula, measured},
    kql::{self, Around},
};

/// The most rows of one answer.
pub const ROWS: usize = 500;
/// The most names of documents the live view asks for at once (the default `index.max_result_window`).
pub const IDS: usize = 10_000;
/// How moments are written in an answer: to the nanosecond, and as text, which no number of JavaScript cuts short.
const DATE: &str = "strict_date_optional_time_nanos";
const BARS: i64 = 1_000;
/// The most numbers a database works out for one panel: the values of a field, times the bars, times what is measured.
const NUMBERS: usize = 50_000;
/// How long the database may work on one search.
pub const TIMEOUT: &str = "20s";
pub const SECONDS: u64 = 20;
pub const KEEP: &str = "2m";
/// The longest text someone writes to ask for documents, and the most stars in it.
const TEXT: usize = 10_000;
const STARS: usize = 100;
/// The most stars in all that is asked at once: also in formulas, and in kinds of messages.
const ALL_STARS: usize = 1_000;
/// The longest expression for a kind of message. (`index.max_regex_length` is 1000)
const REGEXP: usize = 900;
/// Conditions beside it, and values in them.
const FILTERS: usize = 1_000;
/// The longest value of one: no index keeps a longer one.
const VALUE: usize = 32_766;

/// What is being looked at: the same for the table, the chart and the values of a field. There is none that asks for more than
/// a database can answer: each is checked when it is made.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields, remote = "Self")]
pub struct Scope {
    pub index: String,
    #[serde(default)]
    query: String,
    /// More of them, each for itself: one may be in one language, and the next in the other.
    #[serde(default)]
    also: Vec<String>,
    #[serde(default)]
    filters: Vec<Filter>,
    time: Option<Time>,
    #[serde(default)]
    computed: Vec<Computed>,
    /// Where someone wrote the times of the query. Empty: UTC.
    #[serde(default)]
    zone: String,
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // (the one that is derived)
        Self::deserialize(d)?.checked().map_err(serde::de::Error::custom)
    }
}

/// From `from` up to, but without, `to`, in milliseconds since 1970. Without one of them there is no end on that side.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Time {
    field: String,
    from: Option<i64>,
    to: Option<i64>,
    /// Some of the indices keep nanoseconds (`date_nanos`).
    #[serde(default)]
    nanos: bool,
}

impl Time {
    fn range(&self) -> Value {
        let mut range = json!({"format": "epoch_millis"});
        if let Some(from) = self.from {
            range["gte"] = from.into();
        }
        if let Some(to) = self.to {
            range["lt"] = to.into();
        }
        json!({"range": one(&self.field, range)})
    }

    fn sort(&self, order: &str) -> Value {
        let mut sort = json!({"order": order, "format": DATE});
        if self.nanos {
            // (without it Elasticsearch compares milliseconds of one index with nanoseconds of another; with it dates
            // before 1970 are an error, so only where it is needed)
            sort["numeric_type"] = "date_nanos".into();
        }
        json!([one(&self.field, sort)])
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Filter {
    Is {
        field: String,
        value: Value,
    },
    IsNot {
        field: String,
        value: Value,
    },
    OneOf {
        field: String,
        values: Vec<Value>,
    },
    /// From `from` up to and with `to`, or up to and without it.
    Between {
        field: String,
        from: Option<Value>,
        to: Option<Value>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        below: bool,
    },
    /// A part of a map. It does not reach over the line where east becomes west.
    Within {
        field: String,
        top: f64,
        left: f64,
        bottom: f64,
        right: f64,
    },
    Exists {
        field: String,
    },
    Missing {
        field: String,
    },
    /// Messages of a kind, with `*` for what changes in them.
    Like {
        field: String,
        pattern: String,
        /// The database keeps the words of this field, and not its text as a whole.
        words: bool,
    },
    Unlike {
        field: String,
        pattern: String,
        words: bool,
    },
}

/// Some documents of very many, drawn at random: what their messages are like.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawn {
    pub scope: Scope,
    field: String,
    /// How many documents. Of long ones fewer fit into an answer.
    size: usize,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub scope: Scope,
    #[serde(default = "hundred")]
    size: usize,
    #[serde(default)]
    oldest_first: bool,
    /// By the values of a field, and only then by time. `oldest_first` is then "smallest first".
    sort: Option<By>,
    pub cursor: Option<Cursor>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct By {
    field: String,
    /// For the indices among them that do not have the field.
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    nanos: bool,
    /// Whole numbers in some of the indices, and others in others.
    #[serde(default)]
    uneven: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub pit: String,
    after: Vec<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Histogram {
    pub scope: Scope,
    interval_ms: i64,
    time_zone: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Values {
    pub scope: Scope,
    field: String,
    #[serde(default = "ten")]
    size: usize,
    /// Also how many different ones there are, and of numbers and dates the range.
    #[serde(default)]
    about: About,
}

#[derive(Debug, Deserialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
enum About {
    #[default]
    Nothing,
    Values,
    Dates,
    Numbers,
}

/// How many documents have which numbers: bars from `from` to `to`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spread {
    pub scope: Scope,
    field: String,
    from: f64,
    to: f64,
    interval: f64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Docs {
    pub index: String,
    docs: Vec<Name>,
    #[serde(default)]
    computed: Vec<Computed>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Name {
    index: String,
    id: String,
}

fn hundred() -> usize {
    100
}

fn ten() -> usize {
    10
}

/// Whether someone wrote more letters than there may be. A letter may have four bytes, and nobody counts those.
pub fn longer(text: &str, than: usize) -> bool {
    text.len() > than && text.chars().count() > than
}

/// An index, several of them or a pattern, as a part of a path.
pub fn index_path(index: &str) -> Result<String, String> {
    let index = index.trim();
    if index.is_empty() {
        return Err("Choose an index first".into());
    }
    if index.len() > 2_000 {
        return Err("This list of indices is too long, use a pattern such as logs-*".into());
    }
    for part in index.split(',') {
        if part.is_empty() || part.starts_with('_') || part == "." || part == ".." {
            return Err(format!("{part:?} is no name of an index"));
        }
    }
    let mut out = String::new();
    for b in index.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b',' | b'*' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    Ok(out)
}

/// Where numbers are asked for.
pub fn counts(scope: &Scope) -> Result<String, String> {
    let keep = "error,timed_out,_shards.failed,_shards.failures.reason.reason,hits.total,aggregations";
    Ok(format!("/{}/_search?filter_path={keep}", index_path(&scope.index)?))
}

impl Scope {
    /// `time`: the field, whether it has nanoseconds, and from when to when.
    pub fn of(
        index: &str,
        query: &str,
        filters: Vec<Filter>,
        computed: Vec<Computed>,
        zone: &str,
        (field, nanos, from, to): (&str, bool, i64, i64),
    ) -> Result<Self, String> {
        let time = Some(Time {
            field: field.into(),
            from: Some(from),
            to: Some(to),
            nanos,
        });
        Self {
            index: index.into(),
            query: query.into(),
            also: vec![],
            filters,
            time,
            computed,
            zone: zone.into(),
        }
        .checked()
    }

    fn checked(mut self) -> Result<Self, String> {
        if self.also.len() > 10 {
            return Err("These are too many questions at once".into());
        }
        for query in self.also.iter_mut().chain([&mut self.query]) {
            let (text, stars) = kql::starred(query, true);
            if longer(&text, TEXT) || stars > STARS {
                return Err(format!(
                    "This question is too long: it can have {TEXT} letters and {STARS} stars"
                ));
            }
            *query = text;
        }
        if self.zone.len() > 100 {
            return Err("This is no time zone".into());
        }
        let mut count = 0;
        for f in &self.filters {
            let values: Vec<&Value> = match f {
                Filter::Is { value, .. } | Filter::IsNot { value, .. } => vec![value],
                Filter::OneOf { values, .. } => values.iter().collect(),
                Filter::Between { from, to, .. } => from.iter().chain(to).collect(),
                Filter::Like { pattern, .. } | Filter::Unlike { pattern, .. } => {
                    if longer(pattern, TEXT) {
                        return Err("This message is too long to be looked for".into());
                    }
                    vec![]
                }
                Filter::Within { .. } | Filter::Exists { .. } | Filter::Missing { .. } => vec![],
            };
            count += values.len().max(1);
            for v in values {
                if v.is_object() || v.is_array() || v.as_str().is_some_and(|t| t.len() > VALUE) {
                    return Err("A filter is for one value of a field, and this is none".into());
                }
            }
        }
        if count > FILTERS {
            return Err(format!("These are too many filters: there can be {FILTERS}"));
        }
        Ok(self)
    }

    fn around(&self) -> Around<'_> {
        Around {
            made: &self.computed,
            zone: &self.zone,
            time: self.time.as_ref().map_or("", |t| &t.field),
        }
    }

    fn query(&self) -> Value {
        let (mut must, mut not) = (Vec::new(), Vec::new());
        if let Some(t) = &self.time {
            must.push(t.range());
        }
        for text in [&self.query].into_iter().chain(&self.also).map(|q| q.trim()) {
            if !text.is_empty() && text != "*" {
                must.push(asked(text, self.around()));
            }
        }
        // (a match_phrase suits every type: a keyword or a number is compared as a whole. Of a computed field not every
        // database can be asked that, and there is nothing but the whole)
        let whole = |field: &str, v: &Value| {
            if let Some(day) = v.as_str().and_then(|t| self.around().moment(field, t)) {
                return day;
            }
            let how = if self.around().computed(field) {
                "term"
            } else {
                "match_phrase"
            };
            one(how, one(field, v.clone()))
        };
        for f in &self.filters {
            match f {
                Filter::Is { field, value } => must.push(whole(field, value)),
                Filter::IsNot { field, value } => not.push(whole(field, value)),
                Filter::OneOf { field, values } => {
                    let any: Vec<Value> = values.iter().map(|v| whole(field, v)).collect();
                    must.push(json!({"bool": {"should": any, "minimum_should_match": 1}}));
                }
                Filter::Between { field, from, to, below } => {
                    let ends = [("gte", from), (if *below { "lt" } else { "lte" }, to)];
                    let ends = ends
                        .iter()
                        .filter_map(|(k, v)| Some((k.to_string(), v.as_ref()?.clone())));
                    must.push(self.around().range(field, ends.collect()));
                }
                Filter::Within {
                    field,
                    top,
                    left,
                    bottom,
                    right,
                } => must.push(inside(field, [*top, *left, *bottom, *right])),
                Filter::Exists { field } => must.push(json!({"exists": {"field": field}})),
                Filter::Missing { field } => not.push(json!({"exists": {"field": field}})),
                Filter::Like { field, pattern, words } => must.push(like(field, pattern, *words)),
                Filter::Unlike { field, pattern, words } => not.push(like(field, pattern, *words)),
            }
        }
        json!({"bool": {"filter": must, "must_not": not}})
    }
}

/// What someone has written, in either of the two languages.
pub fn asked(text: &str, of: Around) -> Value {
    let text = kql::starred(text, true).0;
    let text = text.as_str();
    kql::read(text, of).unwrap_or_else(|| {
        of.text(json!({
            "query": text, "default_operator": "AND", "lenient": true, "analyze_wildcard": true
        }))
    })
}

/// Adds the computed fields to a request. They are worked out only where the request uses them.
fn dressed(computed: &[Computed], mut body: Value) -> Result<Value, String> {
    if stars(&body) > ALL_STARS {
        return Err(format!(
            "This asks for too much at once: all of it can have {ALL_STARS} stars"
        ));
    }
    if !computed.is_empty() {
        body["runtime_mappings"] = runtime(computed)?;
    }
    Ok(body)
}

/// The stars in all that is asked, wherever they come from: each is work for the database.
fn stars(body: &Value) -> usize {
    let of = |key: &String, v: &Value| match key.as_str() {
        "query_string" => v["query"].as_str().map_or(0, |t| kql::starred(t, true).1),
        "wildcard" | "regexp" => {
            let texts = v.as_object().into_iter().flat_map(Map::values);
            let texts = texts.filter_map(|v| v["value"].as_str());
            let of = |t: &str| match key.as_str() {
                "regexp" => t.matches(".*").count(),
                _ => kql::starred(t, false).1,
            };
            texts.map(of).sum()
        }
        _ => 0,
    };
    match body {
        Value::Array(all) => all.iter().map(stars).sum(),
        Value::Object(all) => all.iter().map(|(key, v)| of(key, v) + stars(v)).sum(),
        _ => 0,
    }
}

fn names(computed: &[Computed]) -> Value {
    computed.iter().map(|c| json!(c.name)).collect()
}

impl Scope {
    /// The request as it is sent: with the computed fields.
    pub fn dressed(&self, body: Value) -> Result<Value, String> {
        dressed(&self.computed, body)
    }
}

fn like(field: &str, pattern: &str, words: bool) -> Value {
    if !words {
        // (only the first line is in the pattern, without the spaces around it, and its words with one space between them: there
        // may be several, or a tab, but no other word)
        let (mut text, mut long, mut cut) = (String::new(), 0, false);
        for c in pattern.chars() {
            let next = match c {
                ' ' => "[ \t]+".into(),
                '*' => ".*".into(),
                c if c.is_ascii_punctuation() => format!("\\{c}"),
                c => c.to_string(),
            };
            // (a database takes no longer one. What comes then may be anything)
            long += next.chars().count();
            if long > REGEXP {
                cut = true;
                break;
            }
            text.push_str(&next);
        }
        let end = if cut { ".*" } else { "[ \t]*(\r?\n.*)?" };
        let text = kql::starred(&format!("[ \t]*{text}{end}"), false).0;
        return json!({"regexp": one(field, json!({"value": text}))});
    }
    // what stays the same: the words beside each other. One that changes in a part is left out
    let all: Vec<&str> = pattern.split(' ').collect();
    let runs = all.split(|w| w.contains('*')).map(|run| run.join(" "));
    let runs = runs.filter(|run| run.contains(char::is_alphanumeric));
    let mut all: Vec<Value> = runs
        .map(|run| json!({"match_phrase": one(field, json!(run))}))
        .collect();
    if all.is_empty() {
        all.push(json!({"exists": {"field": field}}));
    }
    json!({"bool": {"filter": all}})
}

impl Drawn {
    pub fn body(&self) -> Value {
        let mut fields = vec![json!(self.field)];
        if let Some(t) = &self.scope.time {
            fields.push(json!({"field": t.field, "format": "epoch_millis"}));
        }
        json!({
            "size": self.size.clamp(1, IDS),
            "_source": false,
            "fields": fields,
            "query": {"function_score": {"query": self.scope.query(), "random_score": {}, "boost_mode": "replace"}},
            "track_total_hits": true,
            "timeout": TIMEOUT,
        })
    }
}

impl Scope {
    fn bars(&self, interval_ms: i64, time_zone: &str) -> Result<Value, String> {
        let Some(Time {
            field,
            from: Some(from),
            to: Some(to),
            ..
        }) = &self.time
        else {
            return Err("A chart needs a time field and a range".into());
        };
        if interval_ms < 1 || to <= from || to.saturating_sub(*from) / interval_ms > BARS {
            return Err("This range has too many bars".into());
        }
        Ok(json!({
            "field": field,
            "fixed_interval": format!("{interval_ms}ms"),
            "time_zone": time_zone,
            "min_doc_count": 1,
        }))
    }
}

fn inside(field: &str, [top, left, bottom, right]: [f64; 4]) -> Value {
    let edges = json!({"top": top, "left": left, "bottom": bottom, "right": right});
    json!({"geo_bounding_box": one(field, edges)})
}

fn one(key: &str, value: Value) -> Value {
    Value::Object(Map::from_iter([(key.to_string(), value)]))
}

impl Search {
    /// Newest first, within the point in time `pit`: so a page follows the one before without gaps or doubles.
    pub fn body(&self, pit: &str) -> Value {
        let order = if self.oldest_first { "asc" } else { "desc" };
        let time = self.scope.time.as_ref();
        let sort = match &self.sort {
            Some(by) => {
                let mut value = json!({"order": order, "missing": "_last", "unmapped_type": by.kind});
                // (a date comes back as a number: where a document has none, its text would be nothing, and the next page
                // could not begin there)
                if by.nanos {
                    value["numeric_type"] = "date_nanos".into();
                }
                // (else the place where a page ends loses its fraction in the indices with whole numbers)
                if by.uneven {
                    value["numeric_type"] = "double".into();
                }
                let mut sort = vec![one(&by.field, value)];
                sort.extend(
                    time.and_then(|t| t.sort("desc")[0].as_object().cloned())
                        .map(Value::Object),
                );
                sort.into()
            }
            None => time.map_or_else(|| json!([{"_shard_doc": "asc"}]), |t| t.sort(order)),
        };
        let mut body = json!({
            "pit": {"id": pit, "keep_alive": KEEP},
            "size": self.size.clamp(1, ROWS),
            "query": self.scope.query(),
            "sort": sort,
            "track_total_hits": false,
            "timeout": TIMEOUT,
        });
        if let Some(c) = &self.cursor {
            body["search_after"] = Value::Array(c.after.clone());
        }
        if !self.scope.computed.is_empty() {
            body["fields"] = names(&self.scope.computed);
        }
        body
    }
}

impl Histogram {
    pub fn body(&self) -> Result<Value, String> {
        let bars = self.scope.bars(self.interval_ms, &self.time_zone)?;
        Ok(json!({
            "size": 0,
            "query": self.scope.query(),
            "track_total_hits": true,
            "timeout": TIMEOUT,
            "aggs": {"time": {"date_histogram": bars}},
        }))
    }
}

impl Spread {
    pub fn body(&self) -> Result<Value, String> {
        let (from, to, by) = (self.from, self.to, self.interval);
        if !(by > 0.0 && to >= from && (to - from) / by <= 100.0) {
            return Err("This range has too many bars".into());
        }
        // (the database compares where a bar begins)
        let first = (from / by).floor() * by;
        Ok(json!({
            "size": 0,
            "query": {"bool": {"filter": [self.scope.query(), {"range": one(&self.field, json!({"gte": from, "lte": to}))}]}},
            "timeout": TIMEOUT,
            // (a document with several values may have others outside)
            "aggs": {"spread": {"histogram": {"field": self.field, "interval": by, "min_doc_count": 1, "hard_bounds": {"min": first, "max": to}}}},
        }))
    }
}

impl Values {
    pub fn body(&self) -> Value {
        let mut body = json!({
            "size": 0,
            "query": self.scope.query(),
            "track_total_hits": true,
            "timeout": TIMEOUT,
            "aggs": {"values": {"terms": {"field": self.field, "size": self.size.clamp(1, 100)}}, "with": {"filter": {"exists": {"field": self.field}}}},
        });
        let of = json!({"field": self.field});
        if self.about != About::Nothing {
            body["aggs"]["unique"] = json!({"cardinality": of});
        }
        if matches!(self.about, About::Dates | About::Numbers) {
            body["aggs"]["stats"] = json!({"stats": of});
        }
        if self.about == About::Numbers {
            body["aggs"]["percentiles"] =
                json!({"percentiles": {"field": self.field, "percents": [50, 95], "keyed": false}});
        }
        body
    }
}

/// The most numbers one panel shows beside each other.
const MEASURES: usize = 6;

/// A question in the database's own language, ES|QL. It can only read.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Esql {
    query: String,
    /// Only documents of this time. In the question itself it is `?_tstart` and `?_tend`.
    time: Option<Time>,
}

impl Esql {
    pub fn body(&self) -> Result<Value, String> {
        if self.query.trim().is_empty() {
            return Err("Write a question first, for example: FROM logs-* | LIMIT 10".into());
        }
        if longer(&self.query, TEXT) {
            return Err(format!("This question is too long: it can have {TEXT} letters"));
        }
        let mut body = json!({"query": self.query});
        if let Some(t) = &self.time {
            body["filter"] = t.range();
            // (old versions refuse parameters a question does not use)
            let (from, to) = (t.from.unwrap_or(0), t.to.unwrap_or(i64::MAX));
            let params = [("_tstart", from), ("_tend", to)].into_iter();
            let used = params.filter(|(name, _)| self.query.contains(&format!("?{name}")));
            let used: Vec<Value> = used
                .map(|(name, ms)| Ok(one(name, iso(ms)?.into())))
                .collect::<Result<_, String>>()?;
            if !used.is_empty() {
                body["params"] = used.into();
            }
        }
        Ok(body)
    }
}

/// A moment as text: a number would not be taken for a date.
fn iso(ms: i64) -> Result<String, String> {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // (the calendar of the Gregorian years in eras of 400 years that begin in March)
    let z = days + 719_468;
    let (era, doe) = (z.div_euclid(146_097), z.rem_euclid(146_097));
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if !(0..=9999).contains(&year) {
        return Err("This time is too far away".into());
    }
    let (day, s) = (doy - (153 * mp + 2) / 5 + 1, rest / 1_000);
    let (h, m, s, ms) = (s / 3_600, s / 60 % 60, s % 60, rest % 1_000);
    Ok(format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{ms:03}Z"))
}

/// Where documents are, in tiles of a map: how many, a number about them, and the middle of them. Without a part of the map:
/// only how far it reaches.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Places {
    pub scope: Scope,
    field: String,
    metric: Metric,
    part: Option<Part>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Part {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
    zoom: u8,
}

/// The most circles of one map.
const SPOTS: usize = 2_000;

impl Places {
    pub fn body(&self) -> Result<Value, String> {
        let mut query = self.scope.query();
        let Some(p) = &self.part else {
            let bounds = json!({"geo_bounds": {"field": self.field, "wrap_longitude": false}});
            return Ok(json!({"size": 0, "timeout": TIMEOUT, "query": query, "aggs": {"bounds": bounds}}));
        };
        if p.zoom > 29 {
            return Err("There is no zoom beyond 29".into());
        }
        if let Some(must) = query["bool"]["filter"].as_array_mut() {
            must.push(inside(&self.field, [p.top, p.left, p.bottom, p.right]));
        }
        let mut aggs = json!({"at": {"geo_centroid": {"field": self.field}}});
        for (name, m) in self.metric.aggs("m", self.scope.around())? {
            aggs[name] = m;
        }
        let grid = json!({"field": self.field, "precision": p.zoom, "size": SPOTS});
        Ok(json!({"size": 0, "timeout": TIMEOUT, "query": query,
                  "aggs": {"grid": {"geotile_grid": grid, "aggs": aggs}}}))
    }
}

/// One panel of a dashboard: numbers, over time or for the most frequent values of a field, or both.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    pub scope: Scope,
    metric: Metric,
    /// Further numbers. What comes first is decided by `metric` alone.
    #[serde(default)]
    more: Vec<Metric>,
    over: Option<Over>,
    split: Option<Split>,
    /// The values of a second field, for each value of the first.
    and: Option<And>,
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Metric {
    Count {},
    Avg {
        field: String,
    },
    Sum {
        field: String,
    },
    Min {
        field: String,
    },
    Max {
        field: String,
    },
    Unique {
        field: String,
    },
    Percentile {
        field: String,
        percent: f64,
    },
    /// Made of several. What is written is in `field`, where the others have theirs.
    Formula {
        field: String,
    },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Over {
    interval_ms: i64,
    time_zone: String,
    /// So much later than usual the bars begin: those of another time are to match those of this one.
    #[serde(default)]
    offset_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Split {
    field: String,
    size: usize,
}

#[derive(Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum And {
    Most {
        field: String,
        size: usize,
    },
    /// The same values everywhere, in this order.
    These {
        field: String,
        values: Vec<Value>,
    },
}

impl Metric {
    /// The fields it is made from.
    pub fn fields(&self) -> Result<Vec<String>, String> {
        Ok(match self {
            Metric::Count {} => vec![],
            Metric::Formula { field } => Formula::read(field)?.fields()?,
            Metric::Avg { field }
            | Metric::Sum { field }
            | Metric::Min { field }
            | Metric::Max { field }
            | Metric::Unique { field }
            | Metric::Percentile { field, .. } => vec![field.clone()],
        })
    }

    pub fn words(&self) -> String {
        match self {
            Metric::Count {} => "documents".into(),
            Metric::Avg { field } => format!("as the average of {field}"),
            Metric::Sum { field } => format!("as the sum of {field}"),
            Metric::Min { field } => format!("as the smallest {field}"),
            Metric::Max { field } => format!("as the largest {field}"),
            Metric::Unique { field } => format!("different values of {field}"),
            Metric::Percentile { field, percent } => format!("as the {percent}th percentile of {field}"),
            Metric::Formula { field } => format!("as {field}"),
        }
    }

    /// What is asked, and what of it puts values in order. Nothing when documents are counted: they are in any case.
    pub fn agg(&self, name: &str) -> Result<Option<(Value, String)>, String> {
        let simple = |op: &str, field: &str| Ok(Some((one(op, json!({"field": field})), name.to_string())));
        match self {
            Metric::Count {} | Metric::Formula { .. } => Ok(None),
            Metric::Avg { field } => simple("avg", field),
            Metric::Sum { field } => simple("sum", field),
            Metric::Min { field } => simple("min", field),
            Metric::Max { field } => simple("max", field),
            Metric::Unique { field } => simple("cardinality", field),
            Metric::Percentile { field, percent } => {
                if !(0.0..=100.0).contains(percent) {
                    return Err("A percentile is between 0 and 100".into());
                }
                let agg = json!({"percentiles": {"field": field, "percents": [percent], "keyed": false}});
                Ok(Some((agg, format!("{name}[{percent:?}]"))))
            }
        }
    }
}

impl Metric {
    /// All that the database is asked for it.
    fn aggs(&self, name: &str, of: Around) -> Result<Vec<(String, Value)>, String> {
        if let Metric::Formula { field } = self {
            return Formula::read(field)?.aggs(name, of);
        }
        Ok(self
            .agg(name)?
            .map(|(agg, _)| (name.to_string(), agg))
            .into_iter()
            .collect())
    }

    /// The number in an answer to `aggs`, which is about `docs` documents.
    pub fn value(&self, at: &Value, docs: f64) -> Result<Option<f64>, String> {
        Ok(match self {
            Metric::Count {} => Some(docs),
            Metric::Formula { field } => Formula::read(field)?.value("m", at, docs),
            _ => measured(&at["m"]),
        })
    }
}

/// Puts the numbers of formulas where those of the database would be.
struct Finish(Vec<(String, Formula)>);

impl Finish {
    fn of<'a>(metrics: impl Iterator<Item = &'a Metric>) -> Result<Self, String> {
        let mut out = Vec::new();
        for (i, m) in metrics.enumerate() {
            if let Metric::Formula { field } = m {
                out.push((if i == 0 { "m".into() } else { format!("m{i}") }, Formula::read(field)?));
            }
        }
        Ok(Self(out))
    }

    fn part(&self, at: &mut Value, docs: f64) {
        for (name, formula) in &self.0 {
            at[name] = json!({"value": formula.value(name, at, docs)});
        }
        for within in ["split", "time", "and", "grid"] {
            // (what is not there is not made by looking for it)
            let inside = at.get_mut(within).and_then(|w| w.get_mut("buckets"));
            for b in inside.and_then(Value::as_array_mut).into_iter().flatten() {
                self.part(b, b["doc_count"].as_f64().unwrap_or(0.0));
            }
        }
    }

    fn answer(&self, mut v: Value) -> Value {
        let docs = v["hits"]["total"]["value"].as_f64().unwrap_or(0.0);
        if v["error"].is_null() {
            if v["aggregations"].is_null() {
                v["aggregations"] = json!({});
            }
            self.part(&mut v["aggregations"], docs);
        }
        v
    }
}

/// Finishes an answer where the database could not do all of it.
pub type Last = Box<dyn Fn(Value) -> Value + Send + Sync>;

impl Places {
    pub fn last(&self) -> Result<Option<Last>, String> {
        last([&self.metric].into_iter())
    }
}

fn last<'a>(metrics: impl Iterator<Item = &'a Metric>) -> Result<Option<Last>, String> {
    let f = Finish::of(metrics)?;
    Ok((!f.0.is_empty()).then(|| Box::new(move |v| f.answer(v)) as Last))
}

/// The most values of a field an alert looks at.
pub const GROUPS: usize = 100;
/// How long a value that is no longer there is still missed, at least.
const MISSED: i64 = 86_400_000;

/// One number for each value of a field, for an alert. Those above a limit are the largest. For those below it, a value of the
/// last day that has no documents now counts too: it is often the one that matters, a service that has gone silent.
pub fn groups(scope: &Scope, metric: &Metric, by: &str, above: bool) -> Result<Value, String> {
    let numbers = Map::from_iter(metric.aggs("m", scope.around())?);
    let (mut scope, mut aggs, mut order) = (scope.clone(), Value::Object(numbers), "_count".to_string());
    if above {
        order = metric.agg("m")?.map_or(order, |(_, by)| by);
    } else if let Some(t) = &mut scope.time {
        aggs = json!({"now": {"filter": t.range(), "aggs": aggs}});
        if let Some(to) = t.to {
            t.from = t.from.map(|f| f.min(to - MISSED));
        }
    }
    let order = json!([one(&order, "desc".into()), {"_key": "asc"}]);
    scope.dressed(json!({
        "size": 0, "query": scope.query(), "timeout": TIMEOUT,
        "aggs": {"split": {"terms": {"field": by, "size": GROUPS, "order": order}, "aggs": aggs}},
    }))
}

/// The same question about these values only.
pub fn these_groups(mut body: Value, names: &[String]) -> Value {
    let terms = &mut body["aggs"]["split"]["terms"];
    (terms["include"], terms["size"]) = (json!(names), json!(names.len()));
    body
}

/// What came out of `groups`: the values and their numbers.
pub fn grouped(metric: &Metric, v: &Value) -> Result<Vec<(String, Option<f64>)>, String> {
    let mut out = Vec::new();
    for b in v["aggregations"]["split"]["buckets"].as_array().into_iter().flatten() {
        let name = match (&b["key_as_string"], &b["key"]) {
            (Value::String(s), _) | (_, Value::String(s)) => s.clone(),
            (_, key) => key.to_string(),
        };
        let at = if b["now"].is_object() { &b["now"] } else { b };
        let docs = at["doc_count"].as_f64().unwrap_or(0.0);
        out.push((name, metric.value(at, docs)?));
    }
    Ok(out)
}

impl Chart {
    pub fn last(&self) -> Result<Option<Last>, String> {
        last([&self.metric].into_iter().chain(&self.more))
    }

    /// One number.
    pub fn number(scope: Scope, metric: Metric) -> Self {
        Self {
            scope,
            metric,
            more: Vec::new(),
            over: None,
            split: None,
            and: None,
        }
    }

    /// The numbers are `m`, `m1`, `m2` … (absent when documents are counted), within `split` and then `time` or `and`.
    pub fn body(&self) -> Result<Value, String> {
        if self.more.len() >= MEASURES {
            return Err(format!("A panel shows at most {MEASURES} numbers"));
        }
        let first = self.metric.aggs("m", self.scope.around())?;
        // (the values of a formula are not known there: the most frequent come first)
        let order = self.metric.agg("m")?.map_or("_count".into(), |(_, by)| by);
        let order = order.as_str();
        let order = json!([one(order, "desc".into()), {"_key": "asc"}]);
        let terms = |field: &str, size: usize| json!({"field": field, "size": size.clamp(1, 50), "order": order});
        let mut numbers = Map::new();
        numbers.extend(first.iter().cloned());
        for (i, m) in self.more.iter().enumerate() {
            let name = format!("m{}", i + 1);
            numbers.extend(m.aggs(&name, self.scope.around())?);
        }
        let mut all = numbers.len().max(1);
        all *= self.split.as_ref().map_or(1, |s| s.size.clamp(1, 50));
        all *= match &self.and {
            Some(And::Most { size, .. }) => (*size).clamp(1, 50),
            Some(And::These { values, .. }) => values.len(),
            None => 1,
        };
        if let (
            Some(over),
            Some(Time {
                from: Some(from),
                to: Some(to),
                ..
            }),
        ) = (&self.over, &self.scope.time)
        {
            all *= (to.saturating_sub(*from) / over.interval_ms.max(1)).clamp(1, BARS) as usize;
        }
        if all > NUMBERS {
            return Err(
                "This panel asks for too many numbers at once: take a shorter time, fewer values or fewer numbers"
                    .into(),
            );
        }
        let mut aggs = numbers.clone();
        if let Some(over) = &self.over {
            let mut bars = self.scope.bars(over.interval_ms, &over.time_zone)?;
            if over.offset_ms != 0 {
                bars["offset"] = format!("{}ms", over.offset_ms % over.interval_ms).into();
            }
            aggs = Map::from_iter([("time".into(), json!({"date_histogram": bars, "aggs": aggs}))]);
            // (the values are put in order by the number of the whole time)
            if self.split.is_some() {
                aggs.extend(first.iter().cloned());
            }
        }
        if let Some(and) = &self.and {
            if self.split.is_none() || self.over.is_some() {
                return Err("A second field needs a first one, and no time".into());
            }
            let within = match and {
                And::Most { field, size } => json!({"terms": terms(field, *size), "aggs": numbers}),
                And::These { field, values } if values.len() <= 50 => {
                    let each: Vec<Value> = values.iter().map(|v| json!({"term": one(field, v.clone())})).collect();
                    json!({"filters": {"filters": each}, "aggs": numbers})
                }
                And::These { .. } => return Err("A panel has at most 50 columns".into()),
            };
            aggs.insert("and".into(), within);
        }
        if let Some(split) = &self.split {
            let split = json!({"terms": terms(&split.field, split.size), "aggs": aggs});
            aggs = Map::from_iter([("split".into(), split)]);
            // (what all the values together are parts of)
            if let Metric::Sum { .. } = &self.metric {
                aggs.extend(first.iter().cloned());
            }
        }
        let mut body = json!({
            "size": 0, "query": self.scope.query(), "track_total_hits": true, "timeout": TIMEOUT,
        });
        if !aggs.is_empty() {
            body["aggs"] = aggs.into();
        }
        Ok(body)
    }
}

/// The names of the newest documents of a range, without the documents: the live view fetches those it does not have.
pub fn ids(scope: &Scope) -> Result<Value, String> {
    let Some(t) = &scope.time else {
        return Err("The live view needs a time field".into());
    };
    Ok(json!({
        "size": IDS,
        "query": scope.query(),
        "sort": t.sort("desc"),
        "_source": false,
        "track_total_hits": false,
        "timeout": TIMEOUT,
    }))
}

/// The newest documents, with what this field would be in them.
pub fn trying(scope: &Scope, new: &Computed) -> Result<Value, String> {
    let mut all = scope.computed.clone();
    all.retain(|c| c.name != new.name);
    all.push(new.clone());
    let mut body = json!({
        "size": 20,
        "query": scope.query(),
        "_source": false,
        "fields": [new.name],
        "track_total_hits": false,
        "timeout": TIMEOUT,
    });
    if let Some(t) = &scope.time {
        body["sort"] = t.sort("desc");
    }
    dressed(&all, body)
}

impl Docs {
    pub fn body(&self) -> Result<Value, String> {
        if self.docs.is_empty() || self.docs.len() > ROWS {
            return Err(format!("Ask for 1 to {ROWS} documents"));
        }
        let mut by_index: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
        for d in &self.docs {
            by_index.entry(&d.index).or_default().push(&d.id);
        }
        let should: Vec<Value> = by_index
            .iter()
            .map(|(index, ids)| json!({"bool": {"filter": [{"term": {"_index": index}}, {"ids": {"values": ids}}]}}))
            .collect();
        let mut body = json!({
            "size": self.docs.len(),
            "query": {"bool": {"filter": [{"bool": {"should": should, "minimum_should_match": 1}}]}},
            "track_total_hits": false,
            "timeout": TIMEOUT,
        });
        if !self.computed.is_empty() {
            body["fields"] = names(&self.computed);
        }
        dressed(&self.computed, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn questions_are_as_long_as_it_says() {
        let of = |query: String| serde_json::from_value::<Scope>(json!({"index": "a", "query": query}));
        assert!(of("ж".repeat(TEXT)).is_ok() && of("ж".repeat(TEXT + 1)).is_err());
        let esql = |query: String| serde_json::from_value::<Esql>(json!({"query": query})).unwrap().body();
        assert!(esql("ж".repeat(TEXT)).is_ok() && esql("ж".repeat(TEXT + 1)).is_err());
    }

    #[test]
    fn times_without_an_end() {
        let of = |time: Value| {
            let s = json!({"index": "a", "time": time, "zone": "Asia/Tokyo", "filters": [{"op": "is", "field": "t", "value": "2027-01-01"}]});
            serde_json::from_value::<Scope>(s).unwrap().query()["bool"]["filter"].clone()
        };
        let q = of(json!({"field": "t", "to": 5}));
        assert_eq!(q[0], json!({"range": {"t": {"lt": 5, "format": "epoch_millis"}}}));
        // (a day is one of the one who wrote it)
        assert_eq!(q[1]["range"]["t"]["time_zone"], "Asia/Tokyo");
        assert!(of(json!({"field": "u", "from": 0}))[1]["match_phrase"].is_object());
    }

    #[test]
    fn sorted_by_uneven_numbers() {
        let by = json!({"scope": {"index": "a"}, "sort": {"field": "n", "type": "double", "uneven": true}});
        let sort = &serde_json::from_value::<Search>(by).unwrap().body("x")["sort"];
        assert_eq!(sort[0]["n"]["numeric_type"], "double");
    }

    /// Nothing that is null may be among the values a page ends with: the next one begins there.
    #[test]
    fn sorted_by_a_date() {
        let by =
            json!({"scope": {"index": "a", "time": {"field": "t", "from": 0}}, "sort": {"field": "d", "type": "date"}});
        let sort = &serde_json::from_value::<Search>(by).unwrap().body("x")["sort"];
        assert!(
            sort[0]["d"]["missing"] == "_last" && sort[0]["d"]["format"].is_null(),
            "{sort}"
        );
        assert_eq!(sort[1]["t"]["format"], DATE);
    }

    #[test]
    fn panels() {
        let body = |v: Value| serde_json::from_value::<Chart>(v).map_err(|e| e.to_string())?.body();
        let scope = json!({"index": "a", "time": {"field": "t", "from": 0, "to": 10_000}});
        let b = body(json!({"scope": scope, "metric": {"op": "count"}})).unwrap();
        assert!(b["aggs"].is_null() && b["size"] == 0);
        let b = body(json!({"scope": scope, "metric": {"op": "percentile", "field": "ms", "percent": 95},
                            "over": {"interval_ms": 1000, "time_zone": "UTC"}, "split": {"field": "host", "size": 1000}}))
        .unwrap();
        let split = &b["aggs"]["split"];
        assert_eq!(split["terms"]["size"], 50);
        assert_eq!(split["terms"]["order"][0], json!({"m[95.0]": "desc"}));
        assert!(split["aggs"]["m"].is_object() && split["aggs"]["time"]["aggs"]["m"].is_object());
        for bad in [
            json!({"op": "script"}),
            json!({"op": "avg"}),
            json!({"op": "count", "field": "a"}),
            json!({"op": "percentile", "field": "a", "percent": 101}),
        ] {
            assert!(body(json!({"scope": scope, "metric": bad})).is_err(), "{bad}");
        }
        // a table of two fields and three numbers; the same columns in every row
        let ms = json!({"op": "avg", "field": "ms"});
        let b = body(
            json!({"scope": scope, "metric": {"op": "sum", "field": "ms"}, "more": [{"op": "count"}, ms],
                            "split": {"field": "host", "size": 5}, "and": {"field": "level", "size": 3}}),
        )
        .unwrap();
        let within = &b["aggs"]["split"]["aggs"]["and"];
        assert_eq!(within["terms"]["order"][0], json!({"m": "desc"}));
        assert!(within["aggs"]["m"].is_object() && within["aggs"]["m2"].is_object() && within["aggs"]["m1"].is_null());
        assert!(b["aggs"]["m"]["sum"].is_object());
        let b = body(
            json!({"scope": scope, "metric": {"op": "count"}, "split": {"field": "host", "size": 5},
                            "and": {"field": "level", "values": ["a", 1]}}),
        )
        .unwrap();
        assert_eq!(
            b["aggs"]["split"]["aggs"]["and"]["filters"]["filters"],
            json!([{"term": {"level": "a"}}, {"term": {"level": 1}}])
        );
        let and = json!({"field": "level", "size": 3});
        assert!(body(json!({"scope": scope, "metric": {"op": "count"}, "and": and})).is_err());
        assert!(body(json!({"scope": scope, "metric": ms, "more": [ms, ms, ms, ms, ms, ms]})).is_err());
        let many = json!({"scope": scope, "metric": {"op": "count"}, "over": {"interval_ms": 1, "time_zone": "UTC"}});
        assert!(body(many).is_err());
    }

    fn scope(v: Value) -> Scope {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn paths_stay_within_the_index() {
        assert_eq!(index_path(" logs-*,a.b ").unwrap(), "logs-*,a.b");
        assert_eq!(index_path("eu:logs").unwrap(), "eu%3Alogs");
        assert_eq!(index_path("a/../_all?x#y").unwrap(), "a%2F..%2F_all%3Fx%23y");
        for bad in ["", "  ", "_all", "a,_cluster", "a,,b", "..", "a,.."] {
            assert!(index_path(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn questions_in_esql() {
        let ask = |v: Value| serde_json::from_value::<Esql>(v).unwrap().body();
        let time = json!({"field": "t", "from": 1_798_783_200_001_i64, "to": 1_709_210_096_789_i64});
        let b = ask(json!({"query": "FROM a | WHERE t < ?_tend", "time": time})).unwrap();
        assert_eq!(b["params"], json!([{"_tend": "2024-02-29T12:34:56.789Z"}]));
        assert_eq!(b["filter"]["range"]["t"]["gte"], 1_798_783_200_001_i64);
        assert!(ask(json!({"query": "FROM a", "time": time})).unwrap()["params"].is_null());
        assert!(ask(json!({"query": " "})).is_err());
        assert_eq!(iso(0).unwrap(), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(-1).unwrap(), "1969-12-31T23:59:59.999Z");
        assert_eq!(iso(1_798_783_200_001).unwrap(), "2027-01-01T06:00:00.001Z");
        assert!(iso(i64::MAX).is_err());
    }

    #[test]
    fn query_of_everything() {
        let s = scope(json!({"index": "a", "query": " * "}));
        assert_eq!(s.query(), json!({"bool": {"filter": [], "must_not": []}}));
    }

    #[test]
    fn query_with_all_parts() {
        let s = scope(json!({
            "index": "a", "query": "status:500", "time": {"field": "@timestamp", "from": 1, "to": 2},
            "filters": [{"op": "is", "field": "host", "value": "a b"}, {"op": "is_not", "field": "n", "value": 3},
                        {"op": "exists", "field": "x"}, {"op": "missing", "field": "y"},
                        {"op": "one_of", "field": "h", "values": ["a", "b"]}, {"op": "between", "field": "n", "from": 2}]
        }));
        let q = s.query();
        assert_eq!(
            q["bool"]["filter"][0]["range"]["@timestamp"],
            json!({"gte": 1, "lt": 2, "format": "epoch_millis"})
        );
        assert_eq!(q["bool"]["filter"][1]["query_string"]["query"], "status:500");
        assert_eq!(q["bool"]["filter"][2], json!({"match_phrase": {"host": "a b"}}));
        assert_eq!(q["bool"]["filter"][3], json!({"exists": {"field": "x"}}));
        assert_eq!(
            q["bool"]["filter"][4]["bool"]["should"][1],
            json!({"match_phrase": {"h": "b"}})
        );
        assert_eq!(q["bool"]["filter"][5], json!({"range": {"n": {"gte": 2}}}));
        assert_eq!(
            q["bool"]["must_not"],
            json!([{"match_phrase": {"n": 3}}, {"exists": {"field": "y"}}])
        );
    }

    #[test]
    fn requests_of_ones_own_are_refused() {
        for v in [
            json!({"index": "a", "script": {}}),
            json!({"index": "a", "filters": [{"op": "script", "source": "x"}]}),
            json!({"index": "a", "filters": [{"op": "is", "field": "a", "value": 1, "boost": 2}]}),
        ] {
            assert!(serde_json::from_value::<Scope>(v.clone()).is_err(), "{v}");
        }
    }

    #[test]
    fn rows_and_bars_are_bounded() {
        let time = json!({"field": "t", "from": 0, "to": 10_000});
        let s: Search =
            serde_json::from_value(json!({"scope": {"index": "a", "time": time}, "size": 1_000_000})).unwrap();
        assert_eq!(s.body("p")["size"], ROWS);
        let s: Search = serde_json::from_value(
            json!({"scope": {"index": "a", "time": time}, "sort": {"field": "ms", "type": "long"}, "oldest_first": true}),
        )
        .unwrap();
        let sort = &s.body("p")["sort"];
        assert_eq!(
            sort[0]["ms"],
            json!({"order": "asc", "missing": "_last", "unmapped_type": "long"})
        );
        assert_eq!(sort[1]["t"]["order"], "desc");
        let spread = |to: f64, interval: f64| {
            let v = json!({"scope": {"index": "a"}, "field": "ms", "from": 0, "to": to, "interval": interval});
            serde_json::from_value::<Spread>(v).unwrap().body()
        };
        // (values from 5 on, in bars of 10: the first one begins at 0)
        let first = |from: f64| {
            let v = json!({"scope": {"index": "a"}, "field": "n", "from": from, "to": 95.0, "interval": 10.0});
            let body = serde_json::from_value::<Spread>(v).unwrap().body().unwrap();
            body["aggs"]["spread"]["histogram"]["hard_bounds"]["min"]
                .as_f64()
                .unwrap()
        };
        assert_eq!([first(5.0), first(10.0), first(-5.0)], [0.0, 10.0, -10.0]);
        assert!(spread(10.0, 0.5).is_ok() && spread(0.0, 1.0).is_ok());
        assert!(spread(10.0, 0.0).is_err() && spread(10.0, -1.0).is_err() && spread(10.0, 0.01).is_err());
        let h = |ms: i64| {
            let v = json!({"scope": {"index": "a", "time": time}, "interval_ms": ms, "time_zone": "UTC"});
            serde_json::from_value::<Histogram>(v).unwrap().body()
        };
        assert!(h(0).is_err() && h(-5).is_err() && h(1).is_err() && h(10).is_ok());
    }

    #[test]
    fn messages_of_a_kind() {
        let s = |f: Value| {
            let scope = json!({"index": "a", "filters": [f], "time": {"field": "t", "from": 1, "to": 2}});
            serde_json::from_value::<Scope>(scope).unwrap()
        };
        let q =
            s(json!({"op": "like", "field": "m", "pattern": "* GET /cart?id=* took * ms - *", "words": true})).query();
        let phrase = |p: &str| json!({"match_phrase": {"m": p}});
        assert_eq!(
            q["bool"]["filter"][1],
            json!({"bool": {"filter": [phrase("GET"), phrase("took"), phrase("ms -")]}})
        );
        let of = |pattern: &str| {
            let q = s(json!({"op": "unlike", "field": "m", "pattern": pattern, "words": false})).query();
            let text = &q["bool"]["must_not"][0]["regexp"]["m"]["value"];
            text.as_str().unwrap().to_string()
        };
        assert_eq!(
            of("a? b\\* c"),
            "[ \t]*a\\?[ \t]+b\\\\.*[ \t]+c[ \t]*(\\r?\\n.*)?"
                .replace("\\r", "\r")
                .replace("\\n", "\n")
        );
        let long = of(&"word-* ".repeat(500));
        assert!(
            long.ends_with(".*") && (800..REGEXP + 20).contains(&long.len()),
            "{long}"
        );
        let q = s(json!({"op": "like", "field": "m", "pattern": "* - *", "words": true})).query();
        assert_eq!(
            q["bool"]["filter"][1]["bool"]["filter"],
            json!([{"exists": {"field": "m"}}])
        );
    }

    /// However they come into a request.
    #[test]
    fn there_is_one_limit_for_all_stars() {
        let many = "a*".repeat(99);
        let formula = format!("count(kql='{many}')");
        let chart = |more: usize, filters: usize| {
            let like = json!({"op": "like", "field": "m", "pattern": many, "words": false});
            let v = json!({"scope": {"index": "a", "query": many, "filters": vec![like; filters]},
                "metric": {"op": "formula", "field": formula}, "more": vec![json!({"op": "formula", "field": formula}); more]});
            let c = serde_json::from_value::<Chart>(v).map_err(|e| e.to_string())?;
            c.scope.dressed(c.body()?)
        };
        assert!(chart(4, 2).is_ok());
        assert!(chart(4, 20).unwrap_err().contains("1000 stars"));
        let hidden = "a*".repeat(200);
        for query in [format!("/\"/ {hidden}"), hidden.clone()] {
            assert!(serde_json::from_value::<Scope>(json!({"index": "a", "query": query})).is_err());
        }
    }

    #[test]
    fn questions_keep_their_language_and_their_zone() {
        let scope = json!({"index": "a", "query": "level: error or t >= \"2026-01-01T00:00:03\"", "also": ["status:[500 TO 599]"],
            "filters": [{"op": "between", "field": "range", "from": 5, "to": 5}], "zone": "Asia/Bishkek",
            "time": {"field": "t", "from": 1, "to": 2}});
        let scope: Scope = serde_json::from_value(scope).unwrap();
        let body = scope.dressed(json!({"query": scope.query()})).unwrap();
        let filter = &body["query"]["bool"]["filter"];
        let text = filter.to_string();
        assert!(
            text.contains(r#"{"range":{"t":{"gte":"2026-01-01T00:00:03","time_zone":"Asia/Bishkek"}}}"#),
            "{text}"
        );
        assert_eq!(filter[2]["query_string"]["query"], "status:[500 TO 599]");
        assert_eq!(filter[2]["query_string"]["time_zone"], "Asia/Bishkek");
        // (numbers have none, and the time that is looked at is written in numbers)
        assert_eq!(text.matches("time_zone").count(), 2, "{text}");
    }

    #[test]
    fn formulas_are_finished_here() {
        let chart = json!({
            "scope": {"index": "a", "time": {"field": "t", "from": 0, "to": 100}},
            "metric": {"op": "formula", "field": "count(level: error) / count() * 100"},
            "more": [{"op": "count"}, {"op": "formula", "field": "sum(ms) / count()"}],
            "over": {"interval_ms": 10, "time_zone": "UTC"}, "split": {"field": "host", "size": 5},
        });
        let chart: Chart = serde_json::from_value(chart).unwrap();
        let split = &chart.body().unwrap()["aggs"]["split"];
        assert_eq!(split["terms"]["order"][0], json!({"_count": "desc"}));
        let within = &split["aggs"]["time"]["aggs"];
        assert!(
            within["m~0"]["filter"].is_object() && within["m2~0"]["sum"].is_object(),
            "{within}"
        );
        assert!(split["aggs"]["m~0"].is_object());
        let bar = |errors: u32, docs: u32, ms: f64| json!({"key": 0, "doc_count": docs, "m~0": {"doc_count": errors}, "m2~0": {"value": ms}});
        let answer = json!({"hits": {"total": {"value": 9}}, "aggregations": {"split": {"buckets": [
            {"key": "x", "doc_count": 8, "m~0": {"doc_count": 2}, "time": {"buckets": [bar(1, 4, 8.0), bar(0, 0, 0.0)]}},
        ]}}});
        let done = chart.last().unwrap().unwrap()(answer);
        let x = &done["aggregations"]["split"]["buckets"][0];
        assert_eq!(x["m"]["value"], 25.0);
        assert!(x.get("grid").is_none() && x.get("and").is_none(), "{x}");
        assert_eq!(
            (
                &x["time"]["buckets"][0]["m"]["value"],
                &x["time"]["buckets"][0]["m2"]["value"]
            ),
            (&json!(25.0), &json!(2.0))
        );
        assert!(x["time"]["buckets"][1]["m"]["value"].is_null());
        // where nothing but documents is counted, the database gives no aggregations
        let one = Chart::number(
            chart.scope.clone(),
            Metric::Formula {
                field: "count() / 2".into(),
            },
        );
        assert_eq!(
            one.last().unwrap().unwrap()(json!({"hits": {"total": {"value": 9}}}))["aggregations"]["m"]["value"],
            4.5
        );
        assert!(one.body().unwrap()["aggs"].is_null());
    }
}
