//! Requests people write themselves. A list says what may be asked, and all of it only reads: what is not on it is refused,
//! also what Elasticsearch may add later. (The method says little: `GET /logs/_flush` and `GET /logs/_refresh` do something.)
use axum::http::Method;
use serde_json::Value;

use crate::query::{SECONDS, TIMEOUT};

/// Read with GET, and everything below it.
const GET: [&str; 21] = [
    "_alias",
    "_cat",
    "_component_template",
    "_data_stream",
    "_doc",
    "_field_caps",
    "_ilm",
    "_index_template",
    "_ingest",
    "_mapping",
    "_nodes",
    "_recovery",
    "_resolve",
    "_segments",
    "_settings",
    "_shard_stores",
    "_snapshot",
    "_source",
    "_stats",
    "_tasks",
    "_template",
];
/// The parts of `_cluster` that are read with GET.
const CLUSTER: [&str; 5] = ["health", "stats", "state", "settings", "pending_tasks"];
/// Read with GET or POST and a body. `*` is the name of a document or nothing.
const ASK: [&str; 12] = [
    "_analyze",
    "_count",
    "_explain/*",
    "_field_caps",
    "_mget",
    "_query",
    "_search",
    "_search_shards",
    "_termvectors",
    "_termvectors/*",
    "_terms_enum",
    "_validate/query",
];

/// The path as it goes to the database.
pub fn check(method: &str, path: &str, body: Option<&Value>) -> Result<(Method, String), String> {
    let method = match method {
        "GET" => Method::GET,
        "POST" => Method::POST,
        m => {
            return Err(format!(
                "The console only reads: {m} is not possible here, use GET or POST"
            ));
        }
    };
    let path = path.trim().trim_start_matches('/');
    let (path, mut params) = match path.split_once('?') {
        Some((p, q)) => (p.trim_end_matches('/'), q.to_string()),
        None => (path.trim_end_matches('/'), String::new()),
    };
    let strange = |c: char| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '#' | '?');
    if path.contains(strange) || params.contains(strange) {
        return Err("This address has a character that does not belong there".into());
    }
    let parts: Vec<&str> = if path.is_empty() {
        Vec::new()
    } else {
        path.split('/').collect()
    };
    for p in &parts {
        let low = p.to_ascii_lowercase();
        // (what another program could read as a path that leads elsewhere)
        if p.is_empty() || *p == "." || ["..", "%2e", "%2f", "%5c", "%25"].iter().any(|s| low.contains(s)) {
            return Err(format!("{p:?} cannot be a part of the address"));
        }
    }
    let start = parts.iter().position(|p| p.starts_with('_') || p.starts_with("%5"));
    let allowed = match start {
        // the version, or what an index is
        None => method == Method::GET && parts.len() <= 1,
        Some(n) if n > 1 => false,
        Some(n) => {
            let api = &parts[n..];
            let asks = ASK.iter().any(|a| match a.split_once('/') {
                Some((first, "*")) => api.len() == 2 && api[0] == first,
                Some(_) => api.join("/") == *a,
                None => api == [*a],
            });
            let cluster = n == 0 && api[0] == "_cluster" && api.get(1).is_some_and(|p| CLUSTER.contains(p));
            asks || method == Method::GET && (cluster || GET.contains(&api[0]))
        }
    };
    if !allowed {
        return Err(format!(
            "The console only reads, and does not know {method} /{path} as a request that does"
        ));
    }
    let has = |name: &str| params.split('&').any(|p| p.split('=').next() == Some(name));
    if params
        .split('&')
        .any(|p| p.split('=').next().unwrap_or_default().contains('%'))
    {
        return Err("Write the names of parameters without %".into());
    }
    if params.contains(';') {
        // (Elasticsearch takes it for an &)
        return Err("Write ; in a parameter as %3B".into());
    }
    if has("scroll") {
        return Err("A scroll stays open in the database. Use search_after in the body instead".into());
    }
    // (a search of people may take as long as one of the page, and not longer)
    // (of two the database takes the last one)
    let asked = params.split('&').filter_map(|p| p.strip_prefix("timeout="));
    let inside = body.map(|b| &b["timeout"]).filter(|t| !t.is_null());
    let inside = inside.map(|t| t.as_str().map_or(t.to_string(), String::from));
    if let Some(t) = asked.chain(inside.as_deref()).find(|t| !short(t)) {
        return Err(format!(
            "timeout {t}: a request can take {SECONDS} seconds at most, write {TIMEOUT} or less"
        ));
    }
    let mut add = None;
    match start.map(|n| parts[n]) {
        // (without a limit one search could keep the database busy for hours)
        Some("_search") if !has("timeout") && body.is_none_or(|b| b["timeout"].is_null()) => {
            add = Some(format!("timeout={TIMEOUT}"));
        }
        Some("_cat") if !has("v") && !has("format") && !has("help") => add = Some("v=true".into()),
        _ => {}
    }
    if let Some(add) = add {
        params = if params.is_empty() {
            add
        } else {
            format!("{params}&{add}")
        };
    }
    let mark = if params.is_empty() { "" } else { "?" };
    Ok((method, format!("/{path}{mark}{params}")))
}

