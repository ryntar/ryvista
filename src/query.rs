//! Turns what the page asks for into requests to the database. Only these bodies and paths are ever sent: there is no way
//! to pass a request of one's own through.
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// The most rows of one answer.
pub const ROWS: usize = 500;
/// The most names of documents the live view asks for at once (the default `index.max_result_window`).
pub const IDS: usize = 10_000;
const BARS: i64 = 1_000;
/// How long the database may work on one search.
pub const TIMEOUT: &str = "20s";
pub const KEEP: &str = "2m";

/// What is being looked at: the same for the table, the chart and the values of a field.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub index: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    filters: Vec<Filter>,
    time: Option<Time>,
}

/// From `from` up to, but without, `to`, in milliseconds since 1970.
#[derive(Debug, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Time {
    field: String,
    from: i64,
    to: Option<i64>,
    /// Some of the indices keep nanoseconds (`date_nanos`).
    #[serde(default)]
    nanos: bool,
}

impl Time {
    fn sort(&self, order: &str) -> Value {
        let mut sort = json!({"order": order, "format": "strict_date_optional_time_nanos"});
        if self.nanos {
            // (without it Elasticsearch compares milliseconds of one index with nanoseconds of another; with it dates
            // before 1970 are an error, so only where it is needed)
            sort["numeric_type"] = "date_nanos".into();
        }
        json!([one(&self.field, sort)])
    }
}

#[derive(Debug, Deserialize, Clone)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Filter {
    Is { field: String, value: Value },
    IsNot { field: String, value: Value },
    Exists { field: String },
    Missing { field: String },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    pub scope: Scope,
    #[serde(default = "hundred")]
    size: usize,
    #[serde(default)]
    oldest_first: bool,
    pub cursor: Option<Cursor>,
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
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Docs {
    pub index: String,
    docs: Vec<Name>,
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

impl Scope {
    fn query(&self) -> Value {
        let (mut must, mut not) = (Vec::new(), Vec::new());
        if let Some(t) = &self.time {
            let mut range = json!({"gte": t.from, "format": "epoch_millis"});
            if let Some(to) = t.to {
                range["lt"] = to.into();
            }
            must.push(json!({"range": one(&t.field, range)}));
        }
        let text = self.query.trim();
        if !text.is_empty() && text != "*" {
            must.push(json!({"query_string": {
                "query": text, "default_operator": "AND", "lenient": true, "analyze_wildcard": true
            }}));
        }
        for f in &self.filters {
            match f {
                // (a match_phrase suits every type: a keyword or a number is compared as a whole)
                Filter::Is { field, value } => must.push(json!({"match_phrase": one(field, value.clone())})),
                Filter::IsNot { field, value } => not.push(json!({"match_phrase": one(field, value.clone())})),
                Filter::Exists { field } => must.push(json!({"exists": {"field": field}})),
                Filter::Missing { field } => not.push(json!({"exists": {"field": field}})),
            }
        }
        json!({"bool": {"filter": must, "must_not": not}})
    }
}

impl Scope {
    fn bars(&self, interval_ms: i64, time_zone: &str) -> Result<Value, String> {
        let Some(Time {
            field,
            from,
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

fn one(key: &str, value: Value) -> Value {
    Value::Object(Map::from_iter([(key.to_string(), value)]))
}

impl Search {
    /// Newest first, within the point in time `pit`: so a page follows the one before without gaps or doubles.
    pub fn body(&self, pit: &str) -> Value {
        let order = if self.oldest_first { "asc" } else { "desc" };
        let sort = match &self.scope.time {
            Some(t) => t.sort(order),
            None => json!([{"_shard_doc": "asc"}]),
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

impl Values {
    pub fn body(&self) -> Value {
        json!({
            "size": 0,
            "query": self.scope.query(),
            "track_total_hits": true,
            "timeout": TIMEOUT,
            "aggs": {"values": {"terms": {"field": self.field, "size": 10}}, "with": {"filter": {"exists": {"field": self.field}}}},
        })
    }
}

/// One panel of a dashboard: a number, over time or for the most frequent values of a field, or both.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    pub scope: Scope,
    metric: Metric,
    over: Option<Over>,
    split: Option<Split>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Metric {
    Count {},
    Avg { field: String },
    Sum { field: String },
    Min { field: String },
    Max { field: String },
    Unique { field: String },
    Percentile { field: String, percent: f64 },
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Over {
    interval_ms: i64,
    time_zone: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Split {
    field: String,
    size: usize,
}

impl Chart {
    /// The numbers are `m` (absent when documents are counted), within `split` and `time`.
    pub fn body(&self) -> Result<Value, String> {
        let simple = |op: &str, field: &str| Some((one(op, json!({"field": field})), "m".to_string()));
        let metric = match &self.metric {
            Metric::Count {} => None,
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
                Some((agg, format!("m[{percent:?}]")))
            }
        };
        let mut aggs = Map::new();
        if let Some((agg, _)) = &metric {
            aggs.insert("m".into(), agg.clone());
        }
        if let Some(over) = &self.over {
            let bars = self.scope.bars(over.interval_ms, &over.time_zone)?;
            aggs = Map::from_iter([("time".into(), json!({"date_histogram": bars, "aggs": aggs}))]);
            // (the values are put in order by the number of the whole time)
            if let (Some((agg, _)), Some(_)) = (&metric, &self.split) {
                aggs.insert("m".into(), agg.clone());
            }
        }
        if let Some(split) = &self.split {
            let order = metric.as_ref().map_or("_count", |(_, by)| by);
            let order = json!([one(order, "desc".into()), {"_key": "asc"}]);
            let terms = json!({"field": split.field, "size": split.size.clamp(1, 50), "order": order});
            aggs = Map::from_iter([("split".into(), json!({"terms": terms, "aggs": aggs}))]);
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
        Ok(json!({
            "size": self.docs.len(),
            "query": {"bool": {"filter": [{"bool": {"should": should, "minimum_should_match": 1}}]}},
            "track_total_hits": false,
            "timeout": TIMEOUT,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn query_of_everything() {
        let s = scope(json!({"index": "a", "query": " * "}));
        assert_eq!(s.query(), json!({"bool": {"filter": [], "must_not": []}}));
    }

    #[test]
    fn query_with_all_parts() {
        let s = scope(json!({
            "index": "a", "query": "status:500", "time": {"field": "@timestamp", "from": 1, "to": 2},
            "filters": [{"op": "is", "field": "host", "value": "a b"}, {"op": "is_not", "field": "n", "value": 3},
                        {"op": "exists", "field": "x"}, {"op": "missing", "field": "y"}]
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
        let h = |ms: i64| {
            let v = json!({"scope": {"index": "a", "time": time}, "interval_ms": ms, "time_zone": "UTC"});
            serde_json::from_value::<Histogram>(v).unwrap().body()
        };
        assert!(h(0).is_err() && h(-5).is_err() && h(1).is_err() && h(10).is_ok());
    }
}