/// Whether a time as the database writes it is no longer than a search may take.
fn short(time: &str) -> bool {
    let units = [
        ("nanos", 1e-9),
        ("micros", 1e-6),
        ("ms", 1e-3),
        ("s", 1.0),
        ("m", 60.0),
        ("h", 3600.0),
        ("d", 86400.0),
    ];
    let found = units.iter().find_map(|(u, s)| {
        let n: u64 = time.strip_suffix(u)?.parse().ok()?;
        Some(n as f64 * s)
    });
    found.is_some_and(|s| s <= SECONDS as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_reads_goes_through() {
        for (method, path, to) in [
            ("GET", "", "/"),
            ("GET", "/logs-*", "/logs-*"),
            ("GET", "logs-*/_search", "/logs-*/_search?timeout=20s"),
            ("POST", "/_search?size=1", "/_search?size=1&timeout=20s"),
            ("POST", "a/_search?timeout=1s", "/a/_search?timeout=1s"),
            ("GET", "_cat/indices/", "/_cat/indices?v=true"),
            ("GET", "_cat/indices?format=json", "/_cat/indices?format=json"),
            ("GET", "a/_doc/1", "/a/_doc/1"),
            ("GET", "a/_mapping/field/x", "/a/_mapping/field/x"),
            ("GET", "_cluster/health", "/_cluster/health"),
            ("POST", "a/_explain/1", "/a/_explain/1"),
            ("POST", "a/_validate/query", "/a/_validate/query"),
            ("POST", "_query", "/_query"),
        ] {
            assert_eq!(check(method, path, None).unwrap().1, to);
        }
        let body = json!({"timeout": "5s"});
        assert_eq!(check("POST", "a/_search", Some(&body)).unwrap().1, "/a/_search");
    }

    #[test]
    fn nobody_takes_longer_than_the_page_may() {
        for (path, time) in [
            ("a/_search?timeout=1h", "5s"),
            ("a/_search?size=1&timeout=-1", "5s"),
            ("a/_search?timeout=21s", "5s"),
            ("a/_search?timeout=", "5s"),
            ("a/_search?timeout=1s&timeout=1h", "5s"),
            ("a/_search", "-1"),
            ("a/_search", "1m"),
            ("a/_search?timeout=1s", "0.5d"),
        ] {
            let body = json!({"timeout": time});
            let e = check("POST", path, Some(&body)).unwrap_err();
            assert!(e.contains("20 seconds"), "{e}");
        }
        assert!(check("POST", "a/_search?timeout=20000ms", Some(&json!({"timeout": "20s"}))).is_ok());
    }

    #[test]
    fn what_does_something_is_refused() {
        for (method, path) in [
            ("DELETE", "a"),
            ("PUT", "a"),
            ("HEAD", "a"),
            ("get", "a"),
            ("POST", "a"),
            ("GET", "a/b"),
            ("GET", "a/b/_search"),
            ("GET", "a/_flush"),
            ("GET", "a/_refresh"),
            ("GET", "_refresh"),
            ("POST", "a/_doc"),
            ("POST", "a/_doc/1"),
            ("POST", "a/_update/1"),
            ("POST", "a/_delete_by_query"),
            ("POST", "a/_update_by_query"),
            ("POST", "_bulk"),
            ("POST", "_reindex"),
            ("POST", "_aliases"),
            ("POST", "a/_mapping"),
            ("POST", "a/_settings"),
            ("POST", "a/_close"),
            ("GET", "_cache/clear"),
            ("POST", "_cluster/reroute"),
            ("POST", "_cluster/settings"),
            ("GET", "_cluster/reroute"),
            ("GET", "a/_cluster/health"),
            ("POST", "_nodes/reload_secure_settings"),
            ("POST", "_tasks/x/_cancel"),
            ("POST", "_ingest/pipeline/a"),
            ("POST", "a/_pit"),
            ("GET", "_search/scroll"),
            ("POST", "_search/template"),
            ("POST", "_query/async"),
            ("GET", "a/_search?scroll=1m"),
            ("GET", "a/_search?size=1&scroll=1m"),
            ("GET", "a/_search?size=1;scroll=1m"),
            ("GET", "a/_search?scr%6fll=1m"),
            ("GET", "_security/user"),
            ("GET", "_search/../_flush"),
            ("GET", "a/%2e%2e/_flush"),
            ("GET", "a%2f_flush"),
            ("GET", "a%252f_flush"),
            ("GET", "_cat/..\\_flush"),
            ("GET", "_cat\\..\\_flush"),
            ("GET", "a/%5Fflush"),
            ("GET", "a//_search"),
            ("GET", "a/_search#x"),
            ("GET", "a/_sea\nrch"),
            ("GET", "a b/_search"),
        ] {
            assert!(check(method, path, None).is_err(), "{method} {path}");
        }
    }
}
